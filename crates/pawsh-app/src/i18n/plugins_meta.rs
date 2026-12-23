//! Single source of truth for localized metadata (names and descriptions) of all 33 built-in
//! and runtime Pawsh plugins (32 built-in plugins + `pawsh.external_runtime`).
//!
//! Generates BOTH the Preferences Plugins tab (`core.plugins.meta.pawsh.<slug>.{name,desc}`)
//! and OOBE Step 3 (`oobe.plugin.<slug>.{name,desc}`) translation bundles from one canonical
//! compile-time table—eliminating cross-catalog drift and per-frame `format!()` allocations.

use gpui_kit::SharedString;
use pawsh_core::{I18nSnapshot, Locale, TranslationBundle};
use pawsh_ui::LocalizedTextExt;

/// Canonical bilingual metadata for a built-in Pawsh plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMetaEntry {
    /// Full plugin identifier (e.g. `"pawsh.ssh"`).
    pub id: &'static str,
    /// Short slug suffix (e.g. `"ssh"`).
    pub slug: &'static str,
    /// Canonical English display name.
    pub name_en: &'static str,
    /// Canonical Simplified Chinese (`zh-CN`) display name.
    pub name_zh_cn: &'static str,
    /// Canonical English short description.
    pub desc_en: &'static str,
    /// Canonical Simplified Chinese (`zh-CN`) short description.
    pub desc_zh_cn: &'static str,
    /// Full OOBE i18n key for this plugin's name (`"oobe.plugin.<slug>.name"`).
    pub oobe_name_key: &'static str,
    /// Full OOBE i18n key for this plugin's description (`"oobe.plugin.<slug>.desc"`).
    pub oobe_desc_key: &'static str,
}

impl PluginMetaEntry {
    /// Resolves the canonical localized display name for `locale` with zero allocation.
    #[inline]
    #[must_use]
    pub const fn name(&self, locale: Locale) -> &'static str {
        match locale {
            Locale::En => self.name_en,
            Locale::ZhCn => self.name_zh_cn,
        }
    }

    /// Resolves the canonical localized short description for `locale` with zero allocation.
    #[inline]
    #[must_use]
    pub const fn desc(&self, locale: Locale) -> &'static str {
        match locale {
            Locale::En => self.desc_en,
            Locale::ZhCn => self.desc_zh_cn,
        }
    }
}

