# Fluent translation catalog `A11yKey` (`a11y.*`) — Simplified Chinese (`zh-CN`)

# Role names
a11y-role-window = 窗口
a11y-role-terminal = 终端
a11y-role-document = 文档
a11y-role-dialog = 对话框
a11y-role-navigation = 导航
a11y-role-toolbar = 工具栏
a11y-role-tab_list = 标签栏
a11y-role-tab = 标签页
a11y-role-button = 按钮
a11y-role-text_field = 文本框
a11y-role-checkbox = 复选框
a11y-role-list = 列表
a11y-role-list_item = 列表项
a11y-role-status = 状态栏
a11y-role-alert = 警告
a11y-role-live_region = 实时区域
a11y-role-region = 区域

# Terminal cursor & selection summaries
a11y-terminal-default_label = 终端视口
a11y-terminal-cursor_pos = 第 { $row } 行，第 { $col } 列
a11y-terminal-cursor_char = 字符“{ $ch }”
a11y-terminal-cursor_blank = 空白
a11y-terminal-hyperlink = 链接 { $uri }
a11y-terminal-vi_active = Vi 模式
a11y-terminal-hints_active = 快速提示模式
a11y-terminal-selection_inline = 已选中 { $chars } 个字符：{ $preview }
a11y-terminal-selection_multiline = 已跨 { $lines } 行选中 { $chars } 个字符

# Command completion
a11y-announce-command_ok = 命令执行成功
a11y-announce-command_ok_named = 命令“{ $cmd }”执行成功
a11y-announce-command_exit = 命令已退出，退出码 { $code }
a11y-announce-command_exit_named = 命令“{ $cmd }”已退出，退出码 { $code }

# Terminal notifications (OSC 9 / 99 / 777)
a11y-announce-notification_body = 终端通知：{ $body }
a11y-announce-notification_titled = 终端通知：{ $title } — { $body }

# Mode transitions
a11y-announce-vi_entered = 已进入复制 / Vi 模式
a11y-announce-vi_exited = 已退出复制 / Vi 模式
a11y-announce-hints_entered = 已进入快速选择提示模式（共 { $count } 个提示）
a11y-announce-hints_entered_empty = 已进入快速选择提示模式
a11y-announce-hints_exited = 已退出快速选择提示模式
a11y-announce-alt_screen_entered = 已进入全屏终端应用
a11y-announce-alt_screen_exited = 已返回主终端

# Confirmations
a11y-announce-paste_confirm = 多行粘贴确认：共 { $lines } 行，{ $chars } 个字符
a11y-announce-danger_confirm = 高危操作确认：{ $summary }

# Bounded output deltas
a11y-announce-output_lines = 新增 { $lines } 行输出：{ $preview }

# Focus / dialog announcements
a11y-announce-modal_opened = 已打开对话框：{ $title }
a11y-announce-modal_closed = 已关闭对话框

# Root workbench chrome accessible labels
a11y-chrome-new_tab = 新建本地标签页
a11y-chrome-settings = 偏好设置

# Preferences modal accessible scope labels
a11y-modal-settings-title = 偏好设置
a11y-modal-settings-nav = 设置分类
a11y-modal-settings-content = 设置选项
a11y-modal-settings-close = 关闭

# Plugin Z5 overlay modal accessible scope labels
a11y-modal-overlay-input = 搜索输入
a11y-modal-overlay-list = 结果列表
a11y-modal-overlay-close = 关闭

# Dangerous Command Guard modal accessible scope labels
a11y-modal-guard-input = 确认短语输入
a11y-modal-guard-clear = 清空命令行并取消
a11y-modal-guard-cancel = 取消
a11y-modal-guard-execute = 仍然执行

# Multi-line Paste Confirmation modal accessible scope labels
a11y-modal-paste-title = 确认多行粘贴
a11y-modal-paste-cancel = 取消
a11y-modal-paste-single = 合并单行粘贴
a11y-modal-paste-confirm = 直接粘贴
