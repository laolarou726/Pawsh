# Fluent translation catalog `SshTunnelsKey` (`ssh_tunnels.*`) — Simplified Chinese (`zh-CN`)

# Titles & settings tab
ssh_tunnels-title = SSH 隧道
ssh_tunnels-settings_tab = SSH 隧道

# KPIs
ssh_tunnels-kpi-active = 运行中
ssh_tunnels-kpi-total = 已配置
ssh_tunnels-kpi-upload = 上传
ssh_tunnels-kpi-download = 下载
ssh_tunnels-kpi-connections = 活跃连接
ssh_tunnels-kpi-conflicts = { $count } 个端口冲突

# Filters
ssh_tunnels-filter-all = 全部
ssh_tunnels-filter-local = 本地 -L
ssh_tunnels-filter-remote = 远程 -R
ssh_tunnels-filter-dynamic = 动态 -D
ssh_tunnels-filter-active = 运行中

# Toolbar & card actions
ssh_tunnels-action-new = 新建隧道
ssh_tunnels-action-import = 导入 ~/.ssh/config
ssh_tunnels-action-stop_all = 全部停止
ssh_tunnels-action-reprobe = 检测端口
ssh_tunnels-action-enable = 启用
ssh_tunnels-action-disable = 停用
ssh_tunnels-action-edit = 编辑
ssh_tunnels-action-delete = 删除
ssh_tunnels-action-save = 保存隧道
ssh_tunnels-action-cancel = 取消
ssh_tunnels-action-switch_port = 切换至 :{ $port }
ssh_tunnels-action-open_page = 打开 SSH 隧道页面

# Statuses
ssh_tunnels-status-stopped = 已停止
ssh_tunnels-status-starting = 启动中…
ssh_tunnels-status-active = 运行中
ssh_tunnels-status-active_port = 运行中 :{ $port }
ssh_tunnels-status-reconnecting = 重连中…
ssh_tunnels-status-error = 异常

# Badges & metadata
ssh_tunnels-badge-live_session = 活动会话
ssh_tunnels-badge-standalone = 独立连接
ssh_tunnels-badge-auto_start = 自动启动
ssh_tunnels-badge-unassigned_host = 未绑定主机
ssh_tunnels-stats-tx = 发送
ssh_tunnels-stats-rx = 接收
ssh_tunnels-stats-conns = 连接数
ssh_tunnels-stats-failed = 失败
ssh_tunnels-conflict-title = 本地端口冲突

# Form fields
ssh_tunnels-form-title_new = 新建 SSH 隧道
ssh_tunnels-form-title_edit = 编辑 SSH 隧道
ssh_tunnels-form-mode = 转发模式
ssh_tunnels-form-name = 隧道名称
ssh_tunnels-form-name_placeholder = 例如：生产环境 PostgreSQL
ssh_tunnels-form-host_profile = SSH 主机配置
ssh_tunnels-form-no_hosts = 未找到 SSH 主机，请在 SSH 侧边栏中添加。
ssh_tunnels-form-bind_host = 本地绑定地址
ssh_tunnels-form-local_port = 本地端口
ssh_tunnels-form-remote_bind_host = 远程绑定地址
ssh_tunnels-form-remote_port = 远程端口 (0 = 自动分配)
ssh_tunnels-form-target_host = 目标主机
ssh_tunnels-form-target_port = 目标端口
ssh_tunnels-form-local_target_host = 本地目标主机
ssh_tunnels-form-local_target_port = 本地目标端口
ssh_tunnels-form-notes = 备注
ssh_tunnels-form-auto_start = SSH 会话连接时自动启动

