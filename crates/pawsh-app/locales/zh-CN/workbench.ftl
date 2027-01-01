# Fluent translation catalog `WorkbenchKey` (`core.*`) — Simplified Chinese (`zh-CN`)

# Terminal right-click context menu
core-context_menu-copy = 复制
core-context_menu-paste = 粘贴
core-context_menu-select_all = 全选
core-context_menu-find = 查找…
core-context_menu-clear_scrollback = 清空滚动历史

# Window close confirmation modal
core-close_confirm-title_window = 关闭窗口？
core-close_confirm-title_quit = 退出 Pawsh？
core-close_confirm-subtitle_one = 当前有 1 个活动终端会话正在运行
core-close_confirm-subtitle_many = 当前有 { $count } 个活动终端会话正在运行
core-close_confirm-subtitle = { $count } 个会话正在运行
core-close_confirm-badge_ssh = SSH
core-close_confirm-more_sessions = 另有 { $count } 个活动会话
core-close_confirm-dont_ask_again = 不再询问
core-close_confirm-cancel = 取消
core-close_confirm-confirm_window = 关闭窗口
core-close_confirm-confirm_quit = 立即退出

# Workbench chrome & titlebar icon tooltips
core-tooltip-new_local_tab = 新建本地终端标签页
core-tooltip-terminal_profiles = 终端配置文件
core-tooltip-preferences = 偏好设置
core-tooltip-close_tab = 关闭标签页
core-tooltip-dismiss = 忽略
core-tooltip-minimize = 最小化
core-tooltip-maximize = 最大化 / 还原
core-tooltip-close_window = 关闭窗口
core-tooltip-refresh_profiles = 刷新本地终端配置
core-tooltip-open_in_split = 在分屏中打开
core-tooltip-always_on_top = 窗口置顶
core-tooltip-unpin_always_on_top = 取消置顶
core-tooltip-exit_quake_mode = 退出 Quake 下拉模式
core-tooltip-quake_keep_open_pin = 保持下拉窗显示（暂停失焦隐藏）
core-tooltip-quake_keep_open_unpin = 恢复失焦自动隐藏
core-tooltip-new_window = 新建窗口
core-profiles-new_window = 新建窗口
core-workspace_folders-title = 工作区文件夹
core-workspace_folders-empty = 暂无最近打开的文件夹
core-workspace_folders-open_picker = 打开文件夹…
core-workspace_folders-pin = 固定文件夹
core-workspace_folders-unpin = 取消固定文件夹
core-workspace_folders-missing = 找不到文件夹：{ $path }
core-working_folder-label = 工作目录
core-working_folder-default = 默认
core-working_folder-current = 当前目录
core-working_folder-browse = 浏览…
core-working_folder-clear = 恢复默认目录
core-working_folder-current_tooltip = 使用当前标签页目录：{ $path }
core-working_folder-current_unavailable = 当前标签页没有本地工作目录
core-working_folder-choose_for_profile = 选择工作目录并打开…
core-working_folder-picker_for_profile = 选择工作目录 — { $profile }
core-working_folder-open_split_picker = 在分屏中打开文件夹…
core-working_folder-use_for_profiles = 设为目标工作目录
core-working_folder-custom_missing = 未找到配置的默认工作目录（{ $path }），已使用默认目录打开
core-drag-badge_new_window = ↗ 新窗口
core-drag-badge_move_to_window = ↘ 移至此窗口
core-drop_overlay-move_tab = 松开以将 “{ $title }” 移至此窗口
core-drop_overlay-move_group = 松开以将分组 “{ $name }”（{ $count }）移至此窗口
core-split_drop-left = 向左分屏
core-split_drop-right = 向右分屏
core-split_drop-top = 向上分屏
core-split_drop-bottom = 向下分屏

# Plugin tabs & standalone windows
core-plugin_view-unavailable = 该插件视图已停用或不可用。
core-notice-dismiss = 关闭

