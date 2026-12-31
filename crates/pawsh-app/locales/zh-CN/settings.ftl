# Fluent translation catalog `AppSettingsKey` (`core.*`) — Simplified Chinese (`zh-CN`)

# Preferences modal header subtitles
core-subtitle-core_mode = { $theme } · 纯核心模式
core-subtitle-one_plugin = { $theme } · 已启用 1 个插件
core-subtitle-many_plugins = { $theme } · 已启用 { $count } 个插件
core-subtitle-plugins =
    { $theme } · { $count ->
        [0] 纯核心模式
       *[other] 已启用 { $count } 个插件
    }

# Preferences navigation rail groups & built-in tabs
core-prefs-group-general = 通用
core-prefs-group-appearance = 外观
core-prefs-group-ai_agents = AI 与智能体
core-prefs-group-tools = 终端增强
core-prefs-group-workflow = 效率与同步
core-prefs-group-ssh_transfers = SSH 与传输
core-prefs-group-protocols = 协议与安全
core-prefs-group-extensions = 扩展插件
core-prefs-nav-expand_group = 展开分组
core-prefs-nav-collapse_group = 收起分组
core-prefs-layout-label = 视图布局
core-prefs-layout-flat = 平铺
core-prefs-layout-sub_menu = 子菜单
core-prefs-layout-flat_tip = 在单一滚动页面中平铺显示当前分类的全部设置
core-prefs-layout-sub_menu_tip = 使用类似 macOS 系统设置的二级子菜单，按主题选择后再查看对应设置
core-prefs-submenu-back_tip = 返回 { $category }
core-prefs-submenu-hint = 选择上方任意主题查看对应设置，或在顶部栏切换为“平铺”视图一次浏览全部内容。
core-prefs-submenu-status_on = 已开启
core-prefs-submenu-status_off = 已关闭
core-prefs-submenu-installed_count = 已安装 { $count } 个
core-tab-about = 关于
core-tab-ai_mcp = AI 与 MCP
core-tab-keybindings = 快捷键
core-tab-workspace = 工作区与窗口
core-tab-desc-terminal = 默认配置文件、Shell 集成、字体与光标、输入与响铃、命令历史及应用日志
core-tab-desc-keybindings = 搜索、录制、解绑与排查全局及插件键盘快捷键冲突
core-tab-desc-workspace = 界面语言、界面缩放、标题栏、窗口与关闭确认、会话恢复及 Quake 下拉窗口
core-tab-desc-plugins = 启停内置功能插件，或安装与管理外部 WASM / Lua 扩展
core-tab-desc-about = 版本信息、自动更新、更新日志与配置导出导入或重置
core-tab-desc-ai_mcp = 面向外部 AI 客户端与编程智能体的本地 Pawsh MCP 服务器桥接
core-ai_mcp-fallback_notice = 内置 AI 助手插件当前未启用。你仍可在此控制本地 Pawsh MCP 服务器桥接，供外部 AI 工具经授权后连接。

# In-page sub-category filters for multi-section built-in tabs
core-term-cat-all = 全部
core-term-cat-general = 常规与 Shell
core-term-cat-general_desc = 默认终端配置文件、起始工作目录与 Shell 自动集成
core-term-cat-display = 字体与光标
core-term-cat-display_desc = 字体回退链、字号、行高、OpenType 连字、光标样式与输出显示
core-term-cat-input = 输入与响铃
core-term-cat-input_desc = 键盘映射、鼠标与剪贴板行为、多行粘贴安全确认及终端响铃
core-term-cat-history = 历史与仿真
core-term-cat-history_desc = 回滚历史行数、命令历史与幽灵建议、终端仿真及最低对比度
core-term-cat-system = 系统与日志
core-term-cat-system_desc = 会话标题、应用日志目录、初始向导与备份入口
core-ws-cat-all = 全部
core-ws-cat-interface = 界面与顶栏
core-ws-cat-interface_desc = 界面语言、整体缩放、紧凑密度、偏好设置布局、顶部标题栏按钮与侧边栏停靠位置
core-ws-cat-window = 窗口与会话
core-ws-cat-window_desc = 工作区与滚动历史恢复、启动窗口尺寸、关闭确认、活动会话位置、窗口置顶与系统托盘
core-ws-cat-quake = Quake 下拉
core-ws-cat-quake_desc = Quake 下拉窗口停靠边缘、尺寸占比、目标显示器、失焦隐藏与界面预设
core-ws-quake-disabled_hint = 启用上方 Quake 下拉窗口后可配置选项。
core-plugins-sub-builtin_desc = 按分类启用、停用与搜索 Pawsh 内置的外观、效率与远程传输模块
core-plugins-sub-external_desc = 安装、更新与管理外部 WASM / Lua 插件目录及运行权限
core-about-cat-all = 全部
core-about-cat-updates = 更新与版本日志
core-about-cat-updates_desc = 版本更新日志、发布渠道、自动检查频率与已跳过版本管理
core-about-cat-backup = 备份与重置
core-about-cat-backup_desc = 导出或导入便携式配置包（.zip）并预览差异，或恢复默认配置
core-about-cat-info = 构建与链接

