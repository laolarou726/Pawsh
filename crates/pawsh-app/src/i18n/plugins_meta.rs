//! Single source of truth for localized metadata (names and descriptions) of all 33 built-in
//! and runtime Pawsh plugins (32 built-in plugins + `pawsh.external_runtime`).
//!
//! Generates BOTH the Preferences Plugins tab (`core.plugins.meta.pawsh.<slug>.{name,desc}`)
//! and OOBE Step 3 (`oobe.plugin.<slug>.{name,desc}`) translation bundles from one canonical
//! compile-time table—eliminating cross-catalog drift and per-frame `format!()` allocations.

use crate::i18n::AppSettingsKey;
use gpui_kit::SharedString;
use pawsh_core::{I18nSnapshot, Locale, TranslationBundle};
use pawsh_plugin_api::PluginCategory;
use pawsh_ui::LocalizedTextExt;
use pawsh_ui::icons::IconName;

/// Canonical display category shared by the Preferences -> Plugins manager and OOBE Step 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginDisplayCategory {
    Appearance,
    Productivity,
    Remote,
    Workspace,
}

impl PluginDisplayCategory {
    /// Display order used for filter chips and grouped category sections.
    pub const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Productivity,
        Self::Remote,
        Self::Workspace,
    ];

    /// Stable slug used in GPUI element IDs.
    #[inline]
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Productivity => "productivity",
            Self::Remote => "remote",
            Self::Workspace => "workspace",
        }
    }

    /// Localized label key under `core.plugins.group.*`.
    #[inline]
    #[must_use]
    pub const fn i18n_key(self) -> AppSettingsKey {
        match self {
            Self::Appearance => AppSettingsKey::PluginsGroupAppearance,
            Self::Productivity => AppSettingsKey::PluginsGroupProductivity,
            Self::Remote => AppSettingsKey::PluginsGroupRemote,
            Self::Workspace => AppSettingsKey::PluginsGroupWorkspace,
        }
    }

    /// Semantic Lucide icon matching OOBE Step 3 category headers.
    #[inline]
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Productivity => IconName::Zap,
            Self::Remote => IconName::Server,
            Self::Workspace => IconName::LayoutGrid,
        }
    }

    /// Fallback mapping for third-party/external plugins declaring a [`PluginCategory`].
    #[inline]
    #[must_use]
    pub const fn from_manifest_category(cat: PluginCategory) -> Self {
        match cat {
            PluginCategory::Appearance => Self::Appearance,
            PluginCategory::Transport => Self::Remote,
            PluginCategory::Layout | PluginCategory::Chrome => Self::Workspace,
            PluginCategory::Navigation | PluginCategory::Utility => Self::Productivity,
        }
    }
}

/// Canonical bilingual metadata for a built-in Pawsh plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMetaEntry {
    /// Full plugin identifier (e.g. `"pawsh.ssh"`).
    pub id: &'static str,
    /// Short slug suffix (e.g. `"ssh"`).
    pub slug: &'static str,
    /// Canonical display category matching OOBE Step 3.
    pub category: PluginDisplayCategory,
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
            Locale::ZhCn => self.name_zh_cn,
            _ => self.name_en,
        }
    }

    /// Resolves the canonical localized short description for `locale` with zero allocation.
    #[inline]
    #[must_use]
    pub const fn desc(&self, locale: Locale) -> &'static str {
        match locale {
            Locale::ZhCn => self.desc_zh_cn,
            _ => self.desc_en,
        }
    }
}