# Production dangerous command guard modal (P0.5)
core-cmd_guard-title = 确认执行高危命令
core-cmd_guard-title_blocked = 命令已被安全策略拦截
core-cmd_guard-subtitle = 当前会话属于受保护的环境
core-cmd_guard-subtitle_blocked = 当前活动的安全规则禁止执行此命令
core-cmd_guard-command_label = 命令
core-cmd_guard-severity-critical = 严重
core-cmd_guard-severity-high = 高危
core-cmd_guard-severity-warning = 警告
core-cmd_guard-type_to_confirm = 输入 "{ $phrase }" 以继续：
core-cmd_guard-clear_and_cancel = 清空命令行并取消
core-cmd_guard-cancel = 取消
core-cmd_guard-execute = 仍然执行

# External configuration hot-reload toasts (P0.7) & read-only recovery banner (P1.2)
core-config_reload-reloaded = 已热重载外部配置文件变更
core-config_reload-failed = 配置重新加载失败（{ $file }）：{ $error }
core-config_recovery-title = 配置文件错误 — 只读恢复模式
core-config_recovery-location = 第 { $line } 行，第 { $col } 列
core-config_recovery-detail_with_backup = { $error } · 备份已保存至 { $backup }
core-config_recovery-detail_no_backup = { $error } · 在修复或重置前已暂停自动保存
core-config_recovery-open_file = 打开文件
core-config_recovery-reload = 重新加载
core-config_recovery-reset = 恢复默认
core-config_recovery-reload_success = 配置文件已成功重新加载
core-config_recovery-reload_failed = 配置文件仍有错误：{ $error }
core-config_recovery-reload_failed_loc = 第 { $line } 行第 { $col } 列配置错误：{ $error }
core-config_recovery-reset_success = 已恢复默认配置
core-config_recovery-reset_success_with_backup = 已恢复默认配置 · 备份文件保留为 { $backup }
core-config_recovery-reset_failed = 恢复默认配置失败：{ $error }
core-config_recovery-open_failed = 无法打开配置文件：{ $error }
core-config_recovery-banner_a11y = 配置恢复警告：{ $detail }

# Session recorder export feedback
core-recorder-export-saved = 已将终端会话（{ $format }）导出至 { $path }
core-recorder-export-no_session = 当前没有可导出的活动终端会话
core-recorder-export-failed = 终端会话导出失败：{ $error }

# OSC 133 prompt navigation & command action feedback (P2.1)
core-prompt_nav-no_marks = 未找到命令提示符标记（请启用 Shell 集成）
core-prompt_nav-at_first = 已在最早的命令提示符
core-prompt_nav-at_last = 已在最新的命令提示符
core-prompt_nav-no_completed_output = 未找到已完成的命令输出
core-prompt_nav-empty_output = 上一条命令没有输出
core-prompt_nav-selected_output = 已选中上一条命令的输出
core-prompt_nav-copied_output = 已复制上一条命令的输出
core-prompt_nav-no_last_command = 未找到上一条命令
core-prompt_nav-copied_command = 已复制上一条命令
core-prompt_nav-rerun_alt_screen = 全屏终端应用中无法重新执行命令

# Terminal pane hyperlinks (absorbed from terminal_pane/hyperlinks.rs & mod.rs)
core-pane-link-hint_click_open = 点击打开链接
core-pane-link-hint_mod_click_open =
    { PLATFORM() ->
        [macos] 按住 ⌘ 点击打开
       *[other] 按住 Ctrl 点击打开
    }
core-pane-link-open = 打开链接
core-pane-link-copy = 复制链接地址
core-pane-link-open_failed = 无法打开链接：{ $error }