# Sub-menu Level-1 overview summaries & live row badges
core-term-overview-profile = 默认配置
core-term-overview-font = 字体
core-term-overview-scrollback = 回滚
core-term-overview-shell = Shell 集成
core-term-badge-bell_off = 响铃关
core-term-badge-bell_visual = 视觉响铃
core-term-badge-bell_sound = 提示音
core-term-badge-bell_both = 视觉+声音
core-term-badge-paste_guard = 粘贴保护
core-term-badge-log_off = 日志关
core-term-badge-scrollback_k = { $lines } 行
core-term-badge-shell_prefix = Shell：{ $mode }
core-ws-overview-scale = 缩放与密度
core-ws-overview-restore = 会话恢复
core-ws-overview-quake = Quake 下拉
core-ws-overview-language = 语言
core-ws-badge-restore_on = 恢复开
core-ws-badge-restore_off = 恢复关
core-plugins-overview-builtin = 内置模块
core-plugins-overview-external = 外部扩展
core-plugins-overview-faulted = { $count } 个异常
core-plugins-overview-core_only = 仅核心
core-about-channel_label = 更新渠道
core-about-channel_auto = { $channel } · 自动
core-about-channel_manual = { $channel } · 手动
core-about-schema_badge = 架构 v{ $version }
core-about-release_date = 发布于 { $date }

# Generic settings action
core-action-apply = 应用

# Language section
core-language-section = 界面语言
core-language-auto_hint = 自动 ({ $locale })

# Default local terminal profile & profile switcher popover
core-profiles-section = 默认终端配置文件
core-profiles-popover_title = 终端配置文件
core-profiles-auto_default = 自动（系统默认）
core-profiles-source-wt = Windows Terminal · { $count }
core-profiles-source-system = 系统检测 · { $count }
core-profiles-refresh = 刷新
core-profiles-manage = 配置默认配置文件…
core-profiles-empty = 未检测到本地配置文件
core-profiles-appearance-customize = 自定义配置文件外观
core-profiles-appearance-title = 配置文件外观 · { $name }
core-profiles-appearance-custom_badge = 自定义
core-profiles-appearance-save = 保存外观设置
core-profiles-appearance-cancel = 取消
core-profiles-appearance-bg_picker_prompt = 选择终端背景图片

# New local session starting working folder
core-working_dir-section = 新建会话工作目录
core-working_dir-mode-label = 起始工作目录
core-working_dir-mode-profile_default = 默认
core-working_dir-mode-reuse_current = 当前目录
core-working_dir-mode-custom = 自定义
core-working_dir-mode-ask = 每次询问
core-working_dir-mode-desc-profile_default = 使用所选配置文件或系统 Shell 的默认目录
core-working_dir-mode-desc-reuse_current = 沿用当前活动本地终端标签页所在的工作目录
core-working_dir-mode-desc-custom = 新建本地终端会话时在下方指定的自定义目录中打开
core-working_dir-mode-desc-ask = 每次新建本地终端会话时弹出文件夹选择器
core-working_dir-custom-label = 自定义工作目录
core-working_dir-custom-placeholder = 输入起始工作目录路径…
core-working_dir-browse = 浏览…
core-working_dir-reset = 清除
core-working_dir-picker_prompt = 选择默认工作目录
core-working_dir-saved = 已保存自定义工作目录
core-working_dir-cleared = 已清除自定义工作目录
core-working_dir-invalid = 文件夹不存在：{ $path }

# Automatic shell-integration injection & legacy rc-patch migration
core-shell_integration-section = Shell 集成
core-shell_integration-mode-label = 注入模式
core-shell_integration-mode-auto = 自动
core-shell_integration-mode-manual = 手动
core-shell_integration-mode-off = 关闭
core-shell_integration-mode-desc-auto = 启动时自动注入 OSC 133/7/1337，不修改 rc 文件（新标签生效）
core-shell_integration-mode-desc-manual = 跳过自动注入，手动配置 Shell 启动文件
core-shell_integration-mode-desc-off = 对新建本地标签页禁用 Shell 集成
core-shell_integration-legacy-label = 旧版 RC 配置文件补丁
core-shell_integration-legacy-subtitle = 检测并移除 Shell 配置文件中旧版 Pawsh OSC 133 代码块
core-shell_integration-legacy-scan_btn = 扫描配置文件
core-shell_integration-legacy-rescan_btn = 重新扫描
core-shell_integration-legacy-scanning = 正在扫描…
core-shell_integration-legacy-remove_btn = 移除旧版 RC 补丁
core-shell_integration-legacy-removing = 正在移除…
core-shell_integration-legacy-none_found = 未检测到旧版 Pawsh 配置文件补丁。
core-shell_integration-legacy-found_summary = 检测到 { $count } 个包含旧版 Pawsh 补丁的配置文件，可安全移除。
core-shell_integration-legacy-malformed_badge = 标记未闭合（已跳过）
core-shell_integration-legacy-lines_badge = { $lines } 行
core-shell_integration-legacy-removed = 已安全移除 { $files } 中的旧版 Pawsh 补丁，其余配置均原样保留。
core-shell_integration-legacy-error = 无法更新 { $path }：{ $error }

