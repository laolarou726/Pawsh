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
        ("language.auto_hint", "Auto ({locale})"),
        // Default local terminal profile & profile switcher popover
        ("profiles.section", "DEFAULT TERMINAL PROFILE"),
        ("profiles.popover_title", "TERMINAL PROFILES"),
        ("profiles.auto_default", "Auto (System / WT Default)"),
        ("profiles.source.wt", "Windows Terminal · {count}"),
        ("profiles.source.system", "System · {count}"),
        ("profiles.refresh", "Refresh"),
        ("profiles.manage", "Configure Default Profile…"),
        ("profiles.empty", "No local profiles detected"),
        // Font fallback chain
        ("font.section", "FONT FALLBACK CHAIN"),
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
        ("cursor.blink_rate_section", "BLINK RATE"),
        // Terminal behavior toggles
        ("toggle.bold_as_bright", "Bold as Bright"),
        ("toggle.copy_on_select", "Copy on Select"),
        // Clipboard & mouse
        ("clipboard.section", "CLIPBOARD & MOUSE"),
        ("clipboard.right_click_label", "Right-Click Behavior"),
        ("clipboard.right_click.context_menu", "Context Menu"),
        (
            "clipboard.right_click.quick_copy_paste",
            "Quick Copy / Paste",
        ),
        ("clipboard.right_click.paste", "Paste"),
        ("toggle.smart_ctrl_c", "Smart Ctrl+C"),
        (
            "toggle.smart_ctrl_c_desc",
            "Copy when selected, otherwise send SIGINT",
        ),
        ("toggle.ctrl_v_paste", "Paste with Ctrl+V"),
        ("toggle.middle_click_paste", "Middle-Click Paste"),
        ("toggle.osc52_clipboard", "OSC 52 Clipboard Sync"),
        // Terminal right-click context menu
        ("context_menu.copy", "Copy"),
        ("context_menu.paste", "Paste"),
        ("context_menu.select_all", "Select All"),
        ("context_menu.find", "Find…"),
        ("context_menu.clear_scrollback", "Clear Scrollback"),
        // Window close confirmation & running command in session title
        ("window.section", "WINDOW & SESSION TITLE"),
        (
            "window.close_behavior_label",
            "When Closing Window with Active Sessions",
        ),
        ("window.close_behavior.confirm", "Ask for Confirmation"),
        ("window.close_behavior.exit_now", "Exit Immediately"),
        (
            "toggle.show_running_command_in_title",
            "Show Running Command in Title",
        ),
        ("close_confirm.title_window", "Close Window?"),
        ("close_confirm.title_quit", "Quit Pawsh?"),
        (
            "close_confirm.subtitle_one",
            "1 active terminal session is still running",
        ),
        (
            "close_confirm.subtitle_many",
            "{count} active terminal sessions are still running",
        ),
        ("close_confirm.badge_ssh", "SSH"),
        (
            "close_confirm.more_sessions",
            "+{count} more active sessions",
        ),
        (
            "close_confirm.dont_ask_again",
            "Always exit immediately (don't ask again)",
        ),
        ("close_confirm.cancel", "Cancel"),
        ("close_confirm.confirm_window", "Close Window"),
        ("close_confirm.confirm_quit", "Quit Now"),
        // Scrollback
        ("scrollback.section", "SCROLLBACK HISTORY"),
        ("scrollback.lines", "{count} lines"),
        // Application logging
        ("logging.section", "APPLICATION LOGGING"),
        ("logging.enabled", "File Logging"),
        ("logging.level.error", "Error"),
        ("logging.level.warn", "Warn"),
        ("logging.level.info", "Info"),
        ("logging.level.debug", "Debug"),
        ("logging.level.trace", "Trace"),
        ("logging.dir_label", "Log directory"),
        // Setup wizard (OOBE)
        ("oobe.section", "SETUP WIZARD"),
        ("oobe.run_btn", "Run Setup Wizard"),
        // About & Updates tab and notifications
        ("tab.about", "About"),
        ("about.tagline", "Terminal emulator and SSH client"),
        ("about.info_section", "BUILD & ENVIRONMENT"),
        ("about.whats_new_section", "WHAT'S NEW"),
        ("about.full_changelog", "Full Changelog"),
        (
            "about.release_notes_empty",
            "No release notes embedded for this build.",
        ),
        ("about.copy_info", "Copy Info"),
        ("about.version", "Version"),
        ("about.target", "Target"),
        ("about.distribution", "Distribution"),
        ("about.plugins", "Plugins"),
        ("about.plugins_active", "{active} / {total} active"),
        ("about.plugins_pure_core", "Pure Core Mode"),
        ("about.license", "License"),
        ("about.license_value", "MIT License"),
        ("about.link.website", "Website"),
        ("about.link.github", "GitHub"),
        ("about.link.releases", "Releases"),
        ("about.link.issues", "Report Issue"),
        ("updates.badge_available", "v{version} available"),
        ("updates.badge_ready", "Ready to install"),
        ("updates.badge_installing", "Installing…"),
        ("updates.idle_desc", "Check GitHub Releases for updates"),
        ("updates.checking", "Checking GitHub Releases…"),
        ("updates.up_to_date", "You're up to date"),
        ("updates.last_checked", "Last checked: {time}"),
        ("updates.check_now", "Check for Updates"),
        (
            "updates.available_title",
            "Update available: v{current} → v{latest}",
        ),
        ("updates.prerelease_badge", "BETA"),
        ("updates.sha_present", "SHA-256 verified manifest"),
        ("updates.sha_missing", "Checksum missing"),
        ("updates.download_btn", "Download Update"),
        ("updates.release_notes", "Release Notes"),
        ("updates.skip_version", "Skip Version"),
        ("updates.downloading", "Downloading v{version}…"),
        (
            "updates.ready_title",
            "SHA-256 Verified · v{version} Ready to Install",
        ),
        ("updates.install_restart", "Install & Restart"),
        ("updates.prepare_manual", "Prepare Update"),
        ("updates.reveal_file", "Reveal File"),
        ("updates.copy_command", "Copy Command"),
        (
            "updates.installing",
            "Installing v{version} and restarting…",
        ),
        ("updates.error_prefix", "Update error: {error}"),
        ("updates.retry", "Retry"),
        ("updates.open_releases", "Open GitHub Releases"),
        ("updates.repo_label", "Source: github.com/{repo}"),
        ("updates.auto_check", "Automatic Update Checks"),
        ("updates.channel.section", "RELEASE CHANNEL"),
        ("updates.channel.stable", "Stable"),
        ("updates.channel.prerelease", "Prerelease (Beta)"),
        ("updates.interval.section", "CHECK FREQUENCY"),
        ("updates.interval.6h", "Every 6h"),
        ("updates.interval.24h", "Daily"),
        ("updates.interval.168h", "Weekly"),
        (
            "updates.skipped_hint",
            "Currently skipping version v{version}",
        ),
        ("updates.clear_skipped", "Clear"),
        ("updates.toast_message", "Pawsh v{version} is available"),
        ("updates.toast_action", "Update"),
        (
            "updates.install_kind.windows_installer",
            "Windows Installer",
        ),
        ("updates.install_kind.windows_portable", "Windows Portable"),
        ("updates.install_kind.macos_app", "macOS App Bundle"),
        ("updates.install_kind.linux_appimage", "Linux AppImage"),
        ("updates.install_kind.linux_tarball", "Linux Tarball"),
        ("updates.install_kind.linux_rpm", "Linux RPM Package"),
        ("updates.install_kind.linux_deb", "Linux Debian Package"),
        ("updates.install_kind.development", "Development Build"),
        ("updates.install_kind.manual", "Manual Install"),
        // Plugins tab
        ("plugins.section", "INSTALLED PLUGINS"),
        (
            "plugins.summary.core_only",
            "Core-only mode · 0 of {total} active",
        ),
        ("plugins.summary.active", "{active} of {total} active"),
        ("plugins.pure_core.title", "Pure Core Mode"),
        ("plugins.pure_core.desc", "No optional plugins in this build."),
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
        // Icon-only button tooltips
        ("tooltip.new_local_tab", "New Local Tab"),
        ("tooltip.terminal_profiles", "Terminal Profiles"),
        ("tooltip.preferences", "Preferences"),
        ("tooltip.close_tab", "Close Tab"),
        ("tooltip.close", "Close"),
        ("tooltip.dismiss", "Dismiss"),
        ("tooltip.minimize", "Minimize"),
        ("tooltip.maximize", "Maximize / Restore"),
        ("tooltip.close_window", "Close Window"),
        ("tooltip.refresh_profiles", "Refresh Local Profiles"),
        ("tooltip.open_in_split", "Open in Split Pane"),
        ("tooltip.font_move_up", "Move Up"),
        ("tooltip.font_move_down", "Move Down"),
        ("tooltip.font_remove", "Remove Font"),
        ("tooltip.decrease", "Decrease"),
        ("tooltip.increase", "Increase"),
        ("tooltip.clear", "Clear"),
        // Built-in plugin localized metadata
        ("plugins.meta.pawsh.ssh.name", "SSH Client"),
        (
            "plugins.meta.pawsh.ssh.desc",
            "SSH client, host sidebar, and config import",
        ),
        ("plugins.meta.pawsh.split_panes.name", "Split Panes"),
        (
            "plugins.meta.pawsh.split_panes.desc",
            "Split panes, resizing, and pane zoom",
        ),
        ("plugins.meta.pawsh.status_bar.name", "Status Bar"),
        ("plugins.meta.pawsh.status_bar.desc", "Bottom status bar"),
        ("plugins.meta.pawsh.themes.name", "Themes & Color Studio"),
        (
            "plugins.meta.pawsh.themes.desc",
            "Built-in themes, custom TOML, and color editor",
        ),
        (
            "plugins.meta.pawsh.window_effects.name",
            "Window Effects & Acrylic",
        ),
        (
            "plugins.meta.pawsh.window_effects.desc",
            "Blur, translucency, opacity, and pane focus",
        ),
        ("plugins.meta.pawsh.command_palette.name", "Command Palette"),
        (
            "plugins.meta.pawsh.command_palette.desc",
            "Quick command and host launcher",
        ),
        ("plugins.meta.pawsh.motion.name", "Smooth Motion"),
        (
            "plugins.meta.pawsh.motion.desc",
            "UI transitions and cursor animations",
        ),
        ("plugins.meta.pawsh.telemetry.name", "System Info Telemetry"),
        (
            "plugins.meta.pawsh.telemetry.desc",
            "CPU, memory, network, and uptime bar",
        ),
        ("plugins.meta.pawsh.broadcast.name", "Command Broadcast"),
        (
            "plugins.meta.pawsh.broadcast.desc",
            "Send input to multiple panes at once",
        ),
        (
            "plugins.meta.pawsh.command_blocks.name",
            "Command Blocks (OSC 133)",
        ),
        (
            "plugins.meta.pawsh.command_blocks.desc",
            "Shell command blocks, exit codes, and durations",
        ),
        ("plugins.meta.pawsh.intellisense.name", "IntelliSense"),
        (
            "plugins.meta.pawsh.intellisense.desc",
            "Command, flag, history, and path completions",
        ),
        ("plugins.meta.pawsh.highlighter.name", "Output Highlighting"),
        (
            "plugins.meta.pawsh.highlighter.desc",
            "Keyword and regex output highlighting",
        ),
        ("plugins.meta.pawsh.ssh_tunnels.name", "SSH Tunnels"),
        (
            "plugins.meta.pawsh.ssh_tunnels.desc",
            "Local, remote, and SOCKS5 SSH port forwards",
        ),
        ("plugins.meta.pawsh.sftp.name", "SFTP File Transfer"),
        (
            "plugins.meta.pawsh.sftp.desc",
            "Dual-pane SFTP browser and transfer queue",
        ),
        ("plugins.meta.pawsh.scp.name", "Drag-and-Drop SFTP Transfer"),
        (
            "plugins.meta.pawsh.scp.desc",
            "Drop files onto SSH panes to upload",
        ),
        (
            "plugins.meta.pawsh.env_isolation.name",
            "Visual Environment Isolation",
        ),
        (
            "plugins.meta.pawsh.env_isolation.desc",
            "Color-coded window borders and badges by environment",
        ),
        ("plugins.meta.pawsh.tabs.name", "Tab Groups & Tree Sidebar"),
        (
            "plugins.meta.pawsh.tabs.desc",
            "Tab groups, pinned tabs, and tree sidebar",
        ),
        ("plugins.meta.pawsh.search.name", "Console Search"),
        (
            "plugins.meta.pawsh.search.desc",
            "Scrollback search with regex and whole-word",
        ),
        ("plugins.meta.pawsh.minimap.name", "Scrollbar & Minimap"),
        (
            "plugins.meta.pawsh.minimap.desc",
            "Scrollback minimap with search markers",
        ),
        (
            "plugins.meta.pawsh.notifications.name",
            "Command Notifications",
        ),
        (
            "plugins.meta.pawsh.notifications.desc",
            "Desktop alerts when commands finish",
        ),
        ("plugins.meta.pawsh.cloud_sync.name", "Settings Cloud Sync"),
        (
            "plugins.meta.pawsh.cloud_sync.desc",
            "Encrypted sync via Gist, WebDAV, S3, or folder",
        ),
        (
            "plugins.meta.pawsh.shortcuts_hud.name",
            "Shortcuts Cheat Sheet HUD",
        ),
        (
            "plugins.meta.pawsh.shortcuts_hud.desc",
            "Hold modifier to view active shortcuts",
        ),
        ("plugins.meta.pawsh.snippets.name", "Command Snippets"),
        (
            "plugins.meta.pawsh.snippets.desc",
            "Reusable command templates with {{var}} placeholders",
        ),
        (
            "plugins.meta.pawsh.triggers.name",
            "Output Triggers & Automation",
        ),
        (
            "plugins.meta.pawsh.triggers.desc",
            "Regex triggers for highlights, alerts, and replies",
        ),
        (
            "plugins.meta.pawsh.recorder.name",
            "Session Recorder & Logging",
        ),
        (
            "plugins.meta.pawsh.recorder.desc",
            "Session logs, asciinema playback, and exports",
        ),
        ("plugins.meta.pawsh.ai.name", "AI Terminal Assistant (BYOK)"),
        (
            "plugins.meta.pawsh.ai.desc",
            "BYOK assistant using OpenAI, Anthropic, Gemini, or Ollama",
        ),
        ("plugins.meta.pawsh.serial.name", "Serial Console"),
        (
            "plugins.meta.pawsh.serial.desc",
            "Serial port terminal with hex view",
        ),
        ("plugins.meta.pawsh.telnet.name", "Telnet & Raw TCP"),
        (
            "plugins.meta.pawsh.telnet.desc",
            "Telnet and raw TCP socket sessions",
        ),
        (
            "plugins.meta.pawsh.containers.name",
            "Docker / Podman / Kubernetes",
        ),
        (
            "plugins.meta.pawsh.containers.desc",
            "Attach to Docker, Podman, and Kubernetes shells",
        ),
        ("plugins.meta.pawsh.mosh.name", "Mosh Roaming Sessions"),
        (
            "plugins.meta.pawsh.mosh.desc",
            "Roaming UDP sessions with SSH bootstrap",
        ),
        (
            "plugins.meta.pawsh.mux.name",
            "Terminal Multiplexer (tmux -CC & Pawsh Mux)",
        ),
        (
            "plugins.meta.pawsh.mux.desc",
            "tmux -CC control mode and Pawsh Mux sessions",
        ),
        (
            "plugins.meta.pawsh.external_runtime.name",
            "External Plugin Runtime (WASM / Lua)",
        ),
        (
            "plugins.meta.pawsh.external_runtime.desc",
            "Sandboxed WASM and Lua plugins from plugins/external/",
        ),
        // Plugin tabs & standalone windows
        (
            "plugin_view.unavailable",
            "This plugin view is no longer active.",
        ),
        ("notice.dismiss", "Dismiss"),
        // Built-in Keybindings & Workspace Preferences tabs (P0.2, P0.6, P2.6)
        ("tab.keybindings", "Keybindings"),
        ("tab.workspace", "Workspace & Window"),
        ("tooltip.always_on_top", "Pin Window Always on Top"),
        ("tooltip.unpin_always_on_top", "Unpin Window from Top"),
        // Keybindings editor
        ("keybindings.section", "KEYBOARD SHORTCUTS"),
        ("keybindings.reset_all", "Reset All"),
        (
            "keybindings.conflict_banner",
            "{count} shortcut conflict(s) detected",
        ),
        (
            "keybindings.search_placeholder",
            "Filter by action, ID, category, or key chord…",
        ),
        ("keybindings.clear_search", "Clear Search"),
        ("keybindings.filter.all", "All"),
        ("keybindings.filter.customized", "Customized"),
        ("keybindings.filter.conflicts", "Conflicts"),
        ("keybindings.recording_title", "Recording Shortcut"),
        (
            "keybindings.recording_hint",
            "Press your desired key combination for {action} (Esc to cancel)",
        ),
        ("keybindings.press_keys", "Press keys…"),
        ("keybindings.record", "Record"),
        ("keybindings.cancel_record", "Cancel"),
        ("keybindings.unbind", "Unbind Shortcut"),
        ("keybindings.unbound_label", "Unbound"),
        ("keybindings.reset", "Reset to Default"),
        ("keybindings.badge.conflict", "Conflict"),
        ("keybindings.badge.custom", "Custom"),
        ("keybindings.badge.unbound", "Unbound"),
        (
            "keybindings.empty",
            "No shortcuts match the current search or filter",
        ),
        // Workspace & Window settings tab
        ("workspace.section.session", "WORKSPACE RESTORATION"),
        ("workspace.restore.title", "Restore Workspace on Startup"),
        ("workspace.restore_bounds.title", "Restore Window Bounds"),
        ("workspace.closed_history.title", "Closed Tab History"),
        ("workspace.section.window", "WINDOW MODES & AUDIO"),
        ("workspace.always_on_top.title", "Always on Top"),
        (
            "workspace.minimize_to_tray.title",
            "Minimize to System Tray",
        ),
        ("workspace.audio_bell.title", "Terminal Audio Bell"),
        ("workspace.section.quake", "QUAKE DROP-DOWN VISOR"),
        ("workspace.quake.enabled.title", "Enable Quake Visor Mode"),
        ("workspace.quake.enabled.subtitle", "Toggle with Ctrl+`"),
        ("workspace.quake.edge.label", "Screen Edge"),
        ("workspace.quake.edge.top", "Top"),
        ("workspace.quake.edge.bottom", "Bottom"),
        ("workspace.quake.edge.left", "Left"),
        ("workspace.quake.edge.right", "Right"),
        ("workspace.quake.height.label", "Visor Span"),
        ("workspace.quake.hide_on_blur.title", "Hide on Focus Loss"),
        // Production dangerous command guard modal (P0.5)
        ("cmd_guard.title", "Confirm High-Risk Command"),
        ("cmd_guard.title_blocked", "Command Blocked by Policy"),
        (
            "cmd_guard.subtitle",
            "This session belongs to a protected environment",
        ),
        (
            "cmd_guard.subtitle_blocked",
            "Execution is blocked by an active safety rule",
        ),
        ("cmd_guard.command_label", "COMMAND TO EXECUTE"),
        ("cmd_guard.severity.critical", "Critical"),
        ("cmd_guard.severity.high", "High Risk"),
        ("cmd_guard.severity.warning", "Warning"),
        (
            "cmd_guard.type_to_confirm",
            "Type \"{phrase}\" to enable execution:",
        ),
        ("cmd_guard.clear_and_cancel", "Clear Line & Cancel"),
        ("cmd_guard.cancel", "Cancel"),
        ("cmd_guard.execute", "Execute Anyway"),
        // External configuration hot-reload toasts (P0.7)
        (
            "config_reload.reloaded",
            "Reloaded external configuration changes",
        ),
        (
            "config_reload.failed",
            "Config reload failed ({file}): {error}",
        ),
        // Session recorder export feedback
        (
            "recorder.export.saved",
            "Exported terminal session ({format}) to {path}",
        ),
        (
            "recorder.export.no_session",
            "No active terminal session to export",
        ),
        ("recorder.export.failed", "Session export failed: {error}"),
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
        ("language.auto_hint", "自动 ({locale})"),
        // Default local terminal profile & profile switcher popover
        ("profiles.section", "默认终端配置文件"),
        ("profiles.popover_title", "终端配置文件"),
        ("profiles.auto_default", "自动（系统 / WT 默认）"),
        ("profiles.source.wt", "Windows Terminal · {count}"),
        ("profiles.source.system", "系统检测 · {count}"),
        ("profiles.refresh", "刷新"),
        ("profiles.manage", "配置默认配置文件…"),
        ("profiles.empty", "未检测到本地配置文件"),
        // Font fallback chain
        ("font.section", "字体回退链"),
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
        ("cursor.blink_rate_section", "闪烁频率"),
        // Terminal behavior toggles
        ("toggle.bold_as_bright", "粗体高亮"),
        ("toggle.copy_on_select", "选中即复制"),
        // 剪贴板与鼠标
        ("clipboard.section", "剪贴板与鼠标"),
        ("clipboard.right_click_label", "右键点击行为"),
        ("clipboard.right_click.context_menu", "右键菜单"),
        ("clipboard.right_click.quick_copy_paste", "快捷复制 / 粘贴"),
        ("clipboard.right_click.paste", "直接粘贴"),
        ("toggle.smart_ctrl_c", "智能 Ctrl+C"),
        ("toggle.smart_ctrl_c_desc", "有选区时复制，否则发送 SIGINT"),
        ("toggle.ctrl_v_paste", "Ctrl+V 粘贴"),
        ("toggle.middle_click_paste", "鼠标中键粘贴"),
        ("toggle.osc52_clipboard", "OSC 52 剪贴板写入"),
        // 终端右键上下文菜单
        ("context_menu.copy", "复制"),
        ("context_menu.paste", "粘贴"),
        ("context_menu.select_all", "全选"),
        ("context_menu.find", "查找…"),
        ("context_menu.clear_scrollback", "清空回滚缓冲区"),
        // 窗口关闭确认与会话标题运行命令
        ("window.section", "窗口与会话标题"),
        ("window.close_behavior_label", "关闭含活动会话的窗口时"),
        ("window.close_behavior.confirm", "询问确认"),
        ("window.close_behavior.exit_now", "直接退出"),
        (
            "toggle.show_running_command_in_title",
            "在会话标题中显示当前运行命令",
        ),
        ("close_confirm.title_window", "关闭窗口？"),
        ("close_confirm.title_quit", "退出 Pawsh？"),
        (
            "close_confirm.subtitle_one",
            "当前有 1 个活动终端会话正在运行",
        ),
        (
            "close_confirm.subtitle_many",
            "当前有 {count} 个活动终端会话正在运行",
        ),
        ("close_confirm.badge_ssh", "SSH"),
        ("close_confirm.more_sessions", "另有 {count} 个活动会话"),
        ("close_confirm.dont_ask_again", "总是直接退出（不再询问）"),
        ("close_confirm.cancel", "取消"),
        ("close_confirm.confirm_window", "关闭窗口"),
        ("close_confirm.confirm_quit", "立即退出"),
        // Scrollback
        ("scrollback.section", "回滚历史行数"),
        ("scrollback.lines", "{count} 行"),
        // Application logging
        ("logging.section", "应用日志"),
        ("logging.enabled", "写入日志文件"),
        ("logging.level.error", "错误"),
        ("logging.level.warn", "警告"),
        ("logging.level.info", "信息"),
        ("logging.level.debug", "调试"),
        ("logging.level.trace", "追踪"),
        ("logging.dir_label", "日志目录"),
        // Setup wizard (OOBE)
        ("oobe.section", "初始设置向导"),
        ("oobe.run_btn", "重新运行初始向导"),
        // About & Updates tab and notifications
        ("tab.about", "关于"),
        ("about.tagline", "终端模拟器与 SSH 客户端"),
        ("about.info_section", "构建与环境信息"),
        ("about.whats_new_section", "版本更新日志"),
        ("about.full_changelog", "完整更新日志"),
        ("about.release_notes_empty", "当前构建未内置更新日志。"),
        ("about.copy_info", "复制信息"),
        ("about.version", "版本"),
        ("about.target", "目标平台"),
        ("about.distribution", "分发格式"),
        ("about.plugins", "插件"),
        ("about.plugins_active", "已启用 {active} / {total}"),
        ("about.plugins_pure_core", "纯核心模式"),
        ("about.license", "开源协议"),
        ("about.license_value", "MIT 许可证"),
        ("about.link.website", "官方网站"),
        ("about.link.github", "GitHub"),
        ("about.link.releases", "版本发布"),
        ("about.link.issues", "问题反馈"),
        ("updates.badge_available", "v{version} 可用"),
        ("updates.badge_ready", "可立即安装"),
        ("updates.badge_installing", "正在安装…"),
        ("updates.idle_desc", "从 GitHub Releases 检查更新"),
        ("updates.checking", "正在检查 GitHub Releases…"),
        ("updates.up_to_date", "当前已是最新版本"),
        ("updates.last_checked", "上次检查：{time}"),
        ("updates.check_now", "立即检查"),
        (
            "updates.available_title",
            "发现新版本：v{current} → v{latest}",
        ),
        ("updates.prerelease_badge", "测试版"),
        ("updates.sha_present", "已附 SHA-256 校验"),
        ("updates.sha_missing", "缺少校验和"),
        ("updates.download_btn", "下载更新"),
        ("updates.release_notes", "更新日志"),
        ("updates.skip_version", "跳过此版本"),
        ("updates.downloading", "正在下载 v{version}…"),
        (
            "updates.ready_title",
            "SHA-256 校验通过 · v{version} 已就绪",
        ),
        ("updates.install_restart", "安装并重启"),
        ("updates.prepare_manual", "准备更新"),
        ("updates.reveal_file", "打开文件位置"),
        ("updates.copy_command", "复制命令"),
        ("updates.installing", "正在安装 v{version} 并重启…"),
        ("updates.error_prefix", "更新出错：{error}"),
        ("updates.retry", "重试"),
        ("updates.open_releases", "打开 GitHub Releases"),
        ("updates.repo_label", "更新源：github.com/{repo}"),
        ("updates.auto_check", "自动检查更新"),
        ("updates.channel.section", "发布渠道"),
        ("updates.channel.stable", "稳定版"),
        ("updates.channel.prerelease", "测试版 (Beta)"),
        ("updates.interval.section", "检查频率"),
        ("updates.interval.6h", "每 6 小时"),
        ("updates.interval.24h", "每天"),
        ("updates.interval.168h", "每周"),
        ("updates.skipped_hint", "当前已跳过版本 v{version}"),
        ("updates.clear_skipped", "恢复提醒"),
        ("updates.toast_message", "发现新版本 Pawsh v{version}"),
        ("updates.toast_action", "去更新"),
        ("updates.install_kind.windows_installer", "Windows 安装版"),
        ("updates.install_kind.windows_portable", "Windows 便携版"),
        ("updates.install_kind.macos_app", "macOS 应用包"),
        ("updates.install_kind.linux_appimage", "Linux AppImage"),
        ("updates.install_kind.linux_tarball", "Linux 便携包"),
        ("updates.install_kind.linux_rpm", "Linux RPM 包"),
        ("updates.install_kind.linux_deb", "Linux Debian 包"),
        ("updates.install_kind.development", "开发构建"),
        ("updates.install_kind.manual", "手动安装"),
        // Plugins tab
        ("plugins.section", "已安装插件"),
        (
            "plugins.summary.core_only",
            "纯核心模式 · 0 / {total} 已启用",
        ),
        ("plugins.summary.active", "已启用 {active} / {total}"),
        ("plugins.pure_core.title", "纯核心模式"),
        ("plugins.pure_core.desc", "当前构建未包含可选插件。"),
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
        // 纯图标按钮提示
        ("tooltip.new_local_tab", "新建本地终端标签页"),
        ("tooltip.terminal_profiles", "终端配置文件"),
        ("tooltip.preferences", "偏好设置"),
        ("tooltip.close_tab", "关闭标签页"),
        ("tooltip.close", "关闭"),
        ("tooltip.dismiss", "忽略"),
        ("tooltip.minimize", "最小化"),
        ("tooltip.maximize", "最大化 / 还原"),
        ("tooltip.close_window", "关闭窗口"),
        ("tooltip.refresh_profiles", "刷新本地终端配置"),
        ("tooltip.open_in_split", "在分屏中打开"),
        ("tooltip.font_move_up", "上移"),
        ("tooltip.font_move_down", "下移"),
        ("tooltip.font_remove", "移除字体"),
        ("tooltip.decrease", "减小"),
        ("tooltip.increase", "增大"),
        ("tooltip.clear", "清除"),
        // Built-in plugin localized metadata
        ("plugins.meta.pawsh.ssh.name", "SSH 客户端"),
        (
            "plugins.meta.pawsh.ssh.desc",
            "SSH 连接、主机侧边栏与配置导入",
        ),
        ("plugins.meta.pawsh.split_panes.name", "分屏窗格"),
        (
            "plugins.meta.pawsh.split_panes.desc",
            "分屏布局、拖拽调整与窗格缩放",
        ),
        ("plugins.meta.pawsh.status_bar.name", "状态栏"),
        ("plugins.meta.pawsh.status_bar.desc", "底部工作区状态栏"),
        ("plugins.meta.pawsh.themes.name", "主题与配色工坊"),
        (
            "plugins.meta.pawsh.themes.desc",
            "内置主题、自定义 TOML 与调色板编辑",
        ),
        ("plugins.meta.pawsh.window_effects.name", "窗口特效与亚克力"),
        (
            "plugins.meta.pawsh.window_effects.desc",
            "模糊、半透明、不透明度与窗格聚焦",
        ),
        ("plugins.meta.pawsh.command_palette.name", "命令面板"),
        (
            "plugins.meta.pawsh.command_palette.desc",
            "快捷命令与主机启动器",
        ),
        ("plugins.meta.pawsh.motion.name", "流畅动效"),
        (
            "plugins.meta.pawsh.motion.desc",
            "界面过渡与光标动画",
        ),
        ("plugins.meta.pawsh.telemetry.name", "系统信息监控"),
        (
            "plugins.meta.pawsh.telemetry.desc",
            "CPU、内存、网络与运行时间栏",
        ),
        ("plugins.meta.pawsh.broadcast.name", "命令广播"),
        (
            "plugins.meta.pawsh.broadcast.desc",
            "向多个窗格同步发送输入",
        ),
        ("plugins.meta.pawsh.command_blocks.name", "命令块 (OSC 133)"),
        (
            "plugins.meta.pawsh.command_blocks.desc",
            "命令块、退出码与耗时",
        ),
        ("plugins.meta.pawsh.intellisense.name", "智能补全"),
        (
            "plugins.meta.pawsh.intellisense.desc",
            "命令、参数、历史与路径补全",
        ),
        ("plugins.meta.pawsh.highlighter.name", "输出高亮"),
        (
            "plugins.meta.pawsh.highlighter.desc",
            "关键词与正则输出高亮",
        ),
        ("plugins.meta.pawsh.ssh_tunnels.name", "SSH 隧道"),
        (
            "plugins.meta.pawsh.ssh_tunnels.desc",
            "本地、远程与 SOCKS5 端口转发",
        ),
        ("plugins.meta.pawsh.sftp.name", "SFTP 文件传输"),
        (
            "plugins.meta.pawsh.sftp.desc",
            "双栏 SFTP 浏览与传输队列",
        ),
        ("plugins.meta.pawsh.scp.name", "拖放 SFTP 传输"),
        (
            "plugins.meta.pawsh.scp.desc",
            "拖放文件到 SSH 窗格上传",
        ),
        ("plugins.meta.pawsh.env_isolation.name", "环境视觉隔离"),
        (
            "plugins.meta.pawsh.env_isolation.desc",
            "按环境着色窗口边框与角标",
        ),
        ("plugins.meta.pawsh.tabs.name", "标签分组与标签树"),
        (
            "plugins.meta.pawsh.tabs.desc",
            "标签分组、固定标签与标签树侧栏",
        ),
        ("plugins.meta.pawsh.search.name", "终端内容搜索"),
        (
            "plugins.meta.pawsh.search.desc",
            "回滚搜索，支持正则与全词匹配",
        ),
        ("plugins.meta.pawsh.minimap.name", "滚动条与小地图"),
        (
            "plugins.meta.pawsh.minimap.desc",
            "带搜索标记的回滚小地图",
        ),
        ("plugins.meta.pawsh.notifications.name", "命令完成通知"),
        (
            "plugins.meta.pawsh.notifications.desc",
            "命令结束时发送桌面通知",
        ),
        ("plugins.meta.pawsh.cloud_sync.name", "配置云同步"),
        (
            "plugins.meta.pawsh.cloud_sync.desc",
            "通过 Gist、WebDAV、S3 或本地目录加密同步",
        ),
        ("plugins.meta.pawsh.shortcuts_hud.name", "快捷键速查浮层"),
        (
            "plugins.meta.pawsh.shortcuts_hud.desc",
            "长按修饰键查看当前快捷键",
        ),
        ("plugins.meta.pawsh.snippets.name", "命令片段库"),
        (
            "plugins.meta.pawsh.snippets.desc",
            "支持 {{变量}} 占位符的命令模板",
        ),
        ("plugins.meta.pawsh.triggers.name", "输出触发器与自动化"),
        (
            "plugins.meta.pawsh.triggers.desc",
            "正则触发高亮、通知与自动响应",
        ),
        ("plugins.meta.pawsh.recorder.name", "会话录制与日志"),
        (
            "plugins.meta.pawsh.recorder.desc",
            "会话日志、asciinema 回放与导出",
        ),
        ("plugins.meta.pawsh.ai.name", "AI 终端助手 (BYOK)"),
        (
            "plugins.meta.pawsh.ai.desc",
            "自备密钥助手（OpenAI/Anthropic/Gemini/Ollama）",
        ),
        ("plugins.meta.pawsh.serial.name", "串口终端"),
        (
            "plugins.meta.pawsh.serial.desc",
            "支持十六进制视图的串口终端",
        ),
        ("plugins.meta.pawsh.telnet.name", "Telnet 与原始 TCP"),
        (
            "plugins.meta.pawsh.telnet.desc",
            "Telnet 与原始 TCP 会话",
        ),
        (
            "plugins.meta.pawsh.containers.name",
            "Docker / Podman / Kubernetes 容器",
        ),
        (
            "plugins.meta.pawsh.containers.desc",
            "附着 Docker、Podman 与 Kubernetes 终端",
        ),
        ("plugins.meta.pawsh.mosh.name", "Mosh 漫游会话"),
        (
            "plugins.meta.pawsh.mosh.desc",
            "SSH 引导的 UDP 漫游会话",
        ),
        (
            "plugins.meta.pawsh.mux.name",
            "终端复用器 (tmux -CC 与 Pawsh Mux)",
        ),
        (
            "plugins.meta.pawsh.mux.desc",
            "tmux -CC 与 Pawsh Mux 会话",
        ),
        (
            "plugins.meta.pawsh.external_runtime.name",
            "外部插件运行时 (WASM / Lua)",
        ),
        (
            "plugins.meta.pawsh.external_runtime.desc",
            "plugins/external/ 沙箱 WASM 与 Lua 插件",
        ),
        // Plugin tabs & standalone windows
        ("plugin_view.unavailable", "该插件视图已停用或不可用。"),
        ("notice.dismiss", "关闭"),
        // Built-in Keybindings & Workspace Preferences tabs (P0.2, P0.6, P2.6)
        ("tab.keybindings", "快捷键"),
        ("tab.workspace", "工作区与窗口"),
        ("tooltip.always_on_top", "窗口置顶"),
        ("tooltip.unpin_always_on_top", "取消窗口置顶"),
        // 快捷键编辑器
        ("keybindings.section", "键盘快捷键"),
        ("keybindings.reset_all", "全部重置"),
        ("keybindings.conflict_banner", "检测到 {count} 处快捷键冲突"),
        (
            "keybindings.search_placeholder",
            "按动作名称、ID、分类或按键组合筛选…",
        ),
        ("keybindings.clear_search", "清空搜索"),
        ("keybindings.filter.all", "全部"),
        ("keybindings.filter.customized", "已自定义"),
        ("keybindings.filter.conflicts", "有冲突"),
        ("keybindings.recording_title", "正在录制快捷键"),
        (
            "keybindings.recording_hint",
            "请按下要绑定到 {action} 的按键组合（按 Esc 取消）",
        ),
        ("keybindings.press_keys", "请按键…"),
        ("keybindings.record", "录制"),
        ("keybindings.cancel_record", "取消"),
        ("keybindings.unbind", "解绑快捷键"),
        ("keybindings.unbound_label", "未绑定"),
        ("keybindings.reset", "恢复默认"),
        ("keybindings.badge.conflict", "冲突"),
        ("keybindings.badge.custom", "自定义"),
        ("keybindings.badge.unbound", "已解绑"),
        ("keybindings.empty", "没有匹配当前搜索或筛选条件的快捷键"),
        // 工作区与窗口设置
        ("workspace.section.session", "工作区会话恢复"),
        ("workspace.restore.title", "启动时恢复工作区"),
        ("workspace.restore_bounds.title", "恢复窗口位置与尺寸"),
        ("workspace.closed_history.title", "已关闭标签页历史"),
        ("workspace.section.window", "窗口模式与提示音"),
        ("workspace.always_on_top.title", "窗口置顶"),
        ("workspace.minimize_to_tray.title", "最小化到系统托盘"),
        ("workspace.audio_bell.title", "终端铃声提示音"),
        ("workspace.section.quake", "QUAKE 下拉终端模式"),
        ("workspace.quake.enabled.title", "启用 Quake 下拉窗口"),
        ("workspace.quake.enabled.subtitle", "Ctrl+` 切换"),
        ("workspace.quake.edge.label", "停靠边缘"),
        ("workspace.quake.edge.top", "顶部"),
        ("workspace.quake.edge.bottom", "底部"),
        ("workspace.quake.edge.left", "左侧"),
        ("workspace.quake.edge.right", "右侧"),
        ("workspace.quake.height.label", "窗口占比"),
        ("workspace.quake.hide_on_blur.title", "失焦自动隐藏"),
        // 生产高危命令确认弹窗 (P0.5)
        ("cmd_guard.title", "确认执行高危命令"),
        ("cmd_guard.title_blocked", "命令已被安全策略拦截"),
        ("cmd_guard.subtitle", "当前会话属于受保护的环境"),
        (
            "cmd_guard.subtitle_blocked",
            "当前活动的安全规则禁止执行此命令",
        ),
        ("cmd_guard.command_label", "待执行命令"),
        ("cmd_guard.severity.critical", "严重"),
        ("cmd_guard.severity.high", "高危"),
        ("cmd_guard.severity.warning", "警告"),
        (
            "cmd_guard.type_to_confirm",
            "请输入 \"{phrase}\" 以允许执行：",
        ),
        ("cmd_guard.clear_and_cancel", "清空命令行并取消"),
        ("cmd_guard.cancel", "取消"),
        ("cmd_guard.execute", "仍然执行"),
        // 外部配置热重载提示 (P0.7)
        ("config_reload.reloaded", "已热重载外部配置文件变更"),
        ("config_reload.failed", "配置热重载失败（{file}）：{error}"),
        // 会话录制导出反馈
        (
            "recorder.export.saved",
            "已将终端会话（{format}）导出至 {path}",
        ),
        ("recorder.export.no_session", "当前没有可导出的活动终端会话"),
        ("recorder.export.failed", "终端会话导出失败：{error}"),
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
        ("core.check_updates.title", "Check for Updates…"),
        (
            "core.check_updates.desc",
            "Check GitHub Releases for a newer version of Pawsh",
        ),
        ("core.open_about.title", "About Pawsh"),
        #[cfg(not(target_os = "linux"))]
        (
            "core.open_about.desc",
            "View Pawsh version, build details, license, and update settings",
        ),
        #[cfg(target_os = "linux")]
        (
            "core.open_about.desc",
            "View Pawsh version, build details, and license",
        ),
        ("core.clear_scrollback.title", "Clear Scrollback"),
        (
            "core.clear_scrollback.desc",
            "Clear scrollback history in the focused terminal",
        ),
        ("core.copy_selection.title", "Copy Selection"),
        (
            "core.copy_selection.desc",
            "Copy selected text from the focused terminal to the clipboard",
        ),
        ("core.paste_clipboard.title", "Paste Clipboard"),
        (
            "core.paste_clipboard.desc",
            "Paste clipboard text into the focused terminal",
        ),
        ("core.select_all.title", "Select All"),
        (
            "core.select_all.desc",
            "Select all visible and scrollback lines in the focused terminal",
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
        ("core.next_tab.title", "Next Tab"),
        ("core.next_tab.desc", "Switch to the next workspace tab"),
        ("core.prev_tab.title", "Previous Tab"),
        ("core.prev_tab.desc", "Switch to the previous workspace tab"),
        ("core.select_tab_1_9.title", "Switch to Tab 1–9"),
        (
            "core.select_tab_1_9.desc",
            "Jump directly to workspace tab 1 through 9",
        ),
        ("core.scroll_page_up.title", "Scroll Page Up"),
        (
            "core.scroll_page_up.desc",
            "Scroll terminal scrollback up by one page",
        ),
        ("core.scroll_page_down.title", "Scroll Page Down"),
        (
            "core.scroll_page_down.desc",
            "Scroll terminal scrollback down by one page",
        ),
        ("core.scroll_to_bottom.title", "Scroll to Bottom"),
        (
            "core.scroll_to_bottom.desc",
            "Jump terminal viewport back to the live bottom line",
        ),
        ("core.quit.title", "Quit Pawsh"),
        ("core.quit.desc", "Close all windows and exit Pawsh"),
        ("core.reopen_closed_tab.title", "Reopen Closed Tab"),
        (
            "core.reopen_closed_tab.desc",
            "Restore the most recently closed tab with its split layout and working directory",
        ),
        ("core.open_keybindings.title", "Edit Keybindings…"),
        (
            "core.open_keybindings.desc",
            "Customize keyboard shortcuts and resolve conflicts",
        ),
        ("core.toggle_always_on_top.title", "Toggle Always on Top"),
        (
            "core.toggle_always_on_top.desc",
            "Pin or unpin the current Pawsh window above other windows",
        ),
        (
            "core.toggle_quake_window.title",
            "Toggle Quake Visor Window",
        ),
        (
            "core.toggle_quake_window.desc",
            "Show or hide the Quake edge-docked drop-down terminal window",
        ),
        ("core.minimize_to_tray.title", "Minimize to System Tray"),
        (
            "core.minimize_to_tray.desc",
            "Minimize this window into the OS system tray",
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
        ("core.check_updates.title", "检查更新…"),
        (
            "core.check_updates.desc",
            "从 GitHub Releases 检查 Pawsh 是否有新版本",
        ),
        ("core.open_about.title", "关于 Pawsh"),
        #[cfg(not(target_os = "linux"))]
        (
            "core.open_about.desc",
            "查看 Pawsh 版本、构建详情、开源协议与更新设置",
        ),
        #[cfg(target_os = "linux")]
        (
            "core.open_about.desc",
            "查看 Pawsh 版本、构建详情与开源协议",
        ),
        ("core.clear_scrollback.title", "清空回滚缓冲区"),
        (
            "core.clear_scrollback.desc",
            "清空当前焦点终端的历史回滚输出",
        ),
        ("core.copy_selection.title", "复制选中文本"),
        (
            "core.copy_selection.desc",
            "将当前焦点终端中选中的文本复制到剪贴板",
        ),
        ("core.paste_clipboard.title", "粘贴剪贴板内容"),
        (
            "core.paste_clipboard.desc",
            "将剪贴板中的文本粘贴到当前焦点终端",
        ),
        ("core.select_all.title", "全选终端内容"),
        (
            "core.select_all.desc",
            "选中当前焦点终端的全部可见与回滚历史文本",
        ),
        ("core.font_zoom_in.title", "放大字体"),
        ("core.font_zoom_in.desc", "增大终端字体大小"),
        ("core.font_zoom_out.title", "缩小字体"),
        ("core.font_zoom_out.desc", "减小终端字体大小"),
        ("core.font_zoom_reset.title", "重置字体缩放"),
        ("core.font_zoom_reset.desc", "恢复默认基准终端字体大小"),
        ("core.next_tab.title", "下一个标签页"),
        ("core.next_tab.desc", "切换到下一个工作区标签页"),
        ("core.prev_tab.title", "上一个标签页"),
        ("core.prev_tab.desc", "切换到上一个工作区标签页"),
        ("core.select_tab_1_9.title", "切换到标签页 1–9"),
        (
            "core.select_tab_1_9.desc",
            "直接跳转到第 1 至第 9 个工作区标签页",
        ),
        ("core.scroll_page_up.title", "向上翻页"),
        ("core.scroll_page_up.desc", "将终端回滚缓冲区向上滚动一页"),
        ("core.scroll_page_down.title", "向下翻页"),
        ("core.scroll_page_down.desc", "将终端回滚缓冲区向下滚动一页"),
        ("core.scroll_to_bottom.title", "滚动到底部"),
        ("core.scroll_to_bottom.desc", "将终端视口跳转回最新输出底部"),
        ("core.quit.title", "退出 Pawsh"),
        ("core.quit.desc", "关闭所有窗口并退出 Pawsh"),
        ("core.reopen_closed_tab.title", "重新打开已关闭的标签页"),
        (
            "core.reopen_closed_tab.desc",
            "恢复最近关闭的标签页及其分屏布局和工作目录",
        ),
        ("core.open_keybindings.title", "编辑快捷键…"),
        (
            "core.open_keybindings.desc",
            "自定义键盘快捷键并排查按键冲突",
        ),
        ("core.toggle_always_on_top.title", "切换窗口置顶"),
        (
            "core.toggle_always_on_top.desc",
            "将当前 Pawsh 窗口置顶或取消置顶",
        ),
        ("core.toggle_quake_window.title", "切换 Quake 下拉终端"),
        (
            "core.toggle_quake_window.desc",
            "显示或隐藏停靠在屏幕边缘的 Quake 下拉终端窗口",
        ),
        ("core.minimize_to_tray.title", "最小化到系统托盘"),
        (
            "core.minimize_to_tray.desc",
            "将当前窗口最小化至操作系统托盘",
        ),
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