# Terminal pane Vi / Copy Mode & Quick Select Hints (absorbed from terminal_pane/modes.rs & mod.rs)
core-pane-vi-help = hjkl/gg/G 移动 · v/V/Ctrl+v 选择 · /? 搜索 · y 复制 · Esc/q 退出
core-pane-vi-menu_label = Vi / 复制模式
core-pane-vi-yanked_banner = 已复制选区
core-pane-vi-search_matches = /{ $query } ({ $count } 项匹配)
core-pane-vi-search_position = { $prefix }{ $query } ({ $index }/{ $total })
core-pane-vi-search_not_found = /{ $query } (未找到)
core-pane-vi-search_not_found_dir = { $prefix }{ $query } (未找到)
core-pane-hints-badge = 快速选择
core-pane-hints-help = 输入标签复制 · Shift+标签打开链接 · Esc 退出
core-pane-hints-menu_label = 快速选择提示
core-pane-hints-none_in_viewport = 当前视口无可选目标
core-pane-hints-opened = 已打开：{ $target }
core-pane-hints-copied = 已复制：{ $target }

# Terminal pane OSC 52 clipboard-read prompt (absorbed from terminal_pane/modes.rs)
core-pane-osc52-title = 终端应用请求读取剪贴板
core-pane-osc52-subtitle = 当前终端中的程序通过 OSC 52 请求读取您的系统剪贴板内容。
core-pane-osc52-allow_once = 允许一次
core-pane-osc52-deny = 拒绝

# Terminal pane multi-line paste safety modal (absorbed from terminal_pane/paste_guard.rs)
core-pane-paste_guard-title = 确认多行粘贴
core-pane-paste_guard-subtitle_normal = 多行内容可能立即执行。
core-pane-paste_guard-subtitle_protected = 粘贴前请仔细核对。
core-pane-paste_guard-protected_badge = 受保护环境
core-pane-paste_guard-edit_off = 编辑内容
core-pane-paste_guard-edit_on = 完成编辑
core-pane-paste_guard-single_line_label = 单行预览：
core-pane-paste_guard-cancel = 取消
core-pane-paste_guard-paste_single = 合并单行粘贴
core-pane-paste_guard-paste = 直接粘贴
core-pane-paste_guard-line_count = { $count } 行

# Ctrl+R Pawsh Command History fuzzy search overlay (P2.4)
core-history-overlay-title = 命令历史搜索
core-history-overlay-placeholder = 模糊搜索历史命令…
core-history-overlay-match_count = { $count } 条匹配
core-history-filter-this_dir = 当前目录
core-history-filter-this_host = 当前主机
core-history-filter-failed_only = 仅失败命令
core-history-filter-date-all = 全部时间
core-history-filter-date-today = 今天
core-history-filter-date-7d = 最近 7 天
core-history-filter-date-30d = 最近 30 天
core-history-empty-title = 没有匹配的命令记录
core-history-detail-command = 完整命令
core-history-detail-exit_ok = 退出码 0
core-history-detail-exit_code = 退出码 { $code }
core-history-detail-exit_unknown = 退出码 —
core-history-action-insert = 插入 (Enter)
core-history-action-run = 立即执行 (Alt+Enter)
core-history-action-delete = 删除此条
core-history-action-close = 关闭
core-history-clear_modal-title = 确认清空命令历史？
core-history-clear_modal-body = 此操作将永久删除 Pawsh 本地历史数据库中的所有已记录命令，不会修改系统 Shell 原有的历史文件。
core-history-clear_modal-cancel = 取消
core-history-clear_modal-confirm = 确认清空
core-history-cleared-toast = 已清空命令历史
core-history-delete-failed_toast = 删除历史记录失败：{ $error }
core-history-clear-failed_toast = 清空命令历史失败：{ $error }
core-history-ctrl_r_mode-intercept_toast = Ctrl+R 已切换为打开 Pawsh 命令历史
core-history-ctrl_r_mode-off_toast = Ctrl+R 已切换为透传给 Shell