macro_rules! define_builtin_plugins_meta {
    (
        $(
            $id:literal => $slug:literal {
                name_en: $name_en:literal,
                name_zh: $name_zh:literal,
                desc_en: $desc_en:literal,
                desc_zh: $desc_zh:literal $(,)?
            }
        ),* $(,)?
    ) => {
        /// All 33 canonical built-in & runtime Pawsh plugin metadata entries.
        pub const BUILTIN_PLUGINS_META: &[PluginMetaEntry] = &[
            $(
                PluginMetaEntry {
                    id: $id,
                    slug: $slug,
                    name_en: $name_en,
                    name_zh_cn: $name_zh,
                    desc_en: $desc_en,
                    desc_zh_cn: $desc_zh,
                    oobe_name_key: concat!("oobe.plugin.", $slug, ".name"),
                    oobe_desc_key: concat!("oobe.plugin.", $slug, ".desc"),
                },
            )*
        ];

        /// Core Preferences English (`en`) plugin metadata bundle (`core.plugins.meta.*`).
        pub const PLUGINS_META_CORE_EN: TranslationBundle = TranslationBundle::new(
            "core",
            Locale::En,
            &[
                $(
                    (concat!("plugins.meta.", $id, ".name"), $name_en),
                    (concat!("plugins.meta.", $id, ".desc"), $desc_en),
                )*
            ],
        );

        /// Core Preferences Simplified Chinese (`zh-CN`) plugin metadata bundle (`core.plugins.meta.*`).
        pub const PLUGINS_META_CORE_ZH_CN: TranslationBundle = TranslationBundle::new(
            "core",
            Locale::ZhCn,
            &[
                $(
                    (concat!("plugins.meta.", $id, ".name"), $name_zh),
                    (concat!("plugins.meta.", $id, ".desc"), $desc_zh),
                )*
            ],
        );

        /// OOBE English (`en`) plugin metadata bundle (`oobe.plugin.*`).
        pub const PLUGINS_META_OOBE_EN: TranslationBundle = TranslationBundle::new(
            "oobe",
            Locale::En,
            &[
                $(
                    (concat!("plugin.", $slug, ".name"), $name_en),
                    (concat!("plugin.", $slug, ".desc"), $desc_en),
                )*
            ],
        );

        /// OOBE Simplified Chinese (`zh-CN`) plugin metadata bundle (`oobe.plugin.*`).
        pub const PLUGINS_META_OOBE_ZH_CN: TranslationBundle = TranslationBundle::new(
            "oobe",
            Locale::ZhCn,
            &[
                $(
                    (concat!("plugin.", $slug, ".name"), $name_zh),
                    (concat!("plugin.", $slug, ".desc"), $desc_zh),
                )*
            ],
        );

        /// Looks up canonical built-in plugin metadata by `plugin_id` in `O(1)` time.
        #[inline]
        #[must_use]
        pub fn plugin_meta(plugin_id: &str) -> Option<&'static PluginMetaEntry> {
            let mut idx = 0usize;
            $(
                if plugin_id == $id {
                    return Some(&BUILTIN_PLUGINS_META[idx]);
                }
                idx += 1;
            )*
            let _ = idx;
            None
        }
    };
}