# Validation & notices
ssh_tunnels-err-name_required = 隧道名称不能为空。
ssh_tunnels-err-host_required = 请选择 SSH 主机。
ssh_tunnels-err-invalid_local_port = 本地端口必须在 0 到 65535 之间。
ssh_tunnels-err-invalid_target_host = 目标主机不能为空。
ssh_tunnels-err-invalid_target_port = 目标端口必须在 1 到 65535 之间。
ssh_tunnels-err-profile_missing = 未找到匹配的 SSH 主机配置。
ssh_tunnels-notice-imported = 已导入 { $count } 条隧道。
ssh_tunnels-notice-import_none = 未发现新的端口转发规则。
ssh_tunnels-notice-port_switched = 已将隧道端口切换至 :{ $port }。
ssh_tunnels-notice-stopped_all = 已停止全部隧道。

# Empty states
ssh_tunnels-empty-title = 暂无 SSH 隧道
ssh_tunnels-empty-filtered = 无匹配的隧道

# Status bar & settings
ssh_tunnels-status_bar-active = 隧道: { $count }
ssh_tunnels-status_bar-idle = 隧道
ssh_tunnels-settings-section_behavior = 隧道行为
ssh_tunnels-settings-auto_start_title = 连接时自动启动隧道
ssh_tunnels-settings-conflict_title = 端口冲突检测
ssh_tunnels-settings-conflict_desc = 为 -L 与 -D 隧道建议空闲端口
ssh_tunnels-settings-status_bar_title = 显示状态栏隧道指示器
ssh_tunnels-settings-refresh_title = 统计刷新间隔
ssh_tunnels-tooltip-close = 关闭

# Quick DB / Generic Port Forward Templates via SSH Host
ssh_tunnels-quick-section_title = 通过 SSH 主机快速转发端口
ssh_tunnels-quick-section_subtitle = 本地 127.0.0.1 端口转发
ssh_tunnels-quick-via_ssh_host = 通过 SSH 主机
ssh_tunnels-quick-via_host = 经 { $host }
ssh_tunnels-quick-ssh_disabled = SSH 插件未启用 — 请在设置 → 插件中启用 SSH 以使用快速转发。
ssh_tunnels-quick-no_hosts = 未找到已保存的 SSH 主机 — 请先在 SSH 侧边栏中添加。
ssh_tunnels-quick-template-postgres = PostgreSQL
ssh_tunnels-quick-template-mysql = MySQL
ssh_tunnels-quick-template-redis = Redis
ssh_tunnels-quick-template-mongodb = MongoDB
ssh_tunnels-quick-template-custom = 自定义端口
ssh_tunnels-quick-customize_target = 自定义目标
ssh_tunnels-quick-remote_host = 远程主机
ssh_tunnels-quick-remote_port = 远程端口
ssh_tunnels-quick-launch_custom = 启动转发
ssh_tunnels-quick-copy_endpoint = 复制地址
ssh_tunnels-quick-stop = 停止
ssh_tunnels-quick-active_heading = 运行中的快速转发
ssh_tunnels-quick-toast-ready_title = { $template } 隧道已就绪
ssh_tunnels-quick-toast-ready_body = 已复制 { $endpoint } 到剪贴板（经 { $host }）
ssh_tunnels-quick-toast-copied_title = 已复制连接地址
ssh_tunnels-quick-toast-copied_body = 已将 { $endpoint } 复制到剪贴板。
ssh_tunnels-quick-toast-error_title = 快速转发失败
ssh_tunnels-quick-err-ssh_disabled = SSH 插件未启用，请启用 SSH 插件后再启动快速端口转发。
ssh_tunnels-quick-err-no_host = 请先选择一个 SSH 主机。
ssh_tunnels-quick-err-invalid_target = 请输入有效的远程主机和端口（1–65535）。
ssh_tunnels-quick-err-host_not_found = 未找到 SSH 主机“{ $host }”。
ssh_tunnels-quick-err-invalid_target_detail = 隧道目标无效：{ $detail }
ssh_tunnels-quick-err-timed_out = 建立 SSH 隧道超时（{ $secs } 秒）。
ssh_tunnels-quick-err-cancelled = 已取消建立 SSH 隧道。
ssh_tunnels-quick-err-connection_failed = SSH 隧道连接失败：{ $detail }