# External Pawsh MCP Server approval modal (P3.4)
core-mcp-approval-title = 外部 MCP 工具调用请求
core-mcp-approval-subtitle = 外部 MCP 客户端请求访问终端，超时未处理将自动拒绝。
core-mcp-approval-target_session = 目标会话
core-mcp-approval-params = 参数与完整内容预览
core-mcp-approval-send_enter_warn = 警告：此请求包含回车（Enter），批准后将直接向终端提交执行。
core-mcp-approval-confirm_checkbox = 我已核对上方目标会话及完整文本内容
core-mcp-approval-countdown = { $secs } 秒后自动拒绝
core-mcp-approval-hazard-low = 低风险 · 元数据
core-mcp-approval-hazard-moderate = 中风险 · 脱敏读取
core-mcp-approval-hazard-high = 高风险 · 终端写入
core-mcp-approval-hazard-critical = 极高风险 · 敏感环境 / 执行
core-mcp-approval-deny = 拒绝
core-mcp-approval-approve = 批准
core-mcp-approval-preview_list_sessions = 读取已打开标签页的会话元数据（ID、标题、工作目录、环境标签）。
core-mcp-approval-preview_read_scrollback = 读取最近最多 { $lines } 行回滚内容（已启用敏感信息脱敏）。
core-mcp-approval-preview_send_enter = [+ 将发送 Enter / 回车]
core-mcp-approval-preview_send_embedded_newline = [包含换行符 / 回车 — 将直接提交命令]
core-mcp-approval-preview_send_text_only = [不附加 Enter — 仅发送文本]

# In-band terminal file transfer progress modal (P4.1: ZMODEM & trzsz)
core-transfer-title_upload = 正在上传文件
core-transfer-title_download = 正在下载文件
core-transfer-subtitle_upload = 文件上传期间终端输出流已暂停
core-transfer-subtitle_download = 文件下载期间终端输出流已暂停
core-transfer-badge_resumed = 断点续传
core-transfer-stage_selecting = 正在等待选择文件…
core-transfer-stage_negotiating = 正在协商传输协议…
core-transfer-stage_transferring = 正在传输…
core-transfer-drop_hint = 将文件或文件夹拖放到此处上传，或点击下方按钮选择
core-transfer-choose_files = 选择文件…
core-transfer-picker_upload_prompt = 选择要上传的文件
core-transfer-picker_upload_dir_prompt = 选择要上传的文件或文件夹（trzsz）
core-transfer-picker_download_dir_prompt = 选择下载文件的保存目录
core-transfer-metric_transferred = 已传输
core-transfer-metric_speed = 速度
core-transfer-metric_eta = 预计剩余
core-transfer-eta_unknown = 计算中…
core-transfer-file_count = 第 { $current } / { $total } 个文件
core-transfer-cancel = 取消传输
core-transfer-toast_completed = { $proto } 传输完成：共 { $files } 个文件（{ $size }）
core-transfer-toast_cancelled = 已取消 { $proto } 传输
core-transfer-toast_failed = { $proto } 传输失败：{ $error }