define_builtin_plugins_meta! {
    // Appearance (5)
    "pawsh.themes" => "themes" {
        name_en: "Themes & Color Studio",
        name_zh: "主题与配色工坊",
        desc_en: "Built-in themes, custom TOML, and color editor",
        desc_zh: "内置主题、自定义 TOML 与调色板编辑",
    },
    "pawsh.window_effects" => "window_effects" {
        name_en: "Window Effects & Acrylic",
        name_zh: "窗口特效与亚克力",
        desc_en: "Blur, translucency, opacity, and pane focus",
        desc_zh: "模糊、半透明、不透明度与窗格聚焦",
    },
    "pawsh.motion" => "motion" {
        name_en: "Smooth Motion",
        name_zh: "流畅动效",
        desc_en: "UI transitions, cursor animations, and reduced-motion support",
        desc_zh: "界面过渡、光标动画与减弱动态效果支持",
    },
    "pawsh.highlighter" => "highlighter" {
        name_en: "Output Highlighting",
        name_zh: "输出高亮",
        desc_en: "Keyword and regex output highlighting",
        desc_zh: "关键词与正则输出高亮",
    },
    "pawsh.minimap" => "minimap" {
        name_en: "Scrollbar & Minimap",
        name_zh: "滚动条与小地图",
        desc_en: "Scrollback minimap with search markers",
        desc_zh: "带搜索标记的回滚小地图",
    },
    // Productivity (13)
    "pawsh.command_palette" => "command_palette" {
        name_en: "Command Palette",
        name_zh: "命令面板",
        desc_en: "Quick search for commands, tabs, and hosts",
        desc_zh: "快速搜索命令、标签页与主机",
    },
    "pawsh.command_blocks" => "command_blocks" {
        name_en: "Command Blocks (OSC 133)",
        name_zh: "命令块 (OSC 133)",
        desc_en: "Shell command blocks, exit codes, and durations",
        desc_zh: "命令块、退出码与耗时",
    },
    "pawsh.intellisense" => "intellisense" {
        name_en: "IntelliSense",
        name_zh: "智能补全",
        desc_en: "Command, flag, history, and path completions",
        desc_zh: "命令、参数、历史与路径补全",
    },
    "pawsh.broadcast" => "broadcast" {
        name_en: "Command Broadcast",
        name_zh: "命令广播",
        desc_en: "Send input to multiple panes at once",
        desc_zh: "向多个窗格同步发送输入",
    },
    "pawsh.search" => "search" {
        name_en: "Console Search",
        name_zh: "终端内容搜索",
        desc_en: "Scrollback search with regex and whole-word",
        desc_zh: "回滚搜索，支持正则与全词匹配",
    },
    "pawsh.notifications" => "notifications" {
        name_en: "Command Notifications",
        name_zh: "命令完成通知",
        desc_en: "Desktop alerts when commands finish",
        desc_zh: "命令结束时发送桌面通知",
    },
    "pawsh.quick_launch" => "quick_launch" {
        name_en: "Taskbar & Dock Quick Launch",
        name_zh: "任务栏与程序坞快捷历史",
        desc_en: "Right-click taskbar or dock icon to reopen recent & pinned sessions",
        desc_zh: "右键任务栏或程序坞图标快速打开最近与固定的会话",
    },
    "pawsh.shortcuts_hud" => "shortcuts_hud" {
        name_en: "Shortcuts Cheat Sheet HUD",
        name_zh: "快捷键速查浮层",
        desc_en: "Hold modifier to view active shortcuts",
        desc_zh: "长按修饰键查看当前快捷键",
    },
    "pawsh.cloud_sync" => "cloud_sync" {
        name_en: "Settings Cloud Sync",
        name_zh: "配置云同步",
        desc_en: "Encrypted sync via Gist, WebDAV, S3, or folder",
        desc_zh: "通过 Gist、WebDAV、S3 或本地目录加密同步",
    },
    "pawsh.snippets" => "snippets" {
        name_en: "Command Snippets",
        name_zh: "命令片段库",
        desc_en: "Reusable command templates with {{var}} placeholders",
        desc_zh: "支持 {{变量}} 占位符的命令模板",
    },
    "pawsh.triggers" => "triggers" {
        name_en: "Output Triggers & Automation",
        name_zh: "输出触发器与自动化",
        desc_en: "Regex triggers for highlights, alerts, and replies",
        desc_zh: "正则触发高亮、通知与自动响应",
    },
    "pawsh.recorder" => "recorder" {
        name_en: "Session Recorder & Logging",
        name_zh: "会话录制与日志",
        desc_en: "Session logs, asciinema playback, and exports",
        desc_zh: "会话日志、asciinema 回放与导出",
    },
    "pawsh.ai" => "ai" {
        name_en: "AI Terminal Assistant (BYOK)",
        name_zh: "AI 终端助手 (BYOK)",
        desc_en: "Opt-in BYOK assistant using OpenAI, Anthropic, Gemini, or Ollama",
        desc_zh: "按需启用的自备密钥助手（OpenAI / Anthropic / Gemini / Ollama）",
    },
    // Remote & Transports (8)
    "pawsh.ssh" => "ssh" {
        name_en: "SSH Client",
        name_zh: "SSH 客户端",
        desc_en: "SSH client, host sidebar, and config import",
        desc_zh: "SSH 连接、主机侧边栏与配置导入",
    },
    "pawsh.sftp" => "sftp" {
        name_en: "SFTP File Transfer",
        name_zh: "SFTP 文件传输",
        desc_en: "Dual-pane SFTP browser and transfer queue",
        desc_zh: "双栏 SFTP 浏览与传输队列",
    },
    "pawsh.scp" => "scp" {
        name_en: "Drag-and-Drop SFTP Transfer",
        name_zh: "拖放 SFTP 传输",
        desc_en: "Drop files onto SSH panes to upload",
        desc_zh: "拖放文件到 SSH 窗格上传",
    },
    "pawsh.ssh_tunnels" => "ssh_tunnels" {
        name_en: "SSH Tunnels",
        name_zh: "SSH 隧道",
        desc_en: "Local, remote, and SOCKS5 SSH port forwards",
        desc_zh: "本地、远程与 SOCKS5 端口转发",
    },
    "pawsh.containers" => "containers" {
        name_en: "Docker / Podman / Kubernetes",
        name_zh: "Docker / Podman / Kubernetes 容器",
        desc_en: "Attach to Docker, Podman, and Kubernetes shells",
        desc_zh: "附着 Docker、Podman 与 Kubernetes 终端",
    },
    "pawsh.mosh" => "mosh" {
        name_en: "Mosh Roaming Sessions",
        name_zh: "Mosh 漫游会话",
        desc_en: "Roaming UDP sessions with SSH bootstrap",
        desc_zh: "SSH 引导的 UDP 漫游会话",
    },
    "pawsh.serial" => "serial" {
        name_en: "Serial Console",
        name_zh: "串口终端",
        desc_en: "Serial port terminal with hex view",
        desc_zh: "支持十六进制视图的串口终端",
    },
    "pawsh.telnet" => "telnet" {
        name_en: "Telnet & Raw TCP",
        name_zh: "Telnet 与原始 TCP",
        desc_en: "Telnet and raw TCP socket sessions",
        desc_zh: "Telnet 与原始 TCP 会话",
    },
    "pawsh.vnc" => "vnc" {
        name_en: "VNC Remote Desktop",
        name_zh: "VNC 远程桌面",
        desc_en: "High-performance pure-Rust VNC (RFB 3.8) graphical sessions",
        desc_zh: "高性能纯 Rust VNC (RFB 3.8) 图形远程桌面会话",
    },
    "pawsh.rdp" => "rdp" {
        name_en: "RDP Remote Desktop",
        name_zh: "RDP 远程桌面",
        desc_en: "High-performance pure-Rust RDP (NLA / GFX / HiDPI) graphical sessions",
        desc_zh: "高性能纯 Rust RDP (NLA / GFX / HiDPI) 图形远程桌面会话",
    },
    // Workspace (7)
    "pawsh.tabs" => "tabs" {
        name_en: "Tab Groups & Tree Sidebar",
        name_zh: "标签分组与标签树",
        desc_en: "Tab groups, pinned tabs, and tree sidebar",
        desc_zh: "标签分组、固定标签与标签树侧栏",
    },
    "pawsh.split_panes" => "split_panes" {
        name_en: "Split Panes",
        name_zh: "分屏窗格",
        desc_en: "Split panes, resizing, and pane zoom",
        desc_zh: "分屏布局、拖拽调整与窗格缩放",
    },
    "pawsh.status_bar" => "status_bar" {
        name_en: "Status Bar",
        name_zh: "状态栏",
        desc_en: "Bottom status bar",
        desc_zh: "底部工作区状态栏",
    },
    "pawsh.telemetry" => "telemetry" {
        name_en: "System Info Telemetry",
        name_zh: "系统信息监控",
        desc_en: "CPU, memory, network, and uptime bar",
        desc_zh: "CPU、内存、网络与运行时间栏",
    },
    "pawsh.env_isolation" => "env_isolation" {
        name_en: "Visual Environment Isolation",
        name_zh: "环境视觉隔离",
        desc_en: "Color-coded window borders and badges by environment",
        desc_zh: "按环境着色窗口边框与角标",
    },
    "pawsh.mux" => "mux" {
        name_en: "Terminal Multiplexer (tmux -CC & Pawsh Mux)",
        name_zh: "终端复用器 (tmux -CC 与 Pawsh Mux)",
        desc_en: "tmux -CC control mode and Pawsh Mux sessions",
        desc_zh: "tmux -CC 与 Pawsh Mux 会话",
    },
    "pawsh.external_runtime" => "external_runtime" {
        name_en: "External Plugin Runtime (WASM / Lua)",
        name_zh: "外部插件运行时 (WASM / Lua)",
        desc_en: "Sandboxed WASM and Lua plugins from plugins/external/",
        desc_zh: "plugins/external/ 沙箱 WASM 与 Lua 插件",
    },
}

