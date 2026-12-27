# Fluent translation catalog `ContainersKey` (`containers.*`) — Simplified Chinese (`zh-CN`)

# Sidebar header & filters
containers-sidebar-title = 容器
containers-sidebar-search_placeholder = 筛选容器与 Pod…
containers-sidebar-filter_all = 全部
containers-sidebar-filter_docker = Docker
containers-sidebar-filter_podman = Podman
containers-sidebar-filter_nerdctl = nerdctl
containers-sidebar-filter_k8s = Kubernetes
containers-sidebar-refreshing = 正在刷新…
containers-sidebar-section_docker = Docker
containers-sidebar-section_podman = Podman
containers-sidebar-section_nerdctl = nerdctl
containers-sidebar-section_k8s = Kubernetes
containers-sidebar-compose_group = Compose：{ $project }
containers-sidebar-ungrouped = 独立容器
containers-sidebar-kube_context = 集群上下文
containers-sidebar-kube_namespace = 命名空间
containers-sidebar-all_namespaces = 全部命名空间
containers-sidebar-default_namespace = 默认
containers-sidebar-action_exec = 终端
containers-sidebar-action_logs = 日志
containers-sidebar-containers_count = { $count } 个容器
containers-sidebar-not_installed = 未检测到 { $cli }
containers-sidebar-daemon_offline = { $cli }：{ $error }
containers-sidebar-no_containers = 未发现容器
containers-sidebar-no_contexts = 未发现 kubeconfig 上下文
containers-sidebar-no_pods = 当前命名空间下暂无 Pod
containers-sidebar-no_matches = 未找到与 "{ $query }" 匹配的容器或 Pod
containers-sidebar-empty_title = 未检测到容器运行时
containers-sidebar-empty_desc = 请先安装 Docker、Podman 或 kubectl。
containers-sidebar-source_local = 本地
containers-sidebar-source_auto = 自动
containers-sidebar-remote_banner = 远程：{ $host }
containers-sidebar-remote_not_installed = 远程主机未检测到 { $cli }
containers-sidebar-remote_empty_title = 远程主机上未检测到容器运行时
containers-sidebar-remote_empty_desc = { $host } 未检测到 Docker、Podman 或 kubectl。

# States
containers-state-running = 运行中
containers-state-paused = 已暂停
containers-state-restarting = 重启中
containers-state-created = 已创建
containers-state-exited = 已停止
containers-state-dead = 已失效
containers-state-pending = 等待中
containers-state-succeeded = 已完成
containers-state-failed = 失败
containers-state-unknown = 未知

# Tooltips
containers-tooltip-toggle_sidebar = 切换容器侧边栏
containers-tooltip-refresh = 刷新容器与 Pod 列表
containers-tooltip-close = 关闭
containers-tooltip-clear = 清除
containers-tooltip-exec_shell = 打开容器终端
containers-tooltip-switch_exec_shell = 切换到已打开的容器终端
containers-tooltip-stream_logs = 查看容器日志
containers-tooltip-switch_logs = 切换到已打开的容器日志
containers-tooltip-exec_split = 在分屏中打开容器终端

# Settings tab
containers-settings-tab_label = 容器
containers-settings-sec_runtimes = 已检测运行时
containers-settings-sec_exec = 交互式终端与日志
containers-settings-sec_discovery = 自动发现与筛选
containers-settings-badge_available = 已检测
containers-settings-badge_missing = 未安装
containers-settings-badge_error = 未连接
containers-settings-refresh_now = 立即刷新
containers-settings-default_shell_title = 默认 Shell
containers-settings-log_tail_title = 初始日志行数
containers-settings-log_timestamps_title = 显示日志时间戳
containers-settings-auto_refresh_title = 自动刷新间隔
containers-settings-auto_refresh_off = 仅手动
containers-settings-show_stopped_title = 显示已停止容器
containers-settings-all_namespaces_title = 显示所有 Kubernetes 命名空间
containers-settings-remote_discovery_title = 远程 SSH 会话容器发现
containers-settings-follow_remote_title = 跟随当前活动远程会话
containers-menu-open_containers = 容器 / Kubernetes
containers-menu-open_containers_desc = 打开 Docker、Podman 与 K8s 容器终端或日志

# Lifecycle, inspect, stats & port-forward actions
containers-action-start = 启动
containers-action-stop = 停止
containers-action-restart = 重启
containers-action-remove = 移除
containers-action-delete_pod = 删除 Pod
containers-action-inspect = 详情
containers-action-stats = 监控
containers-action-ports = 端口
containers-action-port_forward = 端口转发
containers-action-open_browser = 在浏览器中打开
containers-action-copy_url = 复制链接
containers-action-copy_address = 复制地址
containers-action-copy_json = 复制 JSON
containers-action-start_forward = 开始转发
containers-action-stop_forward = 停止转发
containers-action-working = 处理中…

# Action & operation feedback banners
containers-feedback-started = 已启动 { $name }
containers-feedback-stopped = 已停止 { $name }
containers-feedback-restarted = 已重启 { $name }
containers-feedback-removed = 已移除 { $name }
containers-feedback-deleted_pod = 已删除 Pod { $name }
containers-feedback-action_failed = { $action } { $name } 失败：{ $error }
containers-feedback-copied = 已复制 { $value }
containers-feedback-copied_inspect_json = 已复制详情 JSON
containers-feedback-browser_failed = 打开浏览器失败：{ $error }
containers-feedback-forward_started = 正在转发 127.0.0.1:{ $local } -> { $remote }
containers-feedback-forward_stopped = 已停止 { $pod } 的端口转发
containers-feedback-forward_stopped_all = 已停止 { $count } 个端口转发
containers-feedback-forward_failed = 端口转发失败：{ $error }

