# Fluent translation catalog `VncKey` (`vnc.*`) — Simplified Chinese (`zh-CN`)

# Connect modal
vnc-dialog-title = VNC 连接
vnc-dialog-title_edit = 编辑 VNC 连接
vnc-dialog-sec_endpoint = 服务器与安全
vnc-dialog-sec_performance = 编码与显示
vnc-dialog-sec_saved = 已保存的 VNC 主机
vnc-dialog-no_saved = 暂无已保存的 VNC 主机。
vnc-dialog-field_name = 配置名称
vnc-dialog-placeholder_name = 例如：Ubuntu 工作站
vnc-dialog-field_host = 主机名 / IP *
vnc-dialog-placeholder_host = 192.168.1.10 或 desktop.lan
vnc-dialog-field_port = 端口 / :显示号 *
vnc-dialog-field_username = 用户名
vnc-dialog-field_password = 密码
vnc-dialog-placeholder_password = 连接时输入
vnc-dialog-field_via_ssh = 通过 SSH 主机连接
vnc-dialog-via_ssh_direct = 直连（无隧道）
vnc-dialog-via_ssh_unavailable = SSH 插件未启用 — 请在 设置 → 插件 中启用 SSH 以通过 SSH 主机隧道连接 VNC。
vnc-dialog-via_ssh_no_hosts = 暂无已保存的 SSH 主机 — 请在 SSH 侧边栏中添加。
vnc-dialog-via_ssh_missing_host = 所选 SSH 主机已不存在。
vnc-dialog-via_ssh_clear = 切换为直连
vnc-dialog-via_ssh_badge = 经 SSH
vnc-dialog-via_ssh_host = 经 { $host }
vnc-notice-tunnel_unavailable = SSH 插件未启用，无法通过 SSH 主机建立 VNC 隧道。
vnc-notice-tunnel_timed_out = SSH 隧道建立超时（{ $secs } 秒）。
vnc-notice-tunnel_failed = SSH 隧道建立失败：{ $detail }
vnc-dialog-field_security = 安全模式
vnc-dialog-field_tls_policy = TLS 证书策略
vnc-dialog-field_allow_insecure_auth = 允许不安全的身份验证
vnc-dialog-hint_allow_insecure_auth = 允许在未加密连接上不经提示发送 VNC 密码（不建议在非受信任网络中启用）。
vnc-dialog-warn_allow_insecure_auth = 如果此服务器不支持 TLS，密码将以明文方式发送。
vnc-dialog-field_encoding = 编码预设
vnc-dialog-field_depth = 色彩深度
vnc-dialog-field_shared = 共享会话
vnc-dialog-field_view_only = 仅查看模式
vnc-dialog-field_dynamic_resize = 动态远程分辨率
vnc-dialog-field_continuous = 连续帧推送
vnc-dialog-btn_save = 保存主机
vnc-dialog-btn_update = 保存修改
vnc-dialog-btn_new = 新建
vnc-dialog-btn_connect = 连接
vnc-dialog-footer_hint = Tab 切换字段 · ↵ 连接 · 密码仅存于内存
vnc-dialog-err_host_required = 请输入主机名或 IP 地址。
vnc-dialog-err_host_invalid = 主机名不能包含空白字符。
vnc-dialog-err_port_invalid = 端口必须在 1 至 65535 之间（或显示号 0–99）。

# Interactive Auth & TLS TOFU modals
vnc-auth-title = VNC 身份验证
vnc-auth-subtitle = { $endpoint }（{ $scheme }）
vnc-auth-btn_submit = 验证并连接
vnc-auth-scheme_apple_ard = Apple ARD（Diffie-Hellman）
vnc-auth-scheme_mslogon2 = UltraVNC MS-Logon II
vnc-cert-title = 验证 VNC TLS 证书
vnc-cert-mismatch_title = 证书已变更
vnc-cert-new_desc = 首次 TLS 连接 { $endpoint }，请核对 SHA-256 指纹：
vnc-cert-mismatch_desc = { $endpoint } 的证书与此前信任的指纹不匹配。
vnc-cert-expected_label = 此前信任的指纹
vnc-cert-received_label = 当前服务器指纹
vnc-cert-btn_trust_save = 信任并保存
vnc-cert-btn_accept_once = 仅本次接受
vnc-cert-btn_reject = 拒绝并断开