/// Combined Core Preferences plugin metadata bundles (`en` + `zh-CN`).
pub const PLUGINS_META_CORE_BUNDLES: &[TranslationBundle] =
    &[PLUGINS_META_CORE_EN, PLUGINS_META_CORE_ZH_CN];

/// Combined OOBE plugin metadata bundles (`en` + `zh-CN`).
pub const PLUGINS_META_OOBE_BUNDLES: &[TranslationBundle] =
    &[PLUGINS_META_OOBE_EN, PLUGINS_META_OOBE_ZH_CN];

/// Resolves the localized display name for `plugin_id` with zero heap allocation for all
/// 32 built-in plugins and stack-assembled `get_parts` lookup for third-party plugins.
#[inline]
#[must_use]
pub fn localized_plugin_name(plugin_id: &str, fallback: &str, i18n: &I18nSnapshot) -> SharedString {
    if let Some(entry) = plugin_meta(plugin_id) {
        return SharedString::new_static(entry.name(i18n.locale()));
    }
    i18n.get_parts(&["core.plugins.meta.", plugin_id, ".name"])
        .map_or_else(
            || SharedString::new(fallback),
            LocalizedTextExt::into_shared,
        )
}

/// Resolves the localized short description for `plugin_id` with zero heap allocation for all
/// 32 built-in plugins and stack-assembled `get_parts` lookup for third-party plugins.
#[inline]
#[must_use]
pub fn localized_plugin_desc(plugin_id: &str, fallback: &str, i18n: &I18nSnapshot) -> SharedString {
    if let Some(entry) = plugin_meta(plugin_id) {
        return SharedString::new_static(entry.desc(i18n.locale()));
    }
    i18n.get_parts(&["core.plugins.meta.", plugin_id, ".desc"])
        .map_or_else(
            || SharedString::new(fallback),
            LocalizedTextExt::into_shared,
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::I18nRegistry;
    use std::collections::BTreeSet;

    #[test]
    fn builtin_plugins_meta_has_35_unique_non_empty_entries() {
        assert_eq!(BUILTIN_PLUGINS_META.len(), 35);
        let mut ids = BTreeSet::new();
        let mut slugs = BTreeSet::new();
        for entry in BUILTIN_PLUGINS_META {
            assert!(ids.insert(entry.id), "duplicate plugin id {}", entry.id);
            assert!(
                slugs.insert(entry.slug),
                "duplicate plugin slug {}",
                entry.slug
            );
            assert_eq!(plugin_meta(entry.id), Some(entry));
            assert_ne!(entry.name_en.trim(), "");
            assert_ne!(entry.name_zh_cn.trim(), "");
            assert_ne!(entry.desc_en.trim(), "");
            assert_ne!(entry.desc_zh_cn.trim(), "");
            assert_ne!(
                entry.name_en, entry.name_zh_cn,
                "expected distinct EN/ZH name for {}",
                entry.id
            );
        }
        assert_eq!(plugin_meta("pawsh.nonexistent"), None);
    }

    #[test]
    fn localized_plugin_helpers_resolve_builtin_and_fallback_cleanly() {
        let reg = I18nRegistry::with_core_bundles(Locale::ZhCn);
        let snap = reg.snapshot();
        assert_eq!(
            localized_plugin_name("pawsh.ssh", "Fallback", &snap).as_str(),
            "SSH 客户端"
        );
        assert_eq!(
            localized_plugin_name("third.party", "Custom Tool", &snap).as_str(),
            "Custom Tool"
        );
        assert_eq!(
            localized_plugin_desc("pawsh.snippets", "Fallback", &snap).as_str(),
            "支持 {{变量}} 占位符的命令模板"
        );
    }
}
