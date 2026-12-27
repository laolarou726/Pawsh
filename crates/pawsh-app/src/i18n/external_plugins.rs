//! Compile-time checked bilingual (`en` + `zh-CN`) translation catalog for Pawsh's
//! External Plugin Runtime, Plugin Browser, Permission Approval Modal, and Declarative UI
//! Drawer (`ext_plugins.*` namespace, `P6.1`).

pawsh_core::define_catalog! {
    /// Typed External Plugins & Plugin Browser translation keys under namespace `"ext_plugins"`.
    pub catalog ExternalPluginKey (namespace = "ext_plugins") {
        // Mode & sub-tab labels
        PluginsModeBuiltin => "mode.builtin" {
            en: "Built-in",
            zh_cn: "内置插件",
        },
        PluginsModeExternal => "mode.external" {
            en: "External & Browser",
            zh_cn: "外部插件与浏览器",
        },
        ExtPluginsSubtabInstalled => "subtab.installed" {
            en: "Installed",
            zh_cn: "已安装",
        },
        ExtPluginsSubtabBrowse => "subtab.browse" {
            en: "Browse Index",
            zh_cn: "插件目录",
        },
        ExtPluginsSubtabInstall => "subtab.install" {
            en: "Local / URL",
            zh_cn: "本地 / 链接",
        },
        ExtPluginsSectionTitle => "section.title" {
            en: "EXTERNAL PLUGINS (WASM / LUA)",
            zh_cn: "外部插件（WASM / LUA）",
        },
        ExtPluginsUnavailableTitle => "unavailable.title" {
            en: "External Plugin Runtime Disabled",
            zh_cn: "外部插件运行时未启用",
        },
        ExtPluginsUnavailableDesc => "unavailable.desc" {
            en: "This build was compiled without the external-plugins feature. Rebuild with default features to install and run WASM or Lua plugins.",
            zh_cn: "当前构建未启用 external-plugins 特性。请使用默认特性重新构建以安装和运行 WASM / Lua 插件。",
        },
        ExtPluginsEmptyTitle => "empty.title" {
            en: "No External Plugins Installed",
            zh_cn: "尚未安装外部插件",
        },
        ExtPluginsEmptyDesc => "empty.desc" {
            en: "Browse a GitHub-hosted plugin index or install a local .zip / .tar.gz archive or plugin folder.",
            zh_cn: "可从托管于 GitHub 的插件目录浏览安装，或安装本地 .zip / .tar.gz 归档与插件目录。",
        },
        ExtPluginsIndexUrlLabel => "index_url.label" {
            en: "Plugin Index JSON URL",
            zh_cn: "插件索引 JSON 地址",
        },
        ExtPluginsIndexUrlPlaceholder => "index_url.placeholder" {
            en: "https://raw.githubusercontent.com/…/index.json",
            zh_cn: "https://raw.githubusercontent.com/…/index.json",
        },
        ExtPluginsRefreshIndex => "refresh_index" {
            en: "Refresh Index",
            zh_cn: "刷新目录",
        },
        ExtPluginsRefreshing => "refreshing" {
            en: "Fetching…",
            zh_cn: "正在获取…",
        },
        ExtPluginsInstallSourceLabel => "install_source.label" {
            en: "Local Archive, Folder, or Direct HTTPS URL",
            zh_cn: "本地归档、插件目录或 HTTPS 链接",
        },
        ExtPluginsInstallSourcePlaceholder => "install_source.placeholder" {
            en: "/path/to/plugin.zip or https://example.com/plugin.zip",
            zh_cn: "/path/to/plugin.zip 或 https://example.com/plugin.zip",
        },
        ExtPluginsStageReview => "stage_review" {
            en: "Review & Install…",
            zh_cn: "审查权限并安装…",
        },
        ExtPluginsStaging => "staging" {
            en: "Inspecting…",
            zh_cn: "正在检查…",
        },
        ExtPluginsBrowseEmptyTitle => "browse_empty.title" {
            en: "Plugin Catalog Not Loaded",
            zh_cn: "尚未加载插件目录",
        },
        ExtPluginsBrowseEmptyDesc => "browse_empty.desc" {
            en: "Enter a GitHub-hosted plugin index JSON URL above and click Refresh Index.",
            zh_cn: "请在上方输入托管于 GitHub 的插件索引 JSON 地址并点击「刷新目录」。",
        },
        ExtPluginsInstallBtn => "install_btn" {
            en: "Install…",
            zh_cn: "安装…",
        },
        ExtPluginsUpdateBtn => "update_btn" {
            en: "Update…",
            zh_cn: "更新…",
        },
        ExtPluginsUninstallBtn => "uninstall_btn" {
            en: "Uninstall",
            zh_cn: "卸载",
        },
        ExtPluginsOpenPanelBtn => "open_panel_btn" {
            en: "Open Panel",
            zh_cn: "打开面板",
        },
        ExtPluginsPermissionsHeader => "permissions_header" {
            en: "LIVE PERMISSIONS",
            zh_cn: "实时权限开关",
        },
        ExtPluginsAllowedDomains => "allowed_domains" {
            en: "Allowed domains:",
            zh_cn: "允许域名：",
        },
        ExtPluginsAllowedPaths => "allowed_paths" {
            en: "Allowed paths:",
            zh_cn: "允许目录：",
        },
        ExtPluginsSigVerified => "sig.verified" {
            en: "Verified Signature",
            zh_cn: "已验证签名",
        },
        ExtPluginsSigSignedUnverified => "sig.signed_unverified" {
            en: "Signed (Unverified)",
            zh_cn: "已签名（待校验）",
        },
        ExtPluginsSigUnsigned => "sig.unsigned" {
            en: "Unsigned",
            zh_cn: "未签名",
        },
        ExtPluginsSigInvalid => "sig.invalid" {
            en: "Invalid Signature",
            zh_cn: "签名无效",
        },
        ExtPluginsRuntimeWasm => "runtime.wasm" {
            en: "WASM",
            zh_cn: "WASM",
        },
        ExtPluginsRuntimeLua => "runtime.lua" {
            en: "Lua",
            zh_cn: "Lua",
        },
        ExtPluginsCompatOk => "compat.ok" (fn ext_plugins_compat_ok(api, min_ver)) {
            en: "API v{api} · Pawsh >= {min_ver}",
            zh_cn: "API v{api} · 需 Pawsh >= {min_ver}",
        },
        ExtPluginsCompatApiOnly => "compat.api_only" (fn ext_plugins_compat_api_only(api)) {
            en: "API v{api}",
            zh_cn: "API v{api}",
        },
        ExtPluginsCompatBad => "compat.bad" {
            en: "Incompatible",
            zh_cn: "版本不兼容",
        },
        ExtPluginsCompatErrApi => "compat.err_api" (fn ext_plugins_compat_err_api(found, expected)) {
            en: "API v{found} is unsupported (requires API v{expected}).",
            zh_cn: "不支持 API v{found}（需要 API v{expected}）。",
        },
        ExtPluginsCompatErrMinVer => "compat.err_min_ver" (fn ext_plugins_compat_err_min_ver(min_ver, cur_ver)) {
            en: "Requires Pawsh >= {min_ver} (current {cur_ver}).",
            zh_cn: "需要 Pawsh >= {min_ver}（当前 {cur_ver}）。",
        },
        ExtPluginsCompatErrInvalidSemver => "compat.err_invalid_semver" (fn ext_plugins_compat_err_invalid_semver(err)) {
            en: "Invalid min_pawsh_version: {err}",
            zh_cn: "无效的 min_pawsh_version：{err}",
        },
        ExtPluginsStatusInstalled => "status.installed" (fn ext_plugins_status_installed(id)) {
            en: "Installed external plugin '{id}'.",
            zh_cn: "已安装外部插件「{id}」。",
        },
        ExtPluginsStatusUninstalled => "status.uninstalled" (fn ext_plugins_status_uninstalled(id)) {
            en: "Uninstalled external plugin '{id}'.",
            zh_cn: "已卸载外部插件「{id}」。",
        },
        ExtPluginsErrManifestIdMismatch => "err.manifest_id_mismatch" (fn ext_plugins_err_manifest_id_mismatch(found, expected)) {
            en: "Manifest plugin ID '{found}' does not match catalog entry '{expected}'.",
            zh_cn: "清单插件 ID「{found}」与目录条目「{expected}」不匹配。",
        },
        ExtPluginsErrCommandFailed => "err.command_failed" (fn ext_plugins_err_command_failed(cmd, err)) {
            en: "External plugin command '{cmd}' failed: {err}",
            zh_cn: "外部插件命令「{cmd}」执行失败：{err}",
        },
        ExtPluginsErrPanelRefreshFailed => "err.panel_refresh_failed" (fn ext_plugins_err_panel_refresh_failed(panel, err)) {
            en: "Failed to refresh external panel '{panel}': {err}",
            zh_cn: "刷新外部插件面板「{panel}」失败：{err}",
        },
        ExtPluginsInstalledBadge => "installed_badge" {
            en: "Installed",
            zh_cn: "已安装",
        },
        ExtPluginsUpdateAvailableBadge => "update_available_badge" {
            en: "Update Available",
            zh_cn: "有可用更新",
        },

        // Install & Permission Approval Modal
        ExtPermModalTitleInstall => "perm_modal.title_install" {
            en: "Install External Plugin",
            zh_cn: "安装外部插件",
        },
        ExtPermModalTitleUpdate => "perm_modal.title_update" {
            en: "Update External Plugin",
            zh_cn: "更新外部插件",
        },
        ExtPermModalSubtitle => "perm_modal.subtitle" {
            en: "Review compatibility, signature verification, and every requested capability before enabling this plugin.",
            zh_cn: "在启用此插件前，请仔细审查版本兼容性、签名状态及请求的各项权限。",
        },
        ExtPermModalSha256 => "perm_modal.sha256" {
            en: "SHA-256",
            zh_cn: "SHA-256 校验和",
        },
        ExtPermModalSource => "perm_modal.source" {
            en: "Source",
            zh_cn: "安装来源",
        },
        ExtPermModalRequestedCaps => "perm_modal.requested_caps" {
            en: "REQUESTED CAPABILITIES",
            zh_cn: "请求的权限列表",
        },
        ExtPermModalNoCaps => "perm_modal.no_caps" {
            en: "This plugin requests no special host capabilities.",
            zh_cn: "此插件不请求任何特殊宿主权限。",
        },
        ExtPermModalUnsignedWarn => "perm_modal.unsigned_warn" {
            en: "This package is unsigned (no Ed25519 signature). Only install plugins from authors you trust.",
            zh_cn: "此插件包未包含 Ed25519 数字签名。请仅安装来自可信作者的插件。",
        },
        ExtPermModalInvalidSigWarn => "perm_modal.invalid_sig_warn" {
            en: "Ed25519 signature verification failed — installation is blocked for your safety.",
            zh_cn: "Ed25519 数字签名验证失败 — 为确保安全已阻止安装。",
        },
        ExtPermModalIncompatWarn => "perm_modal.incompat_warn" {
            en: "This plugin is incompatible with this version of Pawsh — installation is blocked.",
            zh_cn: "此插件与当前 Pawsh 版本不兼容 — 已阻止安装。",
        },
        ExtPermModalCancel => "perm_modal.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ExtPermModalApproveInstall => "perm_modal.approve_install" {
            en: "Approve & Install",
            zh_cn: "批准并安装",
        },
        ExtPermModalApproveUpdate => "perm_modal.approve_update" {
            en: "Approve & Update",
            zh_cn: "批准并更新",
        },

        // Capability risk & descriptions
        ExtCapRiskLow => "cap.risk.low" {
            en: "Low",
            zh_cn: "低风险",
        },
        ExtCapRiskMedium => "cap.risk.medium" {
            en: "Medium",
            zh_cn: "中风险",
        },
        ExtCapRiskHigh => "cap.risk.high" {
            en: "High Risk",
            zh_cn: "高风险",
        },
        ExtCapTerminalRead => "cap.terminal_read" {
            en: "Terminal Read",
            zh_cn: "读取终端内容",
        },
        ExtCapTerminalReadDesc => "cap.terminal_read.desc" {
            en: "Read bounded redacted scrollback lines from active terminal sessions",
            zh_cn: "读取活动终端会话中经脱敏且限量的滚动历史内容",
        },
        ExtCapTerminalWrite => "cap.terminal_write" {
            en: "Terminal Write",
            zh_cn: "向终端写入文本",
        },
        ExtCapTerminalWriteDesc => "cap.terminal_write.desc" {
            en: "Send text to non-protected terminal sessions (blocked on PROD/STAGING)",
            zh_cn: "向非受保护终端会话发送文本（PROD/STAGING 环境自动拦截）",
        },
        ExtCapSessionEvents => "cap.session_events" {
            en: "Session Events",
            zh_cn: "会话生命周期事件",
        },
        ExtCapSessionEventsDesc => "cap.session_events.desc" {
            en: "Subscribe to session open, close, focus, title, CWD, and command events",
            zh_cn: "监听会话打开、关闭、切换焦点、标题、工作目录及命令完成事件",
        },
        ExtCapDeclarativeUi => "cap.declarative_ui" {
            en: "Declarative UI Panels",
            zh_cn: "声明式 UI 面板",
        },
        ExtCapDeclarativeUiDesc => "cap.declarative_ui.desc" {
            en: "Render native GPUI drawers and panels with forms, lists, and buttons",
            zh_cn: "通过表单、列表与按钮渲染原生 GPUI 侧边抽屉与面板",
        },
        ExtCapStatusBar => "cap.status_bar" {
            en: "Status Bar",
            zh_cn: "状态栏扩展",
        },
        ExtCapStatusBarDesc => "cap.status_bar.desc" {
            en: "Contribute status pills with labels, icons, tooltips, and click actions",
            zh_cn: "向状态栏添加带标签、图标、提示与点击命令的状态项",
        },
        ExtCapCommandPalette => "cap.command_palette" {
            en: "Command Palette",
            zh_cn: "命令面板",
        },
        ExtCapCommandPaletteDesc => "cap.command_palette.desc" {
            en: "Register commands executable from Pawsh's Command Palette",
            zh_cn: "向 Pawsh 命令面板注册自定义可执行命令",
        },
        ExtCapKeybindings => "cap.keybindings" {
            en: "Keybindings",
            zh_cn: "快捷键",
        },
        ExtCapKeybindingsDesc => "cap.keybindings.desc" {
            en: "Register keyboard shortcuts for plugin commands",
            zh_cn: "为插件命令注册自定义快捷键",
        },
        ExtCapNetworkIo => "cap.network_io" {
            en: "Network Access",
            zh_cn: "网络访问",
        },
        ExtCapNetworkIoDesc => "cap.network_io.desc" {
            en: "Perform HTTPS requests strictly to approved allow-listed domains",
            zh_cn: "仅向已批准的域名白名单发起 HTTPS 网络请求",
        },
        ExtCapFilesystemRead => "cap.filesystem_read" {
            en: "Filesystem Read",
            zh_cn: "只读文件系统",
        },
        ExtCapFilesystemReadDesc => "cap.filesystem_read.desc" {
            en: "Read regular files strictly inside approved allow-listed directories",
            zh_cn: "仅读取已批准目录白名单内的常规文件",
        },
        ExtCapHighlightRules => "cap.highlight_rules" {
            en: "Highlight Rules",
            zh_cn: "输出高亮规则",
        },
        ExtCapHighlightRulesDesc => "cap.highlight_rules.desc" {
            en: "Register regex highlight rules for terminal output rows",
            zh_cn: "为终端输出行注册正则表达式高亮规则",
        },
        ExtCapQuickConnect => "cap.quick_connect" {
            en: "Quick Connect",
            zh_cn: "快速连接",
        },
        ExtCapQuickConnectDesc => "cap.quick_connect.desc" {
            en: "Add custom entries to Quick Connect providers",
            zh_cn: "向快速连接提供器贡献自定义连接项",
        },
        ExtCapSettings => "cap.settings" {
            en: "Plugin Settings",
            zh_cn: "插件设置",
        },
        ExtCapSettingsDesc => "cap.settings.desc" {
            en: "Define and read plugin-scoped persisted settings",
            zh_cn: "声明并读取插件专属的持久化设置项",
        },
        ExtCapToast => "cap.toast" {
            en: "Notifications / Toasts",
            zh_cn: "气泡通知",
        },
        ExtCapToastDesc => "cap.toast.desc" {
            en: "Show non-blocking toast notifications in the workspace",
            zh_cn: "在工作区显示非阻塞式状态气泡通知",
        },
        ExtDrawerTitleFallback => "drawer.title_fallback" {
            en: "External Plugin Panel",
            zh_cn: "外部插件面板",
        },
        ExtDrawerSubmit => "drawer.submit" {
            en: "Submit",
            zh_cn: "提交",
        },
        ExtDrawerClose => "drawer.close" {
            en: "Close Panel",
            zh_cn: "关闭面板",
        },
        ExtDrawerEmptyList => "drawer.empty_list" {
            en: "No items.",
            zh_cn: "暂无内容。",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn external_plugin_catalog_is_valid_in_both_locales() {
        pawsh_core::assert_catalog_valid!(ExternalPluginKey);
        assert_eq!(
            ExternalPluginKey::ExtPluginsSigVerified.resolve(Locale::En),
            "Verified Signature"
        );
        assert_eq!(
            ExternalPluginKey::ExtPluginsSigVerified.resolve(Locale::ZhCn),
            "已验证签名"
        );
        assert_eq!(
            ExternalPluginKey::ext_plugins_compat_ok(2u32, "1.10.0").format_static(Locale::En),
            "API v2 · Pawsh >= 1.10.0"
        );
    }
}