# Launch Configs & Project Workspaces (P5.1)
core-launch-section-header = 启动配置
core-launch-save_current_btn = 保存布局…
core-launch-manage_btn = 管理…
core-launch-source-user = 已保存
core-launch-source-repo = 项目
core-launch-badge-trusted = 已信任
core-launch-badge-untrusted = 未信任
core-launch-badge-digest_changed = 已变更
core-launch-tabs_panes_summary = { $tabs } 个标签 · { $panes } 个窗格
core-launch-save-title = 将当前布局保存为启动配置
core-launch-save-subtitle = 保存当前标签页、分屏布局、工作目录与 SSH 目标。
core-launch-save-name_label = 配置名称
core-launch-save-name_placeholder = 例如 dev、ops-cluster、backend
core-launch-save-desc_label = 描述（可选）
core-launch-save-desc_placeholder = 简要说明此工作区布局的用途…
core-launch-save-preview_label = 当前捕获的布局快照
core-launch-save-overwrite_warn = 已存在名为“{ $name }”的启动配置，保存后将覆盖更新。
core-launch-save-empty_error = 请输入非空的启动配置名称。
core-launch-save-cancel = 取消
core-launch-save-submit = 保存启动配置
core-launch-save-success_toast = 已保存启动配置“{ $name }”
core-launch-manage-title = 启动配置与项目工作区
core-launch-manage-subtitle = 打开已保存布局或管理受信任的项目工作区。
core-launch-manage-empty = 暂无已保存的启动配置。
core-launch-manage-trusted_title = 已信任的项目工作区
core-launch-manage-no_trusted = 暂未信任任何项目仓库。
core-launch-manage-open_btn = 启动
core-launch-manage-delete_btn = 删除
core-launch-manage-revoke_btn = 撤销信任
core-launch-manage-close_btn = 关闭
core-workspace_trust-title = 是否信任此项目工作区？
core-workspace_trust-subtitle = 该目录包含 `.pawsh/workspace.toml`。在授予信任前，请仔细核对其布局、环境变量覆盖和启动命令。
core-workspace_trust-digest_changed = 安全警示：`.pawsh/workspace.toml` 自上次信任以来已发生变更。执行启动命令或应用环境变量前必须重新确认信任。
core-workspace_trust-repo_label = 项目仓库路径
core-workspace_trust-sha_label = SHA-256 摘要：{ $sha }
core-workspace_trust-tabs_section = 标签页与目标
core-workspace_trust-ssh_targets = SSH 目标：{ $targets }
core-workspace_trust-env_section = 环境变量覆盖
core-workspace_trust-env_redacted = 敏感值已脱敏隐藏
core-workspace_trust-commands_section = 将要执行的启动命令
core-workspace_trust-no_commands = 未声明任何启动命令或环境变量覆盖。
core-workspace_trust-cancel_btn = 取消
core-workspace_trust-restricted_btn = 受限打开（跳过命令与环境变量）
core-workspace_trust-approve_btn = 信任并打开
core-launch-opened_toast = 已打开启动配置“{ $name }”（{ $tabs } 个标签，{ $panes } 个窗格）
core-launch-restricted_toast = 已以受限模式打开“{ $name }”（已跳过启动命令和环境变量覆盖）
core-launch-not_found_toast = 未找到启动配置“{ $name }”
core-launch-deleted_toast = 已删除启动配置“{ $name }”
core-launch-ssh_disabled_toast = 已跳过 SSH 窗格“{ $target }”：SSH 插件未启用
core-launch-ssh_not_found_toast = 无法解析 SSH 目标“{ $target }”
core-launch-trust_revoked_toast = 已撤销工作区信任：{ $repo }
core-launch-workspace_error_toast = 已跳过 `.pawsh/workspace.toml`：{ $err }
core-launch-persist_error_toast = 保存启动配置失败：{ $err }
core-launch-trust_persist_error_toast = 保存项目工作区信任记录失败：{ $err }
core-launch-startup_guard_busy_toast = 已有危险命令确认弹窗打开，已暂停执行启动命令：{ $cmd }
core-launch-palette-title = 启动配置：{ $name }
core-launch-palette-repo_title = 启动配置：{ $name }（{ $folder }）
core-launch-palette-desc_with_summary = { $desc }（{ $summary }）
core-launch-save-tab_fallback = 标签页 { $index }
core-launch-save-panes_short = { $panes } 窗格

# Configurable Left / Right side-panel docking chrome & Command Palette labels (P5.7)
core-panel_dock-move_left = 移至左侧边栏
core-panel_dock-move_right = 移至右侧边栏
core-panel_dock-move_named_left = 将“{ $panel }”移至左侧边栏
core-panel_dock-move_named_right = 将“{ $panel }”移至右侧边栏
core-panel_dock-toggle_named = 切换“{ $panel }”左右侧边栏位置
core-panel_dock-move_left_desc = 将该插件面板停靠在工作区左侧
core-panel_dock-move_right_desc = 将该插件面板停靠在工作区右侧
core-panel_dock-toggle_desc = 在工作区左侧与右侧之间切换该插件面板的停靠位置

