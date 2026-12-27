# Fluent translation catalog `MuxKey` (`mux.*`) — Simplified Chinese (`zh-CN`)

# Mode labels
mux-mode-tmux_cc = tmux -CC
mux-mode-pawsh_mux = Pawsh 复用器

# Status bar badge
mux-status-tmux_badge = tmux -CC · { $session } ({ $windows }窗/{ $panes }格)
mux-status-tmux_badge_short = tmux -CC · { $session }
mux-status-mux_badge = Mux · { $session } ({ $clients })
mux-status-mux_badge_short = Mux · { $session }
mux-status-paused = 已暂停

# Panel modal
mux-panel-title = 终端复用器
mux-panel-tab_tmux = tmux -CC
mux-panel-tab_daemon = Pawsh Mux
mux-panel-sec_tmux_attach = tmux -CC 会话
mux-panel-sec_daemon_attach = Pawsh Mux 会话
mux-panel-sec_active_sessions = 活动复用器会话
mux-panel-no_active = 当前暂无活动的终端复用器会话。
mux-panel-field_session = 会话名称
mux-panel-placeholder_session = main
mux-panel-field_ssh_host = SSH 主机
mux-panel-placeholder_ssh_host = ubuntu@prod-01
mux-panel-field_endpoint = 端点
mux-panel-placeholder_endpoint = 127.0.0.1:0 或本地套接字路径
mux-panel-btn_attach_tmux = 接入 tmux -CC
mux-panel-btn_attach_mux = 接入 / 创建 Mux
mux-panel-btn_detach = 分离当前会话
mux-panel-btn_close = 关闭
mux-panel-tooltip_close = 关闭
mux-panel-footer_hint = Tab 切换输入框 · ↵ 接入 · Esc 关闭
mux-panel-error_session_required = 请填写会话名称。
mux-panel-error_session_invalid = 会话名称仅支持字母、数字及 '.'、'_'、'-'、':'。
mux-panel-info_windows_panes = { $windows } 个窗口 · { $panes } 个窗格
mux-panel-info_clients = { $clients } 个已连接客户端

# Settings tab
mux-settings-tab_label = 终端复用器
mux-settings-sec_tmux = TMUX -CC 控制模式
mux-settings-sec_daemon = PAWSH MUX 服务
mux-settings-tmux_binary_title = tmux 可执行文件
mux-settings-sync_layout_title = 同步分屏布局
mux-settings-scrollback_title = 历史回放缓冲
mux-settings-scrollback_kb = { $kb } KiB
mux-settings-open_panel = 打开复用器
mux-settings-saved_profiles = 已保存 { $count } 个复用器配置
mux-sidebar-short_name = 复用器
mux-qc-tmux_main_title = tmux -CC (main)
mux-qc-tmux_main_subtitle = 本地控制模式
mux-qc-mux_main_title = Pawsh Mux (main)
mux-qc-mux_main_subtitle = 持久化本地会话
mux-menu-new_mux = 终端复用器
mux-menu-new_mux_desc = 接入 tmux -CC 或持久化 Pawsh Mux 会话