# Cleartext / Unencrypted Authentication Warning Modal
vnc-insecure_auth-title = 密码将以明文方式发送
vnc-insecure_auth-banner = 服务器 { $endpoint } 仅提供了未加密的身份验证（{ $scheme }）。您的密码和会话数据可能在网络中被截获。
vnc-insecure_auth-server_label = 服务器
vnc-insecure_auth-scheme_label = 身份验证方式
vnc-insecure_auth-advice = 建议在 VNC 服务器上启用 VeNCrypt TLS（X509Vnc/X509Plain）或通过 SSH 隧道连接以保护凭据。
vnc-insecure_auth-keyboard_hint = Tab / ← → 切换操作 · ↵ 确认 · Esc 取消
vnc-insecure_auth-btn_once = 仅本次连接
vnc-insecure_auth-btn_allow_profile = 连接并为此配置允许
vnc-insecure_auth-err_rejected = 连接已中止：已拒绝未加密的身份验证（{ $scheme }）。
vnc-insecure_auth-err_timeout = 连接已中止：等待确认未加密身份验证（{ $scheme }）超时（{ $seconds } 秒）。

# Live Session Controls (rendered inside DesktopPaneView live drawer)
vnc-live-sec_protocol = VNC 协议
vnc-live-encoding = 编码优先序
vnc-live-color_depth = 像素位深
vnc-live-tight_jpeg = Tight JPEG 压缩
vnc-live-continuous = 连续帧推送
vnc-live-keyboard_mode = 键盘模式
vnc-live-kb_auto = 自动
vnc-live-kb_keysym = 仅 Keysym
vnc-live-cap_continuous = 连续推送
vnc-live-cap_resize = 自适应分辨率
vnc-live-cap_ext_keys = 扩展按键
vnc-cert_policy-tofu = 首次信任
vnc-cert_policy-strict = 严格校验
vnc-cert_policy-accept_invalid = 忽略校验

# Quick-Connect & Sidebar
vnc-sidebar-section_title = VNC 远程桌面
vnc-sidebar-short_name = VNC
vnc-scale-fit = 适应
vnc-scale-fill = 填充
vnc-clip-both = 双向
vnc-clip-send = 仅发送
vnc-clip-recv = 仅接收
vnc-clip-off = 关闭
vnc-menu-new_vnc = VNC 远程桌面
vnc-menu-new_vnc_desc = VNC 远程桌面会话
vnc-qc-badge_vnc = VNC
vnc-qc-badge_vncs = VNC+TLS
vnc-qc-connect_vnc = VNC { $endpoint }

# Global Preferences tab
vnc-settings-tab_label = VNC
vnc-settings-sec_security = 安全与连接
vnc-settings-sec_codec = 编码与性能
vnc-settings-sec_display = 显示与输入
vnc-settings-sec_certs = 受信任证书
vnc-settings-sec_actions = 快捷操作
vnc-settings-no_certs = 暂无受信任证书。
vnc-settings-compression = Tight 压缩等级
vnc-settings-jpeg_quality = Tight JPEG 质量
vnc-settings-target_fps = 目标帧率
vnc-settings-fps_unlimited = 不限制
vnc-settings-scaling = 缩放模式
vnc-settings-clipboard = 剪贴板同步
vnc-settings-auto_reconnect = 断开后自动重连
vnc-settings-telemetry_hud = 显示性能监控条
vnc-settings-open_connect = 新建 VNC 连接
vnc-settings-clear_certs = 清除所有信任证书
vnc-settings-insecure_warning = 已禁用证书校验，连接可能遭受中间人攻击。
vnc-settings-tab_desc = 已保存主机、TLS 默认策略、编码与缩放。
vnc-sub-hosts_desc = 管理已保存的 VNC 主机连接。
vnc-sub-security_desc = 安全协议、TLS 策略、重连与受信任证书。
vnc-sub-display_desc = 编码、色深、帧率与剪贴板同步。
vnc-settings-saved_count = { $count } 台已保存主机
vnc-settings-certs_count = { $count } 个受信任证书
