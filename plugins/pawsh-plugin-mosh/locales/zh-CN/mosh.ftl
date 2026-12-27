# Fluent translation catalog `MoshKey` (`mosh.*`) — Simplified Chinese (`zh-CN`)

# Predict modes
mosh-predict-adaptive = 自适应
mosh-predict-always = 始终预测
mosh-predict-never = 关闭预测
mosh-predict-experimental = 实验模式

# Roaming states
mosh-roaming-connected = 已连接
mosh-roaming-roaming = 漫游中
mosh-roaming-reconnecting = 正在恢复
mosh-roaming-disconnected = 已断开
mosh-roaming-unavailable = 不可用

# Errors & installation guidance
mosh-error-not_installed = 未检测到 Mosh 客户端，请在本地安装或在 Windows 上启用 WSL 回退。
mosh-error-host_required = 请填写主机名或 IP 地址。
mosh-error-host_invalid = 主机名不能包含空白字符或以 '-' 开头。
mosh-error-ssh_port_range = SSH 端口必须在 1 到 65535 之间。
mosh-error-udp_range_invalid = UDP 端口范围格式须为单端口或 起始:结束（如 60000:61000）。

# Modal
mosh-modal-title = Mosh 连接
mosh-modal-env_native = 已检测到：{ $path }
mosh-modal-env_wsl = WSL 已就绪：{ $path }
mosh-modal-env_missing = 未在当前系统检测到 mosh。
mosh-modal-section_saved = 已保存的 Mosh 主机
mosh-modal-no_saved = 暂无已保存的 Mosh 主机配置。
mosh-modal-section_editor_new = 快速连接 / 新建配置
mosh-modal-section_editor_edit = 编辑 Mosh 配置
mosh-modal-field_name = 配置名称
mosh-modal-placeholder_name = prod-roam-01
mosh-modal-field_host = 主机名 / IP *
mosh-modal-placeholder_host = 10.0.1.42 或 host.example.com
mosh-modal-field_username = 用户名
mosh-modal-placeholder_username = ubuntu
mosh-modal-field_ssh_port = SSH 端口
mosh-modal-field_udp_range = UDP 端口范围
mosh-modal-field_server_path = 远端 mosh-server 路径
mosh-modal-placeholder_server_path = /usr/local/bin/mosh-server
mosh-modal-field_predict = 本地预测回显模式
mosh-modal-field_identity = SSH 私钥文件
mosh-modal-placeholder_identity = ~/.ssh/id_ed25519
mosh-modal-field_proxy_jump = 跳板机
mosh-modal-placeholder_proxy_jump = bastion.corp
mosh-modal-field_use_wsl = 通过 Windows WSL 启动
mosh-modal-field_wsl_distro = WSL 发行版
mosh-modal-placeholder_wsl_distro = Ubuntu
mosh-modal-btn_connect = 立即连接
mosh-modal-btn_save_connect = 保存并连接
mosh-modal-btn_save = 保存配置
mosh-modal-btn_new = 新建
mosh-modal-btn_cancel = 取消
mosh-modal-tooltip_edit = 编辑配置
mosh-modal-tooltip_delete = 删除配置
mosh-modal-tooltip_favorite = 切换收藏
mosh-modal-tooltip_close = 关闭
mosh-modal-footer_hint = Tab 切换输入框 · ↵ 连接

# Status bar
mosh-status-badge_rtt = Mosh · { $state } · { $rtt }ms
mosh-status-badge_no_rtt = Mosh · { $state }
mosh-status-pending = { $count } 待确认

# Settings tab
mosh-settings-tab_label = Mosh
mosh-settings-sec_environment = 运行环境
mosh-settings-sec_defaults = 默认设置
mosh-settings-badge_native = 原生就绪
mosh-settings-badge_wsl = WSL 回退
mosh-settings-badge_missing = 未安装
mosh-settings-refresh_env = 重新检测
mosh-settings-open_connect = 新建 Mosh 连接
mosh-settings-default_predict_title = 预测回显
mosh-settings-wsl_fallback_title = 启用 Windows WSL 回退
mosh-settings-wsl_fallback_desc = Windows 未安装原生 mosh 时改用 WSL 运行。
mosh-settings-adaptive_ms_title = 自适应预测激活阈值
mosh-settings-adaptive_ms_desc = 启用自适应本地回显的最小延迟
mosh-settings-underline_ms_title = 下划线提示延迟阈值
mosh-settings-underline_ms_desc = 超过此延迟时为未确认字符加下划线
mosh-settings-saved_count = 已保存 { $count } 个 Mosh 主机配置
mosh-sidebar-section_title = Mosh 主机
mosh-sidebar-short_name = Mosh
mosh-menu-new_mosh = Mosh 连接
mosh-menu-new_mosh_desc = 支持网络漫游与预测回显的 UDP 终端