# Font fallback chain, typography & OpenType ligatures/features
core-font-section = 字体
core-font-input_placeholder = 添加自定义字体名称…
core-font-add = 添加
core-font-group-icon = 图标字体
core-font-group-mono = 等宽字体
core-font-group-cjk = 中文 / CJK 字体
core-font-specimen-title = 预览
core-font-role-primary = 主字体
core-font-role-icon = 图标
core-font-role-cjk = 中文
core-font-role-emoji = 表情
core-font-role-fallback = 回退
core-font-size_section = 字体大小
core-font-line_height_section = 行高
core-font-typography_section = 排版与连字
core-font-ligatures = 字体连字
core-font-opentype_features = OpenType 特性
core-font-feature-calt = 上下文替代
core-font-feature-liga = 标准连字
core-font-feature-ss01 = 样式集 01
core-font-feature-ss02 = 样式集 02
core-font-feature-zero = 斜杠零 0
core-font-feature-cv01 = 字形变体 01
core-font-feature-dlig = 可选连字

# Cursor style & blink
core-cursor-section = 光标
core-cursor-style_section = 光标形状
core-cursor-shape-block = 方块
core-cursor-shape-beam = 竖线
core-cursor-shape-underline = 下划线
core-cursor-blink_section = 闪烁方式
core-cursor-blink_rate_section = 闪烁频率
core-output_display-section = 输出显示

# Terminal behavior toggles
core-toggle-bold_as_bright = 粗体高亮
core-toggle-show_line_timestamps = 显示输出行时间戳
core-toggle-show_line_timestamps_desc = 在本地与远程会话的每行输出左侧显示 [HH:MM:SS] 时间戳（全屏 TUI 应用中自动隐藏）
core-toggle-copy_on_select = 选中即复制
core-toggle-smart_ctrl_c = 智能 Ctrl+C
core-toggle-smart_ctrl_c_desc = 有选区时复制，否则发送 SIGINT
core-toggle-ctrl_v_paste = Ctrl+V 粘贴
core-toggle-osc52_clipboard = 允许 OSC 52 写入剪贴板
core-toggle-show_running_command_in_title = 在会话标题中显示当前运行命令

# Keyboard / macOS Option-as-Alt
core-keyboard-section = 键盘
core-keyboard-option_as_alt-label = 将 Option 键作为 Meta/Alt
core-keyboard-option_as_alt-off = 关闭
core-keyboard-option_as_alt-left = 左 Option
core-keyboard-option_as_alt-right = 右 Option
core-keyboard-option_as_alt-both = 两侧
core-keyboard-option_as_alt-desc-none = 保留 macOS 键盘字符组合（@、€、[、]、\、|、~）及死键重音输入
core-keyboard-option_as_alt-desc-left = 左侧 Option 发送 Meta/Alt 转义序列；右侧 Option 保留字符组合（依赖硬件修饰键标志）
core-keyboard-option_as_alt-desc-right = 右侧 Option 发送 Meta/Alt 转义序列；左侧 Option 保留字符组合（依赖硬件修饰键标志）
core-keyboard-option_as_alt-desc-both = 两侧 Option 均发送 Meta/Alt 转义序列（ESC + 按键或 Kitty CSI u Alt 修饰符）
core-keyboard-auto_switch_ime-label = 终端区域自动切换英文输入法
core-keyboard-auto_switch_ime-desc = 当焦点进入终端区域时，自动将系统输入法切换为英文 / ASCII 模式