macro_rules! define_builtin_plugins_meta {
    (
        $(
            $id:literal => $slug:literal {
                category: $category:expr,
                name_en: $name_en:literal,
                name_zh: $name_zh:literal,
                desc_en: $desc_en:literal,
                desc_zh: $desc_zh:literal $(,)?
            }
        ),* $(,)?
    ) => {
        /// All 35 canonical built-in & runtime Pawsh plugin metadata entries.
        pub const BUILTIN_PLUGINS_META: &[PluginMetaEntry] = &[
            $(
                PluginMetaEntry {
                    id: $id,
                    slug: $slug,
                    category: $category,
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
        category: PluginDisplayCategory::Appearance,
        name_en: "Themes & Color Studio",
        name_zh: "主题与配色工坊",
        desc_en: "Built-in themes, custom palettes, and color editor",
        desc_zh: "内置主题、自定义配色与调色板编辑",
    },
    "pawsh.window_effects" => "window_effects" {
        category: PluginDisplayCategory::Appearance,
        name_en: "Window Effects & Acrylic",
        name_zh: "窗口特效与亚克力",
        desc_en: "Blur, translucency, opacity, and pane focus",
        desc_zh: "模糊、半透明、不透明度与窗格聚焦",
    },
    "pawsh.motion" => "motion" {
        category: PluginDisplayCategory::Appearance,
        name_en: "Smooth Motion",
        name_zh: "流畅动效",
        desc_en: "UI transitions, cursor animations, and reduced-motion support",
        desc_zh: "界面过渡、光标动画与减弱动态效果支持",
    },
    "pawsh.highlighter" => "highlighter" {
        category: PluginDisplayCategory::Appearance,
        name_en: "Output Highlighting",
        name_zh: "输出高亮",
        desc_en: "Keyword and regex output highlighting",
        desc_zh: "关键词与正则输出高亮",
    },
    "pawsh.minimap" => "minimap" {
        category: PluginDisplayCategory::Appearance,
        name_en: "Scrollbar & Minimap",
        name_zh: "滚动条与小地图",
        desc_en: "Scrollback minimap with search markers",
        desc_zh: "带搜索标记的回滚小地图",
    },
    // Productivity (13)
    "pawsh.command_palette" => "command_palette" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Command Palette",
        name_zh: "命令面板",
        desc_en: "Quick search for commands, tabs, and hosts",
        desc_zh: "快速搜索命令、标签页与主机",
    },
    "pawsh.command_blocks" => "command_blocks" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Command Blocks",
        name_zh: "命令块",
        desc_en: "Prompt boundaries, exit codes, and command durations",
        desc_zh: "提示符分块、退出码与耗时",
    },
    "pawsh.intellisense" => "intellisense" {
        category: PluginDisplayCategory::Productivity,
        name_en: "IntelliSense",
        name_zh: "智能补全",
        desc_en: "Command, flag, history, and path completions",
        desc_zh: "命令、参数、历史与路径补全",
    },
    "pawsh.broadcast" => "broadcast" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Command Broadcast",
        name_zh: "命令广播",
        desc_en: "Send input to multiple panes at once",
        desc_zh: "向多个窗格同步发送输入",
    },
    "pawsh.search" => "search" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Console Search",
        name_zh: "终端内容搜索",
        desc_en: "Scrollback search with regex and whole-word",
        desc_zh: "回滚搜索，支持正则与全词匹配",
    },
    "pawsh.notifications" => "notifications" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Command Notifications",
        name_zh: "命令完成通知",
        desc_en: "Desktop alerts when commands finish",
        desc_zh: "命令结束时发送桌面通知",
    },
    "pawsh.quick_launch" => "quick_launch" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Taskbar & Dock Quick Launch",
        name_zh: "任务栏与程序坞快捷历史",
        desc_en: "Recent and pinned sessions in taskbar or dock menu",
        desc_zh: "任务栏或程序坞右键打开最近与固定会话",
    },
    "pawsh.history" => "history" {
        category: PluginDisplayCategory::Productivity,
        name_en: "History Side Panel",
        name_zh: "命令历史侧边栏",
        desc_en: "Dockable local & remote command history side panel with SSH history import",
        desc_zh: "可左右停靠的本地与远程命令历史侧边栏，支持 SSH 远程历史导入",
    },
    "pawsh.shortcuts_hud" => "shortcuts_hud" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Shortcuts Cheat Sheet HUD",
        name_zh: "快捷键速查浮层",
        desc_en: "Hold modifier to view active shortcuts",
        desc_zh: "长按修饰键查看当前快捷键",
    },
    "pawsh.cloud_sync" => "cloud_sync" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Settings Cloud Sync",
        name_zh: "配置云同步",
        desc_en: "Encrypted sync via Gist, WebDAV, S3, or folder",
        desc_zh: "通过 Gist、WebDAV、S3 或本地目录加密同步",
    },
    "pawsh.snippets" => "snippets" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Command Snippets",
        name_zh: "命令片段库",
        desc_en: "Reusable command templates with {{var}} placeholders",
        desc_zh: "支持 {{变量}} 占位符的命令模板",
    },
    "pawsh.runbooks" => "runbooks" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Workflows & Runbooks",
        name_zh: "工作流与操作手册",
        desc_en: "Interactive Markdown runbooks with guarded step runner and Warp YAML import",
        desc_zh: "支持受保护分步执行与 Warp 工作流 YAML 导入的 Markdown 操作手册",
    },
    "pawsh.triggers" => "triggers" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Output Triggers & Automation",
        name_zh: "输出触发器与自动化",
        desc_en: "Regex triggers for highlights, alerts, and replies",
        desc_zh: "正则触发高亮、通知与自动响应",
    },
    "pawsh.recorder" => "recorder" {
        category: PluginDisplayCategory::Productivity,
        name_en: "Session Recorder & Logging",
        name_zh: "会话录制与日志",
        desc_en: "Session logs, asciinema playback, and exports",
        desc_zh: "会话日志、asciinema 回放与导出",
    },
    "pawsh.ai" => "ai" {
        category: PluginDisplayCategory::Productivity,
        name_en: "AI Assistant",
        name_zh: "AI 助手",
        desc_en: "Command generation and diagnostics (OpenAI, Anthropic, Gemini, Ollama)",
        desc_zh: "命令生成与诊断（OpenAI / Anthropic / Gemini / Ollama）",
    },
    // Remote & Transports (10)
    "pawsh.ssh" => "ssh" {
        category: PluginDisplayCategory::Remote,
        name_en: "SSH Client",
        name_zh: "SSH 客户端",
        desc_en: "SSH client, host sidebar, and config import",
        desc_zh: "SSH 连接、主机侧边栏与配置导入",
    },
    "pawsh.sftp" => "sftp" {
        category: PluginDisplayCategory::Remote,
        name_en: "SFTP File Transfer",
        name_zh: "SFTP 文件传输",
        desc_en: "Dual-pane SFTP browser and transfer queue",
        desc_zh: "双栏 SFTP 浏览与传输队列",
    },
    "pawsh.scp" => "scp" {
        category: PluginDisplayCategory::Remote,
        name_en: "Drag-and-Drop SFTP Transfer",
        name_zh: "拖放 SFTP 传输",
        desc_en: "Drop files onto SSH panes to upload",
        desc_zh: "拖放文件到 SSH 窗格上传",
    },
    "pawsh.ssh_tunnels" => "ssh_tunnels" {
        category: PluginDisplayCategory::Remote,
        name_en: "SSH Tunnels",
        name_zh: "SSH 隧道",
        desc_en: "Local, remote, and SOCKS5 SSH port forwards",
        desc_zh: "本地、远程与 SOCKS5 端口转发",
    },
    "pawsh.containers" => "containers" {
        category: PluginDisplayCategory::Remote,
        name_en: "Docker / Podman / Kubernetes",
        name_zh: "Docker / Podman / Kubernetes 容器",
        desc_en: "Attach to Docker, Podman, and Kubernetes shells",
        desc_zh: "附着 Docker、Podman 与 Kubernetes 终端",
    },
    "pawsh.mosh" => "mosh" {
        category: PluginDisplayCategory::Remote,
        name_en: "Mosh Roaming Sessions",
        name_zh: "Mosh 漫游会话",
        desc_en: "Roaming UDP sessions over unstable networks",
        desc_zh: "弱网环境下的 UDP 漫游会话",
    },
    "pawsh.serial" => "serial" {
        category: PluginDisplayCategory::Remote,
        name_en: "Serial Console",
        name_zh: "串口终端",
        desc_en: "Serial port terminal with hex view",
        desc_zh: "支持十六进制视图的串口终端",
    },
    "pawsh.telnet" => "telnet" {
        category: PluginDisplayCategory::Remote,
        name_en: "Telnet & Raw TCP",
        name_zh: "Telnet 与原始 TCP",
        desc_en: "Telnet and raw TCP socket sessions",
        desc_zh: "Telnet 与原始 TCP 会话",
    },
    "pawsh.vnc" => "vnc" {
        category: PluginDisplayCategory::Remote,
        name_en: "VNC Remote Desktop",
        name_zh: "VNC 远程桌面",
        desc_en: "VNC remote desktop sessions",
        desc_zh: "VNC 远程桌面会话",
    },
    "pawsh.rdp" => "rdp" {
        category: PluginDisplayCategory::Remote,
        name_en: "RDP Remote Desktop",
        name_zh: "RDP 远程桌面",
        desc_en: "RDP remote desktop sessions",
        desc_zh: "RDP 远程桌面会话",
    },
    // Workspace (7)
    "pawsh.tabs" => "tabs" {
        category: PluginDisplayCategory::Workspace,
        name_en: "Tab Groups & Tree Sidebar",
        name_zh: "标签分组与标签树",
        desc_en: "Tab groups, pinned tabs, and tree sidebar",
        desc_zh: "标签分组、固定标签与标签树侧栏",
    },
    "pawsh.split_panes" => "split_panes" {
        category: PluginDisplayCategory::Workspace,
        name_en: "Split Panes",
        name_zh: "分屏窗格",
        desc_en: "Horizontal and vertical splits, resizing, and zoom",
        desc_zh: "水平与垂直分屏、调整大小与窗格缩放",
    },
    "pawsh.status_bar" => "status_bar" {
        category: PluginDisplayCategory::Workspace,
        name_en: "Status Bar",
        name_zh: "状态栏",
        desc_en: "Session status, dimensions, and task progress",
        desc_zh: "会话状态、尺寸与任务进度",
    },
    "pawsh.telemetry" => "telemetry" {
        category: PluginDisplayCategory::Workspace,
        name_en: "System Monitor",
        name_zh: "系统监控",
        desc_en: "CPU, memory, network, and uptime bar",
        desc_zh: "CPU、内存、网络与运行时间栏",
    },
    "pawsh.env_isolation" => "env_isolation" {
        category: PluginDisplayCategory::Workspace,
        name_en: "Environment Isolation",
        name_zh: "环境隔离",
        desc_en: "Color-coded window borders and badges by environment",
        desc_zh: "按环境着色窗口边框与角标",
    },
    "pawsh.mux" => "mux" {
        category: PluginDisplayCategory::Workspace,
        name_en: "Terminal Multiplexer",
        name_zh: "终端复用器",
        desc_en: "tmux -CC and persistent Pawsh Mux sessions",
        desc_zh: "tmux -CC 与持久化 Pawsh Mux 会话",
    },
    "pawsh.external_runtime" => "external_runtime" {
        category: PluginDisplayCategory::Workspace,
        name_en: "External Plugins",
        name_zh: "外部插件运行时",
        desc_en: "Sandboxed WASM and Lua extensions",
        desc_zh: "沙箱化 WASM 与 Lua 扩展插件",
    },
}