# Remove confirmation modal
containers-remove_modal-title_container = 移除容器
containers-remove_modal-title_pod = 删除 Kubernetes Pod
containers-remove_modal-warn_container = 确定要移除容器 "{ $name }" 吗？此操作无法撤销。
containers-remove_modal-warn_pod = 确定要删除命名空间 "{ $namespace }" 中的 Pod "{ $name }" 吗？控制器可能会重新创建它。
containers-remove_modal-force_label = 强制移除（若正在运行则立即终止）
containers-remove_modal-force_pod_label = 立即强制删除（grace-period=0）
containers-remove_modal-target_label = 目标
containers-remove_modal-runtime_label = 运行时
containers-remove_modal-scope_label = 主机
containers-remove_modal-state_label = 状态

# Inspect modal
containers-inspect_modal-title = 详情 · { $name }
containers-inspect_modal-search_placeholder = 筛选 JSON 键或值…
containers-inspect_modal-loading = 正在加载详情元数据…
containers-inspect_modal-truncated_banner = 输出超过了 { $mb } MiB 安全上限，已自动截断。
containers-inspect_modal-lines_count = { $matched } / { $total } 行
containers-inspect_modal-render_capped = 仅显示前 { $shown } / { $total } 条匹配行，请缩小搜索范围或复制完整 JSON。
containers-inspect_modal-no_matches = 没有匹配当前筛选条件的行
containers-inspect_modal-meta_image = 镜像
containers-inspect_modal-meta_status = 状态
containers-inspect_modal-meta_ip = IP 地址
containers-inspect_modal-meta_created = 创建时间
containers-inspect_modal-meta_restarts = 重启次数
containers-inspect_modal-meta_env_mounts = { $env } 环境变量 · { $mounts } 挂载

# Live stats modal
containers-stats_modal-title = 实时监控 · { $name }
containers-stats_modal-live_badge = 实时 · 2秒
containers-stats_modal-loading = 正在采集资源指标…
containers-stats_modal-cpu_label = CPU
containers-stats_modal-memory_label = 内存
containers-stats_modal-net_io_label = 网络 I/O
containers-stats_modal-block_io_label = 磁盘 I/O
containers-stats_modal-pids_label = 进程数
containers-stats_modal-kube_hint = 指标来自 kubectl top pod（需集群安装 metrics-server）。
containers-stats_modal-polling_stopped_hint = 关闭此窗口后将自动停止轮询。

# Published ports & kubectl port-forward modal
containers-ports_modal-title = 端口 · { $name }
containers-port_forward-title = 端口转发 · { $name }
containers-ports_modal-empty = 此容器没有发布到主机的端口。
containers-ports_modal-published_header = 已发布端口
containers-port_forward-active_header = 活动端口转发
containers-port_forward-new_header = 新建 kubectl 端口转发
containers-port_forward-local_port = 本地端口
containers-port_forward-remote_port = Pod 端口
containers-port_forward-local_placeholder = 8080（0 为自动）
containers-port_forward-remote_placeholder = 80
containers-port_forward-state_starting = 启动中…
containers-port_forward-state_active = 转发中
containers-port_forward-state_failed = 失败
containers-port_forward-state_stopped = 已停止
containers-port_forward-no_active = 此 Pod 当前没有活动的端口转发隧道。
containers-port_forward-remote_unsupported = 托管 kubectl 端口转发绑定本地回环端口，仅适用于本地 kubeconfig 会话。
containers-port_forward-invalid_remote_port = 请输入有效的 Pod 端口（1–65535）。
containers-port_forward-invalid_local_port = 请输入有效的本地端口（0–65535）。
containers-port_forward-startup_timeout = 端口转发等待就绪超时（{ $secs } 秒）
containers-port_forward-startup_timeout_detail = 端口转发等待就绪超时（{ $secs } 秒）：{ $detail }
containers-port_forward-err_kubectl_missing = 未在 PATH 中找到 '{ $binary }'；请安装 kubectl 或在偏好设置 -> 容器中配置路径
containers-url-err_empty = URL 不能为空
containers-url-err_scheme = 仅支持在浏览器中打开 http:// 或 https:// 链接
containers-url-err_invalid_chars = URL 包含无效的控制字符、空白、引号或非法字符
containers-url-err_invalid_authority = URL 必须包含有效的主机地址
containers-error-binary_missing = 未在 PATH 中找到 '{ $binary }'；请安装或在偏好设置 -> 容器中配置路径
containers-error-command_timeout = '{ $command }' 执行超时（{ $secs } 秒）
containers-error-remote_runner_unavailable = 远程 SSH 命令执行器不可用，请启用 SSH 插件
containers-error-remote_session_disconnected = 远程 SSH 会话未连接
containers-error-pod_lifecycle_unsupported = Kubernetes Pod 不支持「{ $action }」，仅支持删除 Pod
containers-sidebar-active_forwards_title = 活动端口转发
containers-sidebar-stop_all_forwards = 全部停止