# Clipboard & mouse + OSC 52 read policy
core-clipboard-section = 剪贴板与鼠标
core-clipboard-right_click_label = 右键点击行为
core-clipboard-right_click-context_menu = 右键菜单
core-clipboard-right_click-quick_copy_paste = 快捷复制 / 粘贴
core-clipboard-right_click-paste = 直接粘贴
core-clipboard-middle_click_label = 中键点击行为
core-clipboard-middle_click-off = 关闭
core-clipboard-middle_click-paste = 直接粘贴
core-clipboard-middle_click-context_menu = 右键菜单
core-clipboard-click_move_cursor_label = 鼠标点击移动光标
core-clipboard-click_move_cursor-off = 关闭
core-clipboard-click_move_cursor-alt_click = Alt+点击
core-clipboard-click_move_cursor-option_click = Option+点击
core-clipboard-click_move_cursor-click = 左键点击
core-clipboard-read_policy-label = 剪贴板读取策略
core-clipboard-read_policy-disabled = 禁用
core-clipboard-read_policy-prompt = 每次询问
core-clipboard-read_policy-allow = 允许

# Multi-line paste safety settings
core-paste_safety-section = 多行粘贴
core-paste_safety-confirm_multiline = 多行粘贴前弹窗确认
core-paste_safety-threshold_label = 触发行数阈值
core-paste_safety-lines = { $count } 行
core-paste_safety-skip_bracketed = 括号粘贴模式跳过确认
core-paste_safety-always_protected = 受保护环境中始终确认

# Bell settings (visual + audio)
core-audio_bell-section = 终端响铃
core-bell-visual_bell-title = 视觉响铃
core-bell-visual_bell-subtitle = 收到终端响铃 (BEL) 时在对应窗格边缘短暂高亮提示
core-audio_bell-mode_label = 提示音
core-audio_bell-mode-off = 关闭
core-audio_bell-mode-system = 系统提示音
core-audio_bell-mode-custom = 自定义音频
core-audio_bell-custom_file = 自定义音频文件
core-audio_bell-path_placeholder = /path/to/bell.wav

# Window settings
core-window-section = 会话标题
core-window-close_behavior_label = 存在活动会话时关闭窗口
core-window-close_behavior-confirm = 询问确认
core-window-close_behavior-exit_now = 直接退出

# Scrollback
core-scrollback-section = 回滚历史行数
core-scrollback-lines = { $count } 行

# Application logging
core-logging-section = 应用日志
core-logging-enabled = 写入日志文件
core-logging-level-error = 错误
core-logging-level-warn = 警告
core-logging-level-info = 信息
core-logging-level-debug = 调试
core-logging-level-trace = 追踪
core-logging-dir_label = 日志目录
core-logging-dir_placeholder = 默认日志目录
core-logging-dir_browse = 浏览…
core-logging-dir_picker_prompt = 选择日志目录
core-logging-dir_reset = 恢复默认
core-logging-dir_switched_live = 日志目录已实时切换（无需重启）。
core-logging-dir_reset_live = 已恢复默认日志目录（实时生效）。
core-logging-dir_invalid = 无法使用该日志目录（{ $error }），将继续使用当前目录。
core-logging-dir_fallback_warning = 配置的日志目录“{ $path }”不可用（{ $error }），已回退到默认目录。

# Setup wizard (OOBE launcher) & quick links
core-oobe-section = 初始设置向导
core-oobe-desc = 重新选择主题、字体、默认 Shell 与插件预设
core-oobe-run_btn = 重新运行初始向导
core-quick_link-backup-title = 配置备份与重置
core-quick_link-backup-desc = 导出或导入配置包（.zip），或前往「关于 → 备份与重置」恢复默认配置
core-quick_link-backup-btn = 前往备份与重置