/// Classifies a plugin into its display category, preferring canonical built-in metadata and
/// falling back to [`PluginManifest::category`] for third-party/external plugins.
#[inline]
#[must_use]
pub fn classify_plugin_category(
    plugin_id: &str,
    manifest_category: PluginCategory,
) -> PluginDisplayCategory {
    plugin_meta(plugin_id).map_or_else(
        || PluginDisplayCategory::from_manifest_category(manifest_category),
        |entry| entry.category,
    )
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
    if !i18n.has_overrides()
        && i18n.locale().is_builtin()
        && let Some(entry) = plugin_meta(plugin_id)
    {
        return SharedString::new_static(entry.name(i18n.locale()));
    }
    if let Some(found) = i18n.get_parts(&["core.plugins.meta.", plugin_id, ".name"]) {
        return found.into_shared();
    }
    if let Some(entry) = plugin_meta(plugin_id) {
        return SharedString::new_static(entry.name(i18n.locale()));
    }
    SharedString::new(fallback)
}

/// Resolves the localized short description for `plugin_id` with zero heap allocation for all
/// 32 built-in plugins and stack-assembled `get_parts` lookup for third-party plugins.
#[inline]
#[must_use]
pub fn localized_plugin_desc(plugin_id: &str, fallback: &str, i18n: &I18nSnapshot) -> SharedString {
    if !i18n.has_overrides()
        && i18n.locale().is_builtin()
        && let Some(entry) = plugin_meta(plugin_id)
    {
        return SharedString::new_static(entry.desc(i18n.locale()));
    }
    if let Some(found) = i18n.get_parts(&["core.plugins.meta.", plugin_id, ".desc"]) {
        return found.into_shared();
    }
    if let Some(entry) = plugin_meta(plugin_id) {
        return SharedString::new_static(entry.desc(i18n.locale()));
    }
    SharedString::new(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::I18nRegistry;
    use std::collections::BTreeSet;

    #[test]
    fn builtin_plugins_meta_has_37_unique_non_empty_entries() {
        assert_eq!(BUILTIN_PLUGINS_META.len(), 37);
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

    #[test]
    fn classify_plugin_category_matches_oobe_catalog_and_external_fallback() {
        use crate::oobe::state::{OobePluginCategory, full_catalog_plugin_options};

        let oobe_catalog = full_catalog_plugin_options();
        assert_eq!(oobe_catalog.len(), BUILTIN_PLUGINS_META.len());

        for opt in &oobe_catalog {
            let expected = match opt.category {
                OobePluginCategory::Appearance => PluginDisplayCategory::Appearance,
                OobePluginCategory::Productivity => PluginDisplayCategory::Productivity,
                OobePluginCategory::RemoteSsh => PluginDisplayCategory::Remote,
                OobePluginCategory::Workspace => PluginDisplayCategory::Workspace,
            };
            // Pass an arbitrary unrelated manifest category to ensure built-in metadata wins.
            assert_eq!(
                classify_plugin_category(&opt.id, PluginCategory::Utility),
                expected,
                "category mismatch between plugins_meta and OOBE for {}",
                opt.id
            );
        }

        // External/unknown plugins fall back cleanly via PluginManifest::category.
        assert_eq!(
            classify_plugin_category("com.example.transport", PluginCategory::Transport),
            PluginDisplayCategory::Remote
        );
        assert_eq!(
            classify_plugin_category("com.example.appearance", PluginCategory::Appearance),
            PluginDisplayCategory::Appearance
        );
        assert_eq!(
            classify_plugin_category("com.example.layout", PluginCategory::Layout),
            PluginDisplayCategory::Workspace
        );
        assert_eq!(
            classify_plugin_category("com.example.chrome", PluginCategory::Chrome),
            PluginDisplayCategory::Workspace
        );
        assert_eq!(
            classify_plugin_category("com.example.nav", PluginCategory::Navigation),
            PluginDisplayCategory::Productivity
        );
        assert_eq!(
            classify_plugin_category("com.example.util", PluginCategory::Utility),
            PluginDisplayCategory::Productivity
        );
    }
}