# Post-update automatic rollback notice banner (P6.2)
core-update_rollback-title = 更新已自动回滚
core-update_rollback-body = 更新至 v{ $failed } 后未能正常启动，Pawsh 已自动恢复至 v{ $restored }。
core-update_rollback-banner_a11y = 自动更新回滚通知：{ $detail }
core-update_rollback-view_releases = 查看发布页
core-update_rollback-dismiss = 知道了

# Unknown-keys & future-config-version non-fatal warning banner (P6.4)
core-config_unknown_keys-title = config.toml 包含未知配置项
core-config_unknown_keys-future_title = config.toml 由更新版本的 Pawsh 保存
core-config_unknown_keys-count_badge = { $count } 个未知配置项
core-config_unknown_keys-future_badge = v{ $file_ver } > v{ $supported_ver }
core-config_unknown_keys-detail = 已为兼容性忽略：{ $keys }
core-config_unknown_keys-detail_more = 已为兼容性忽略：{ $keys }（另有 { $remaining } 项）
core-config_unknown_keys-future_detail = 配置格式 v{ $file_ver } 高于当前支持的 v{ $supported_ver }，已在不降级覆盖的情况下加载。
core-config_unknown_keys-open_config = 打开 config.toml
core-config_unknown_keys-dismiss = 忽略
core-config_unknown_keys-banner_a11y = 配置警告：{ $detail }

# Settings bundle Export / Import / Reset feedback & file picker prompts (P6.4)
core-settings_bundle-export-success = 配置已导出至 { $path }（已排除敏感凭据）
core-settings_bundle-export-success_redacted = 配置已导出至 { $path }（已脱敏 { $count } 处敏感信息）
core-settings_bundle-export-failed = 导出配置失败：{ $error }
core-settings_bundle-import-picker_prompt = 选择要导入的 Pawsh 配置包（.zip）
core-settings_bundle-import-inspect_failed = 无效的配置包：{ $error }
core-settings_bundle-import-success = 已导入 { $count } 个配置文件 · 备份已保存至 { $backup }
core-settings_bundle-import-failed = 导入配置失败：{ $error }
core-settings_bundle-reset-success_with_backup = 所有设置已重置为默认值 · 备份已保存至 { $backup }
core-settings_bundle-reset-success = 所有设置已重置为默认值
core-settings_bundle-reset-failed = 重置设置失败：{ $error }

# Terminal pane connection & auto-reconnect status overlay
core-pane-conn-connecting = 正在连接…
core-pane-conn-authenticating = 正在认证…
core-pane-conn-reconnecting = 正在重新连接…
core-pane-conn-reconnecting_attempt = 连接已断开 — 正在重连（第 { $attempt } 次）…
core-pane-conn-reconnecting_attempt_max = 连接已断开 — 正在重连（第 { $attempt }/{ $max } 次）…
core-pane-conn-reconnecting_attempt_in = 连接已断开 — 正在重连（第 { $attempt } 次，{ $secs } 秒后重试）…
core-pane-conn-reconnecting_attempt_max_in = 连接已断开 — 正在重连（第 { $attempt }/{ $max } 次，{ $secs } 秒后重试）…
core-pane-conn-disconnected = 会话已断开连接
core-pane-conn-exited = 会话已退出
core-pane-conn-cancelled = 已取消自动重连
core-pane-conn-failed = 连接失败
core-pane-conn-reconnect_failed_attempts = 重连失败（已尝试 { $attempts } 次）
core-pane-conn-reconnect_failed_attempts_max = 重连失败（已尝试 { $attempts }/{ $max } 次）
core-pane-conn-reconnected = 已重新连接
core-pane-conn-reconnected_after = 已重新连接（耗时 { $secs } 秒）
core-pane-conn-reconnect_now = 立即重连
core-pane-conn-reconnect = 重新连接
core-pane-conn-restart = 重新启动
core-pane-conn-cancel = 取消
core-pane-conn-dismiss = 关闭提示