# About & Updates tab and notifications
core-about-tagline = 终端模拟器与 SSH 客户端
core-about-info_section = 构建与环境信息
core-about-whats_new_section = 版本更新日志
core-about-full_changelog = 完整更新日志
core-about-release_notes_empty = 当前构建未内置更新日志。
core-about-copy_info = 复制信息
core-about-version = 版本
core-about-target = 目标平台
core-about-distribution = 分发格式
core-about-plugins = 插件
core-about-plugins_active = 已启用 { $active } / { $total }
core-about-plugins_pure_core = 仅核心
core-about-license = 开源协议
core-about-license_value = MIT 许可证
core-about-link-website = 官方网站
core-about-link-github = GitHub
core-about-link-releases = 版本发布
core-about-link-issues = 问题反馈
core-updates-badge_available = v{ $version } 可用
core-updates-badge_ready = 可立即安装
core-updates-badge_installing = 正在安装…
core-updates-idle_desc = 从 GitHub Releases 检查更新
core-updates-checking = 正在检查 GitHub Releases…
core-updates-up_to_date = 当前已是最新版本
core-updates-last_checked = 上次检查：{ $time }
core-updates-check_now = 立即检查
core-updates-available_title = 发现新版本：v{ $current } → v{ $latest }
core-updates-prerelease_badge = 测试版
core-updates-sha_present = 已附 SHA-256 校验
core-updates-sha_missing = 缺少校验和
core-updates-download_btn = 下载更新
core-updates-release_notes = 更新日志
core-updates-skip_version = 跳过此版本
core-updates-downloading = 正在下载 v{ $version }…
core-updates-ready_title = v{ $version } 已就绪
core-updates-install_restart = 安装并重启
core-updates-prepare_manual = 准备更新
core-updates-reveal_file = 打开文件位置
core-updates-copy_command = 复制命令
core-updates-installing = 正在安装 v{ $version } 并重启…
core-updates-error_prefix = 更新出错：{ $error }
core-updates-retry = 重试
core-updates-open_releases = 打开 GitHub Releases
core-updates-repo_label = 更新源：github.com/{ $repo }
core-updates-auto_check = 自动检查更新
core-updates-channel-section = 发布渠道
core-updates-channel-stable = 稳定版
core-updates-channel-prerelease = 测试版
core-updates-interval-section = 检查频率
core-updates-interval-6h = 每 6 小时
core-updates-interval-24h = 每天
core-updates-interval-168h = 每周
core-updates-skipped_hint = 已跳过 v{ $version }
core-updates-clear_skipped = 恢复提醒
core-updates-toast_message = 发现新版本 Pawsh v{ $version }
core-updates-toast_action = 去更新
core-updates-install_kind-windows_installer = Windows 安装版
core-updates-install_kind-windows_portable = Windows 便携版
core-updates-install_kind-macos_app = macOS 应用包
core-updates-install_kind-linux_appimage = Linux AppImage
core-updates-install_kind-linux_tarball = Linux 便携包
core-updates-install_kind-linux_flatpak = Linux Flatpak
core-updates-install_kind-linux_rpm = Linux RPM 包
core-updates-install_kind-linux_deb = Linux Debian 包
core-updates-install_kind-linux_aur = Linux AUR 包
core-updates-install_kind-linux_nix = Linux Nix 套件
core-updates-pkg_managed-badge = 系统包管理器
core-updates-install_kind-development = 开发构建
core-updates-install_kind-manual = 手动安装

# Plugins tab
core-plugins-section = 已安装插件
core-plugins-summary-core_only = 已启用 0 / { $total }
core-plugins-summary-active = 已启用 { $active } / { $total }
core-plugins-pure_core-title = 无可选插件
core-plugins-pure_core-desc = 当前构建仅包含核心终端功能。
core-plugins-error_prefix = 错误：{ $reason }
core-plugins-cap-transport = 传输协议
core-plugins-cap-layout = 布局
core-plugins-cap-sidebar = 侧边栏
core-plugins-cap-status_bar = 状态栏
core-plugins-cap-overlay = 浮层
core-plugins-cap-themes = 主题
core-plugins-cap-window_fx = 窗口特效
core-plugins-cap-motion = 动效
core-plugins-cap-settings = 设置页
core-plugins-cap-terminal_bar = 终端信息栏
core-plugins-cap-pane_overlay = 窗格覆盖层
core-plugins-cap-workspace_view = 工作区视图
core-plugins-cap-highlighter = 输出高亮
core-plugins-cap-env_isolation = 环境隔离
core-plugins-cap-file_drop = 文件拖放
core-plugins-cap-services = 服务
core-plugins-cat-transport = 传输协议
core-plugins-cat-layout = 布局
core-plugins-cat-appearance = 外观
core-plugins-cat-chrome = 界面
core-plugins-cat-navigation = 导航
core-plugins-cat-utility = 实用工具
core-plugins-search_placeholder = 搜索插件…
core-plugins-clear_search = 清空搜索
core-plugins-filter-all = 全部
core-plugins-group-appearance = 外观
core-plugins-group-productivity = 效率
core-plugins-group-remote = 远程与传输
core-plugins-group-workspace = 工作区
core-plugins-group-count = { $active } / { $total }
core-plugins-no_matches = 无匹配的插件
core-plugins-no_matches_desc = 请尝试其他关键词或切换分类。
core-plugins-reset_filters = 重置筛选

# Settings icon-button tooltips
core-tooltip-close = 关闭
core-tooltip-font_move_up = 上移
core-tooltip-font_move_down = 下移
core-tooltip-font_remove = 移除字体
core-tooltip-decrease = 减小
core-tooltip-increase = 增大
core-tooltip-clear = 清除

# Keybindings editor
core-keybindings-section = 键盘快捷键
core-keybindings-reset_all = 全部重置
core-keybindings-conflict_banner = { $count } 处快捷键冲突
core-keybindings-search_placeholder = 搜索快捷键…
core-keybindings-clear_search = 清空搜索
core-keybindings-filter-all = 全部
core-keybindings-filter-customized = 已自定义
core-keybindings-filter-conflicts = 有冲突
core-keybindings-recording_title = 正在录制快捷键
core-keybindings-recording_hint = 按下 { $action } 的快捷键 · Esc 取消
core-keybindings-press_keys = 请按键…
core-keybindings-record = 录制
core-keybindings-cancel_record = 取消
core-keybindings-unbind = 解绑快捷键
core-keybindings-unbound_label = 未绑定
core-keybindings-reset = 恢复默认
core-keybindings-badge-conflict = 冲突
core-keybindings-badge-custom = 自定义
core-keybindings-badge-unbound = 已解绑
core-keybindings-empty = 无匹配的快捷键

# Workspace & Window settings tab
# Workspace & Window tab
core-workspace-section-ui_scale = 界面缩放与风格
core-workspace-ui_scale-title = 整体界面缩放
core-workspace-ui_scale-desc = 独立于终端字体大小，整体缩放顶栏、状态栏、设置面板、提示框与命令块操作按钮
core-workspace-ui_scale-reset = 重置 (100%)
core-workspace-ui_density-title = 界面紧凑风格
core-workspace-ui_density-desc = 标准模式提供舒适留白；紧凑模式减小顶栏、状态栏、控件与弹窗间距
core-workspace-ui_density-comfortable = 标准
core-workspace-ui_density-compact = 紧凑
core-workspace-settings_layout-title = 偏好设置导航布局
core-workspace-settings_layout-desc = 平铺模式在同一页面展开分类下的全部设置；子菜单模式提供类似 macOS 系统设置的二级钻取导航
core-workspace-section-titlebar_buttons = 顶部标题栏按钮
core-workspace-titlebar_buttons-search_title = 标题栏按钮
core-workspace-titlebar_buttons-left_title = 左侧区域
core-workspace-titlebar_buttons-right_title = 右侧区域
core-workspace-titlebar_buttons-desc = 切换顶部标题栏按钮显示（偏好设置始终保留）
core-workspace-titlebar_buttons-show_all = 全部显示
core-workspace-titlebar_buttons-hide_tip = 当前显示在标题栏中 — 点击隐藏
core-workspace-titlebar_buttons-show_tip = 当前已从标题栏隐藏 — 点击显示
core-workspace-section-session = 工作区会话恢复
core-workspace-restore-title = 启动时恢复工作区
core-workspace-restore_bounds-title = 恢复窗口位置与尺寸
core-workspace-closed_history-title = 已关闭标签页历史
core-workspace-section-startup_size = 启动窗口尺寸
core-workspace-startup_size-mode_label = 启动尺寸模式
core-workspace-startup_size-mode-remember = 记住上次
core-workspace-startup_size-mode-custom = 自定义
core-workspace-startup_size-mode-maximized = 最大化
core-workspace-startup_size-dimensions_label = 默认尺寸（像素）
core-workspace-startup_size-width_placeholder = 宽度
core-workspace-startup_size-height_placeholder = 高度
core-workspace-startup_size-use_current = 使用当前尺寸
core-workspace-startup_size-apply_now = 立即应用
core-workspace-startup_size-reset = 重置
core-workspace-startup_size-memorized = 已记住：{ $width } × { $height } px
core-workspace-startup_size-memorized_max = 已记住：{ $width } × { $height } px（最大化）
core-workspace-startup_size-not_memorized = 调整窗口大小时将自动记住
core-workspace-startup_size-current = 当前窗口：{ $width } × { $height } px
core-workspace-section-window = 窗口模式
core-workspace-active_sessions_display-title = 活动会话显示位置
core-workspace-active_sessions_display-top_tab = 顶部标签栏
core-workspace-active_sessions_display-left_list = 左侧列表
core-workspace-active_sessions_display-both = 两者都显示
core-workspace-always_on_top-title = 窗口置顶
core-workspace-minimize_to_tray-title = 最小化到系统托盘
core-workspace-section-quake = QUAKE 下拉窗口
core-workspace-quake-enabled-title = 启用 Quake 下拉窗口
core-workspace-quake-enabled-subtitle = Ctrl+` 切换
core-workspace-quake-edge-label = 停靠边缘
core-workspace-quake-edge-top = 顶部
core-workspace-quake-edge-bottom = 底部
core-workspace-quake-edge-left = 左侧
core-workspace-quake-edge-right = 右侧
core-workspace-quake-height-label = 窗口占比
core-workspace-quake-width-label = 副轴宽度
core-workspace-quake-margin-label = 边缘间距
core-workspace-quake-monitor-label = 显示器
core-workspace-quake-monitor-active = 当前
core-workspace-quake-monitor-primary = 主屏
core-workspace-quake-monitor-custom = 自定义
core-workspace-quake-hide_on_blur-title = 失焦自动隐藏
core-workspace-quake-hide_dock_icon-title = 隐藏程序坞图标
core-workspace-quake-hide_dock_icon-desc = Quake 模式启用时隐藏程序坞与 Cmd+Tab 图标（支持在全屏应用上方呼出）
core-workspace-section-mcp_server = MCP 服务器（外部智能体）
core-workspace-mcp_server-enabled-title = 启用 Pawsh MCP 服务器（pawsh mcp）
core-workspace-mcp_server-enabled-desc = 供外部 MCP 客户端连接的本地 IPC 桥接（每次调用需批准）
core-workspace-section-quake_layout = QUAKE 界面布局
core-workspace-quake-preset-label = 布局预设
core-workspace-quake-preset-standard = 标准
core-workspace-quake-preset-bottom_tabs = 底置标签
core-workspace-quake-preset-minimal = 精简
core-workspace-quake-preset-zen = 专注
core-workspace-quake-swap_bars-title = 互换标签栏与状态栏位置
core-workspace-quake-compact_bars-title = 紧凑顶栏与底栏
core-workspace-quake-tab_bar-label = 标签栏
core-workspace-quake-tab_bar-always = 始终
core-workspace-quake-tab_bar-multi = 多标签
core-workspace-quake-tab_bar-hidden = 隐藏
core-workspace-quake-status_bar-label = 状态栏
core-workspace-quake-status_bar-full = 完整
core-workspace-quake-status_bar-minimal = 精简
core-workspace-quake-status_bar-hidden = 隐藏
core-workspace-quake-hide_window_controls-title = 隐藏窗口控制按钮
core-workspace-quake-hide_toolbar_actions-title = 隐藏工具栏操作按钮
core-workspace-quake-hide_sidebars-title = 隐藏侧边栏与抽屉
core-workspace-quake-hide_accessory_bars-title = 隐藏附加信息栏

# Global Preferences search
core-prefs-search-placeholder = 搜索任意设置…
core-prefs-search-clear = 清除搜索
core-prefs-search-results_tab = 搜索结果
core-prefs-search-results_heading = 找到 { $count } 项关于“{ $query }”的设置
core-prefs-search-truncated_hint = 已显示前 { $shown } / { $total } 项匹配，继续输入可精确筛选
core-prefs-search-empty-title = 未找到匹配的设置
core-prefs-search-empty-desc = 可尝试其他关键词、标签页名称、选项文本或快捷键。
core-prefs-search-reset_btn = 清除搜索
core-prefs-search-scope-all = 全部
core-prefs-search-scope-settings = 设置项
core-prefs-search-scope-keybindings = 快捷键
core-prefs-search-scope-plugins = 插件
core-prefs-search-back_to_results = 返回结果
core-prefs-search-matched_prefix = 匹配：
core-prefs-search-plugin_active = 已启用
core-prefs-search-plugin_inactive = 未启用
core-prefs-search-open_hint = 前往
core-prefs-search-matched_section = 已定位：{ $title }
core-prefs-search-dismiss_highlight = 关闭高亮
core-prefs-search-kbd_hint = ↑↓ 选择 · Enter 前往 · Esc 关闭

# Core Terminal -> Command History & Ghost Text settings (P2.4)
core-history-section = 命令历史与幽灵建议
core-history-enabled-title = 记录命令历史
core-history-enabled-subtitle = 本地存储已完成的 OSC 133 命令并自动脱敏敏感凭据
core-history-ghost_text-title = Fish 风格幽灵文本自动建议
core-history-ghost_text-subtitle = 在光标后显示半透明建议后缀（Right/End 接受全部，Alt+Right 逐词接受）
core-history-ctrl_r_mode-title = Ctrl+R 快捷键行为
core-history-ctrl_r_mode-subtitle = 拦截 Ctrl+R 打开 Pawsh 模糊历史搜索，或透传给 Shell 原生搜索
core-history-ctrl_r_mode-intercept = Pawsh 搜索
core-history-ctrl_r_mode-off = 透传至 Shell
core-history-ignore_space-title = 忽略前导空格命令
core-history-ignore_space-subtitle = 以空格开头的命令不会被记录到历史存储中
core-history-max_entries-title = 历史记录上限
core-history-max_entries-subtitle = 超出上限时自动清理最早的历史记录
core-history-exclude-title = 排除正则表达式
core-history-exclude-subtitle = 匹配以下任意正则的命令均不记录（内置密钥脱敏始终自动启用）
core-history-exclude-placeholder = 添加正则表达式（如 ^mysql\s+-p）…
core-history-exclude-add = 添加
core-history-clear-title = 清空本地历史记录
core-history-clear-subtitle = 本地已存储 { $count } 条命令记录
core-history-clear-button = 清空历史…

# Terminal Emulation, Selection & Readability (P2.5)
core-terminal-emulation-section = 终端仿真与可读性
core-terminal-emulation-term-title = 终端类型 (TERM)
core-terminal-emulation-term-desc = 通告给本地 PTY 与 SSH 会话（已内置 pawsh terminfo 数据库）
core-terminal-emulation-term-placeholder = xterm-256color
core-terminal-emulation-word_separators-title = 双击分词符
core-terminal-emulation-word_separators-desc = 双击选词时用于界定单词边界的分隔字符
core-terminal-emulation-word_separators-reset = 重置
core-terminal-emulation-ambiguous_width-title = 东亚模糊宽度字符
core-terminal-emulation-ambiguous_width-desc = 控制模糊宽度 Unicode 字符（α、─、★、…）占用的单元格宽度
core-terminal-emulation-ambiguous_width-narrow = 窄（1 列）
core-terminal-emulation-ambiguous_width-wide = 宽（2 列）
core-terminal-emulation-minimum_contrast-title = 最低对比度
core-terminal-emulation-minimum_contrast-desc = 自动调整前景色以满足 WCAG 最低对比度标准（保持高对比度主题不变）
core-terminal-emulation-minimum_contrast-off = 关闭
core-terminal-emulation-minimum_contrast-aa = 4.5 AA
core-terminal-emulation-minimum_contrast-aaa = 7.0 AAA
core-terminal-emulation-experimental_bidi-title = 实验性双向文本（Bidi / RTL）
core-terminal-emulation-experimental_bidi-desc = 对希伯来语与阿拉伯语等脚本启用实验性逐行 UAX #9 视觉重排

# Workspace Scrollback Persistence (P2.5)
core-workspace-persist_scrollback-title = 恢复工作区时保留滚动历史
core-workspace-persist_scrollback-desc = 按窗格压缩保存滚动历史并在恢复工作区时还原
core-workspace-scrollback_max_lines-title = 保存的滚动历史行数
core-workspace-encrypt_scrollback-title = 静态加密滚动历史
core-workspace-encrypt_scrollback-desc = 使用系统钥匙串密钥通过 AES-256-GCM 加密本地滚动历史

# Workspace Side Panel Positions (Left / Right) (P5.7)
core-workspace-section-panel_positions = 侧边栏位置（左侧 / 右侧）
core-workspace-panel_positions-search_title = 插件侧边栏停靠位置
core-workspace-panel_positions-desc = 设置已启用侧边栏插件的左右停靠位置
core-workspace-panel_positions-reset = 恢复默认
core-workspace-panel_positions-empty = 当前没有已启用的侧边栏插件
core-workspace-panel_positions-left = 左侧
core-workspace-panel_positions-right = 右侧

# About / Advanced: Settings Export, Import Preview Diff, and Reset All Settings (P6.4)
core-about-settings_bundle-section = 备份与重置
core-about-settings_bundle-title = 配置备份与迁移
core-about-settings_bundle-desc = 导出或导入不含凭据的配置包（.zip），或重置为默认配置。
core-about-settings_bundle-export = 导出配置…
core-about-settings_bundle-import = 导入配置…
core-about-settings_bundle-reset = 重置所有设置…
core-about-settings_bundle-import_modal-title = 导入配置预览
core-about-settings_bundle-import_modal-meta = 导出自 Pawsh v{ $version } · { $exported_at }
core-about-settings_bundle-import_modal-files_heading = 配置包内文件
core-about-settings_bundle-import_modal-changes_heading = CONFIG.TOML 变更详情
core-about-settings_bundle-import_modal-no_changes = 未检测到 config.toml 配置值差异。
core-about-settings_bundle-import_modal-backup_note = 应用导入前将自动保存当前配置的时间戳备份。
core-about-settings_bundle-import_modal-apply = 确认导入
core-about-settings_bundle-import_modal-file_added = 新增
core-about-settings_bundle-import_modal-file_modified = 修改
core-about-settings_bundle-import_modal-file_unchanged = 无变化
core-about-settings_bundle-import_modal-diff_added = 新增
core-about-settings_bundle-import_modal-diff_changed = 变更
core-about-settings_bundle-import_modal-diff_removed = 移除
core-about-settings_bundle-import_modal-warn_unknown = 将忽略 { $count } 个未知配置项：{ $keys }
core-about-settings_bundle-import_modal-warn_migration = 配置架构将自动从 v{ $from_ver } 升级至 v{ $to_ver }。
core-about-settings_bundle-import_modal-warn_future = 配置包使用更新的架构版本 v{ $file_ver }（当前支持 v{ $supported_ver }），将尽力加载。
core-about-settings_bundle-import_modal-warn_redacted = 配置包包含 { $count } 处导出时自动脱敏的占位符，导入后请按需重新填写凭据。
core-about-settings_bundle-reset_modal-title = 重置所有设置？
core-about-settings_bundle-reset_modal-body = 将 config.toml 恢复为默认配置，重置前会自动创建备份。
core-about-settings_bundle-reset_modal-confirm = 恢复默认设置
