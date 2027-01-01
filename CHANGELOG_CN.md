# 更新日志

[English](CHANGELOG.md) | **简体中文**

本文件记录 **Pawsh** 的所有重要变更。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

## [Unreleased]

## [2.2.0] - 2027-01-01

### 亮点

推出**全协议统一、可配置的连接信息展示**，覆盖 SSH（含远程容器 exec 会话）、RDP、VNC/VNCS、Mosh、Telnet/Raw TCP、串口、Docker/Podman/Kubernetes 容器、`tmux -CC` / Pawsh Mux 以及本地 PTY 会话，提供安全级别分级、弱加密告警、点击展开详情弹窗与细粒度偏好设置项（`#42`）。同时完成**全应用界面精简与中英文案润色**，覆盖核心偏好设置、各类弹窗/浮层与全部 36 个内置插件，移除冗余徽章、装饰圆点、纯说明性横幅以及生硬的内部术语和啰嗦文案，使整体界面更加克制、清晰、耐看。

### 新增

- **全协议统一连接信息（`pawsh-core`、`pawsh-ssh`、`pawsh-term`、`pawsh.status_bar`、`rdp`、`vnc`、`mosh`、`telnet`、`serial`、`containers`、`mux`；关闭 #42）**：
  - 在 `pawsh-core` 中新增 `SessionConnectionInfo` 与 `SESSION_EVENT_CONNECTION_INFO`（`core.connection_info`），统一建模安全级别（抗量子 / 现代加密 / 弱加密 / 未加密 / 本地）、弱加密告警、详情行、简短算法名格式化、TLS 版本/密码套件辅助方法及纯文本剪贴板摘要。
  - 在 `russh::client::Handler::kex_done` 中捕获 SSH 密钥协商、加密算法、MAC（AEAD 时自动置空）、主机密钥、压缩、严格 KEX、服务端标识与重协商次数（不接触原始共享密钥，跳板中间节点不混入，并在认证阶段与密钥重协商期间完整保留），同时支持 `SshExecTransport` 透传远程容器协议标签。
  - 为本地 PTY、RDP（NLA/TLS/Standard RDP、编码器、分辨率、SSH 隧道、RD 网关）、VNC/VNCS（RFB 版本、TLS 版本与密码套件、认证与安全机制、SSH 隧道）、Mosh（SSH 引导、AES-128-OCB3、UDP 端口范围、预测模式）、Telnet/Raw TCP（明文告警、RFC 854 选项、换行符）、串口（端口、波特率、数据位/校验、流控）、容器（Docker/Podman/Kubernetes）与复用器（`tmux -CC` / Pawsh Mux）补齐连接信息上报。
  - 新增「状态栏」偏好设置页（`status_bar`）、设置搜索索引、命令面板开关（`status_bar.toggle_connection_info`）、紧凑可点击状态栏指示器以及带「复制详情」与「设置」快捷入口的 Z4 详情弹窗，完整支持中英双语。

### 变更

- **全应用界面精简与中英文案润色（`pawsh-app` 及全部 36 个内置插件）**：
  - 移除核心偏好设置及各子菜单插件中的常规状态徽章与概览卡片徽章堆叠（仅保留故障插件、可更新版本、正则编译错误与安全警告等需要处理的提醒徽章）。
  - 移除插件卡片、规则列表、静态运行时/代理列表、顶栏环境标签与拖拽预览中的装饰性静态圆点，消除圆点与状态徽章的双重重复标识，让圆点仅用于实时在线/运行/录制状态。
  - 将纯说明、加载中与正常就绪横幅改为克制的浅色文本；精简命令历史、云同步团队卡片、命令面板、补全弹窗、触发器、高亮器、SSH 主机导入与 RDP/VNC/Telnet/串口状态栏及抽屉中的多层标签堆叠；并将部分单选芯片组统一改为分段控件。
  - 精修中英文 FTL 文案与回退描述，去除复读式副标题、AI 腔调及泄漏给用户的内部/协议术语（`P1.5`、`OSC 133/7/1337`、`Schema v2`、`WCAG`、`Aho-Corasick`、`GPUI`、`防抖`、`TOFU` 等），累计精简 241 个文件、净减逾 2,000 行代码与文案。

## [2.1.4] - 2026-12-31

### 亮点

面向 Pawsh 2.1 的输入法体验、macOS Quake 下拉终端与插件稳定性精修补丁版本：推出**全平台终端区域自动切换系统英文输入法**（`[terminal].auto_switch_ime_to_english`），基于 macOS Carbon/HIToolbox TIS、Windows Win32 IMM32/TSF 与 Linux `fcitx5`/`fcitx`/`ibus` 实现无阻塞切换且绝不干扰同一窗格内的手动中文输入；升级 **macOS Quake 模式**，新增**隐藏程序坞图标**（`ActivationPolicy::Accessory`）选项并支持在全屏应用上方呼出，配合进程级 AppKit 失焦/空间切换监听与宽限期后延迟复检彻底消除浮窗残留；并修复禁用后重新启用 **`pawsh.ai` 与 `pawsh.history`** 插件时在 `HostActionSink` 挂载前触发主线程忙等假死的问题。

### 新增

- **全平台终端区域自动切换英文输入法（`pawsh-config`、`pawsh-app`）**：新增 `[terminal].auto_switch_ime_to_english` 配置项（默认关闭，同步更新 `config.schema.json`）、全平台可见的 **终端 → 键盘** 开关、`core.toggle_auto_switch_ime_to_english` 命令面板动作及双语设置搜索；在 `workbench/ime_switch.rs` 中实现零外部依赖、非阻塞的跨平台输入法切换（macOS Carbon/HIToolbox TIS 保留用户偏好的 ASCII 键盘布局、Windows Win32 `WM_IME_CONTROL` 配合 `SMTO_ABORTIFHUNG` 超时及 IMM32/非拉丁键盘回退并保护西方拉丁布局、Linux 后台线程驱动 `fcitx5-remote`/`fcitx-remote`/`ibus` 并在途合并），通过边沿触发的 `LayoutState::last_terminal_ime_focus` 仅在焦点进入或切换终端窗格时触发一次切换，不覆盖同一窗格内主动切回的中文输入法。
- **macOS Quake 隐藏程序坞图标与全屏上方呼出（`pawsh-config`、`pawsh-app`）**：新增 `[window.quake].hide_dock_icon`（仅 macOS，默认关闭，同步更新 `config.schema.json`）及 **工作区与窗口 → Quake 下拉终端** 开关与双语搜索索引；动态同步 `NSApplication` 激活策略（`Regular` ↔ `Accessory`，并在启动时以无界面模式直接生效），在 Quake 模式启用期间隐藏程序坞与 `Cmd+Tab` 图标并支持浮于全屏应用上方；同时在应用 `MoveToActiveSpace | FullScreenAuxiliary` 时清除互斥的 `FullScreenPrimary` 标志。

### 修复

- **macOS Quake 失焦自动隐藏可靠性与空间切换修复（`pawsh-app`）**：新增进程级 AppKit 监听器 `MacosQuakeBlurMonitor`，统一订阅 `NSApplicationDidResignActiveNotification`、外部应用的 `NSWorkspaceDidActivateApplicationNotification` 与 `NSWorkspaceActiveSpaceDidChangeNotification`，配合 `is_window_blurred_away` / `is_window_on_active_space` 检测与呼出宽限期结束后的单次延迟复检，确保点击外部应用、聚焦聚光灯/菜单栏/控制中心或切换桌面空间时浮窗可靠自动收起；修正 macOS 呼出激活时机防止跳回旧桌面空间，显示前先无激活取消隐藏，且失焦隐藏时不再调用 `[NSApp hide:]` 干扰目标应用焦点。
- **AI 助手与命令历史插件禁用重启用主线程假死修复（`pawsh.ai`、`pawsh.history`）**：重构事件驱动的 `run_ai_wakeup_loop` 与 `run_history_wakeup_loop` 唤醒循环，在 `HostActionSink` 尚未挂载时自动消费纯刷新类 `NotifyPluginUi`/`NotifyUi` 事件并在保留其他动作时于 `AwaitingSink` 挂起让出主线程，避免禁用后立即重新启用 `pawsh.ai` 或 `pawsh.history` 造成 GPUI 渲染被饿死；同步在 AI 停用取消后台任务后清理残留 `pending_actions`、为异步密钥检查回调增加活跃守卫，并消除 `CMD_EXPLAIN_FAILED_COMMAND` 中的嵌套 `ui.read()` 锁重入。

## [2.1.3] - 2026-12-30

### 亮点

面向 Pawsh 2.1 的 macOS 与分屏交互精修补丁版本：支持**直接拖拽当前活动标签页进入会话区分屏**，自动实时显露底层最近使用/相邻标签页作为落点并具备首帧布局投影与分隔线防误撕出保护；修复 **macOS 自定义标题栏下拖拽标签页误触发整个窗口移动**的问题，同时完整保留空白拖曳区与系统窗口平铺能力；并根治 **macOS `.app` 应用包中无法发现本地 Docker / Podman / nerdctl / Kubernetes CLI 与上下文环境变量**的问题，通过受控登录 Shell 探测与白名单环境变量注入覆盖容器发现、生命周期操作、详情检查、实时监控、端口转发与 PTY 会话全链路。

### 新增

- **拖拽当前活动标签页实时显露底层标签分屏（`pawsh-app`、`pawsh.tabs`、`pawsh.split_panes`）**：通过 `CoreState::last_active_tab` 与 `set_active_tab` 追踪最近使用的非插件视图标签页，新增 `pick_split_fallback_tab`、首帧窗格矩形投影（`pane_slots_union_rect`、`project_layout_pane_slots`）以及 `ActiveTabDragSession::stashed_active_tab` 暂存状态；将当前活动会话标签页拖入会话区时，立即实时显露最近活动（或最近邻非插件视图）标签页作为分屏目标，在显露工作区的分屏分隔线附近拖拽时抑制误触发新窗口撕出，松手零重启 PTY/SSH 完成分屏停靠，并在取消拖拽、拖回标题栏、跨窗口转移或停靠失败时完整恢复原活动标签与最大化窗格（`zoomed_pane`）状态。

### 修复

- **macOS 标题栏拖拽标签页误触发窗口移动修复（`pawsh-ui`、`pawsh-app`）**：在 Pawsh 自定义标题栏窗口配置中启用 `app_owns_titlebar_drag: true`，阻止 AppKit 将覆盖标签栏的原生顶部标题带抢占为系统窗口拖曳区（同时保持 `is_movable: true` 以确保空白区拖动与系统“窗口”菜单平铺正常）；在 `handle_titlebar_drag_mouse_down` 中增加 `window.default_prevented()` 守卫；并阻断核心标题栏新建标签按钮容器的左键事件冒泡。
- **macOS `.app` 应用包本地容器 CLI 探测与登录 Shell 环境补全修复（`pawsh.containers`）**：新增 `cli_env` 模块，在经由 `launchd` 启动（最小 GUI `PATH` 或未设置 `SHLVL`）时执行一次有界登录 Shell 环境探测，仅保留 Docker、Podman、nerdctl、Colima/Lima、Kubernetes、云认证插件、XDG、SSH Agent、代理与 TLS 等白名单环境变量；按优先级合并去重 `/etc/paths`、`/etc/paths.d/*` 及 macOS/Linux 常见容器与包管理器安装路径（Homebrew、OrbStack、Docker Desktop、Rancher Desktop、Podman、Nix、Snap 等）并校验可执行权限位；且在不污染进程全局环境的前提下，将补全后的 `PATH` 与白名单变量注入所有本地容器发现、生命周期操作、Inspect 检查、实时 Stats、托管 `kubectl port-forward` 及容器 PTY 子进程。

## [2.1.2] - 2026-12-30

### 亮点

面向 Pawsh 2.1 的偏好设置体系升级、分屏拖拽体验革新与全屏 TUI 滚轮修复版本：推出类 **Windows 贴靠风格的拖拽标签页到会话区直接分屏**（支持分屏窗格重新停靠、拖出成独立标签及跨窗口分屏停靠，全程零重启 PTY/SSH 会话）；将 **macOS 风格二级子菜单与实时一级概览头**全面推广至 15 个多分区内置插件，并重构 **关于** 及核心设置的一级概览页；全面**重组偏好设置分类与去重**（新增**AI 与代理**分组、将 **Pawsh MCP 服务器**迁入 **AI 助手 → 代理模式与 MCP**、将界面语言与关闭活跃会话行为迁入**工作区与窗口**并清理重复项）；彻底修复二级菜单与分组行在悬停/聚焦时的**圆角边缘溢出**问题；并根治 **`top` / `htop` 等全屏程序下的滚轮异常**——杜绝备用屏滚动穿透到历史输出，并修复 Windows ConPTY 下 X10 鼠标坐标编码越界导致快速滚动时误退出 `htop` 的严重问题。

### 新增

- **类 Windows 贴靠拖拽标签页分屏、窗格重排与跨窗口分屏停靠（`pawsh-core`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh-app`、`pawsh.split_panes`、`pawsh.tabs`、`pawsh.ssh`）**：新增 `LayoutNode::split_pane_with_subtree`、穿透式 `PaneSlotRect` 窗格坐标探针、`TabDragPayload::Pane`、`HostAction::{DockTabIntoSplit, MovePaneIntoSplit, BreakPaneToTab}` 与 `TabOrganizationProvider::{migrate_sessions_to_tab, adopt_split_sessions}`；将非活动会话标签页或分屏窗格（窗格标题栏或标签树子窗格行）拖入任意可见会话区域时，实时呈现带弹簧动效的类 Windows 贴靠半屏预览浮层（支持左/右/上/下四向象限、对角迟滞、标题栏重排宽容带，并在分屏悬停期间自动抑制“新窗口”撕出提示），松手即以 50/50 无缝停靠或跨窗格/跨窗口重排，全程不重启 PTY/SSH 会话且完整保留未读水印与进度状态；拖回标签栏即可拆出为独立标签页，并在关闭分屏插件时自动静默门控。
- **15 个内置插件接入 macOS 风格二级子菜单与实时一级概览（`pawsh-plugin-api`、`pawsh-ui`、`pawsh-app`、15 个内置插件）**：新增 `SettingsSubSectionDescriptor`、`SettingsBadgeTone` 及 `UiPlugin` 动态子菜单/一级概览头/焦点清理接口（`settings_tab_description`、`settings_sub_sections`、`render_settings_overview_header`、`render_settings_sub_section`、`clear_settings_input_focus`），完整保留**平铺**模式不变；为 `pawsh.ai`、`pawsh.cloud_sync`、`pawsh.notifications`、`pawsh.window_effects`、`pawsh.triggers`、`pawsh.vnc`、`pawsh.rdp`、`pawsh.ssh`、`pawsh.env_isolation`、`pawsh.intellisense`、`pawsh.motion`、`pawsh.highlighter`、`pawsh.recorder`、`pawsh.themes` 与 `pawsh.quick_launch` 共 15 个多分区插件上线二级子菜单、实时状态概览头、设置搜索直达子分区路由及子分区键盘焦点隔离，并确保 `Cmd+[` / `Alt+Left` 返回快捷键优先于插件文本框生效。

### 变更

- **“关于”页面与核心设置一级概览页重构（`pawsh-app`）**：在二级子菜单模式下重构**偏好设置 → 关于**一级页面，直接呈现应用身份卡片（版本、发布日期、运行平台/分发渠道、实时更新状态与检查/下载/安装按钮）、紧凑构建摘要（目标架构、更新通道、已启用插件数、MIT 许可、一键复制信息）及项目链接，并支持一级页面内搜索锚点高亮，将下钻菜单精简为**更新与发行说明**与**备份与重置**；同步为**终端**、**工作区与窗口**与**插件**一级概览页补齐实时摘要条与动态状态徽章（含异常插件告警徽章），全面消除泛化的“N 个分区”占位文案。
- **偏好设置导航分组重组与重复项清理（`pawsh-app`、`pawsh.ai`、`pawsh.tabs`）**：将左侧导航统一为 7 个均衡的 `SettingsNavGroup` 分组（新增**AI 与代理**分组，并在禁用 `pawsh.ai` 或 `--no-default-features` 构建时提供核心 **AI 与 MCP** 回退页；将 `env_isolation` 归入**协议与安全**，将 `mux` 归入**终端工具**）；将 **Pawsh MCP 服务器**（`pawsh mcp`）从**工作区与窗口 → 集成**迁移至 **AI 助手 → 代理模式与 MCP**（同步去重搜索结果并更新 CLI/IPC/审批路径提示）；将**关闭活跃会话时的行为**与**界面语言**迁至**工作区与窗口**；将**粗体显示为高亮色**与**显示输出时间戳**从**光标**分区拆分为独立的**输出显示**分区；并移除**工作区与窗口**中重复的**系统提示音**及 `pawsh.tabs` 中重复的**活跃会话显示方式**设置项。

### 修复

- **分组二级菜单与设置行悬停 / 聚焦圆角边缘溢出修复（`pawsh-components`、`pawsh-app`、内置插件）**：新增 `GroupRowPosition`、`SettingsNavRow`、`ToggleRow::group_position` 及基于精确同心圆角（`R_outer - 1px`）的悬停背景与内嵌聚焦环，全面覆盖核心二级子菜单（`sub_menu.rs`）、`SplitButton`、OOBE 插件卡片、字体与配置列表、偏好设置左侧导航栏及各插件分组开关卡片，在开启动效与减弱动态效果（`LowEnd`/`Minimal`）下均彻底消除圆角容器四角穿帮。
- **备用屏、`top` 与 `htop` 鼠标滚轮穿透历史及 ConPTY X10 异常退出修复（`pawsh-term`、`pawsh-app`）**：补全传统 `DECSET 47`/`1047`/`1048`、`DECSET 9`（X10 兼容）与 `DECSET 1015`（URXVT）模式处理、`DECRQM` 查询应答及无锁原子模式镜像；为终端引擎与窗格全部滚动路径加固 `ALT_SCREEN` 守卫，彻底禁止全屏程序下滚入主缓冲区历史记录；将 `DECSET 1007` 备用屏方向键转译（`\x1b[A`/`\x1b[B` 与 DECCKM `\x1bOA`/`\x1bOB`）扩展至主屏全屏 TUI（`APP_CURSOR && !SHOW_CURSOR`，如 Linux `procps-ng top`），且不误伤常规 Shell 或命令行进度动画；在 `ScrollAccumulator` 中改进像素轻滚累积与有界单次批量写入，修复 `htop` 轻滚无响应问题；并将传统 X10 滚轮坐标钳制在纯 7 位可打印 ASCII 范围（`1..=94`，`0x21..=0x7E`），彻底杜绝 Windows ConPTY 将 `>= 0x80` 字节扩展为 `U+FFFD` 造成协议失步并泄漏 `'q'` 键导致 `htop` 突然退出的问题。

## [2.1.1] - 2026-12-30

### 亮点

面向 Pawsh 2.1 的深度体验打磨、输入法定位、弹窗布局与断线重连反馈补丁版本：全面修复**中文/系统输入法（IME）候选框定位偏移与输入泄漏至终端区域**的问题，为所有核心与插件文本框实现精确的光标坐标锚定与浮层屏障隔离；从根源修复 `VirtualList` / `DynamicList`（`ListSizingBehavior::Infer`）引发的**命令面板底部多余黑色空白**，并系统加固全应用 60+ 弹窗、模态框与浮层尺寸；修复**触发器关键词高亮边框及徽章与滚动条缩略图（Minimap）重叠**并全面升级高亮边框与可关闭告警胶囊视觉设计；推出端到端**断线与自动重连实时视觉反馈**（非阻塞暗化遮罩、带倒计时与立即重连/取消/关闭按钮的悬浮状态条、标签页/侧边栏/分屏/状态栏脉动状态提示与 Mosh 重连优化）；为偏好设置新增类似 **macOS 系统设置的二级子菜单**导航布局选项；为全应用所有 23 处本地路径输入框统一接入**系统原生文件/文件夹选择浏览按钮**；并在 **AI 助手侧边栏**空状态下新增 3 条可一键发送的快捷提示建议。

### 新增

- **偏好设置 macOS 风格二级子菜单布局模式（`pawsh-config`、`pawsh-app`）**：新增可自由切换的**平铺（默认）**与**二级子菜单**偏好设置导航布局（`[ui].settings_layout_mode`，向后兼容 `#[serde(default)]` 并同步更新 `config.schema.json`），支持在偏好设置顶栏紧凑分段控件或 **工作区与窗口 → 界面与外观** 中即时切换；将多分区页面（**终端**、**工作区与窗口**、**插件**、**关于**）收纳为分组下钻菜单，配备 `< 返回分类` 按钮、可点击面包屑、`Cmd+[` / `Alt+Left` 返回快捷键、设置搜索直达子分区路由，以及退出子分区或切换布局时自动清理隐藏输入框焦点。
- **全应用本地文件与目录输入框原生浏览按钮（`pawsh-core`、`pawsh-components`、`pawsh-ui`、`pawsh-app`、11 个内置插件）**：新增可复用组件 `PathInputRow`（支持单文件、多文件、目录、文件/目录双按钮及保存路径 5 种模式）与兼容 Windows `FOS_PICKFOLDERS` 约束的原生路径选择器（`browse_*_input_row`），覆盖核心设置（自定义提示音、外部插件安装源）、窗口特效（壁纸）、主题（导入主题）、云同步（同步目录与团队目录覆盖）、会话录制（导出目录与回放文件）、RDP（共享磁盘）、Mosh（私钥）、触发器（脚本可执行文件）、AI（MCP 服务命令）、Mux（Unix 套接字）、SSH（私钥、自定义 Agent、证书多选、主机导入源、密钥生成保存路径）及 SFTP（本地路径、暂存目录、上传路径、外部编辑器）共 23 处本地路径输入框。
- **端到端断线与自动重连实时视觉反馈（`pawsh-core`、`pawsh-ssh`、`pawsh-components`、`pawsh-app`、`pawsh.mosh`、`pawsh.tabs`、`pawsh.split_panes`、`pawsh.status_bar`、`pawsh.ssh`）**：新增跨传输层协议 `SessionReconnectUpdate` 与 `CONTROL_CANCEL_RECONNECT`，覆盖 SSH（退避等待与卡死拨号即时取消、重试耗尽进入 `Failed` 状态）与 Mosh（兼容字符串网络状态载荷、漫游重连提示与**立即重连**时重建传输实例）；为终端窗格新增非阻塞微暗遮罩、断线时暂停/空心光标、顶部居中悬浮连接状态条（实时倒计时、断线原因、**立即重连** / **取消** / **关闭** 按钮，自动避让占位与悬浮模式小地图，空闲零定时器），同步增强标签页/固定标签/侧边栏/分屏标题栏的脉动状态指示（含多窗格异常透出）与状态栏一键重连操作。
- **AI 助手侧边栏空状态快捷提示建议（`pawsh.ai`）**：在 **命令生成**、**对话**（自动感知并附带脱敏的 `Errors` / `Git` 上下文芯片）与 **代理**（仅启动审批门控规划，不自动执行）三大模式的空状态下新增 3 条可点击的精简提示卡片；仅在输入框为空且空闲时展示，输入或提交后立即隐藏，内置防重复点击守卫并完整继承脱敏与未配置 API 密钥提示机制。

### 修复

- **IME 输入法候选框错位与终端区域输入法抢占修复（`pawsh-components`、`pawsh-ui`、`pawsh-app`、`pawsh.containers`、`pawsh.triggers`、`pawsh.ssh`、`pawsh.sftp`、`pawsh.serial`、`pawsh.telnet`、`pawsh.intellisense`、`pawsh.ai`）**：在 `TextInputDisplayElement::prepaint` 中引入按窗口隔离的 `FocusedTextInputImeRegistry` 光标矩形上报机制（并覆盖 SSH 主机导入与 SFTP 预览快速编辑多行文本框），使主窗口与插件窗口中任意聚焦文本框的操作系统 IME 候选框与预编辑浮层均精准贴合光标位置；全面加固 `terminal_owns_ime_focus()`、`handle_committed_text` 以及模态/延迟门户屏障（`UiPlugin::blocks_terminal_ime`、SFTP 抽屉确认弹窗、浮层、串口/Telnet `HexSend`、容器/触发器搜索与切换窗格/标签页时的 `external_drawer` 失焦），彻底杜绝输入法候选框或提交文本穿透到背后终端，并将字符坐标失效通知限定于 IME 宿主窗口以确保 `MotionPolicy::instant()` 下零多余动画帧。
- **弹窗 / 模态框 / 浮层尺寸异常与 Taffy `Infer` 列表高度膨胀修复（`pawsh-components`、`pawsh-app`、`pawsh.command_palette`、`pawsh.intellisense`、`pawsh.shortcuts_hud`、`pawsh.containers`、`pawsh.sftp`、`pawsh.ssh`、`pawsh.cloud_sync`、`pawsh.themes`、`pawsh.window_effects`、`pawsh.recorder`）**：在 `VirtualList`（`clamp_inferred_content_height`）与 `DynamicList`（`split_dynamic_list_infer_styles`）中从根源修复 Taffy `SizingMode::ContentSize` 忽略 `max_h` 导致命令面板及 16 处 `ListSizingBehavior::Infer` 浮层底部出现黑色空白的问题；为 `Popover` 增加视口最大高度自动回退，为剩余确认与空状态弹窗补齐 `.scrollable(true)`，修复终端右键菜单与设置重置/导入弹窗的视口边界裁剪、底部标题栏模式侧边栏浮层间距，以及录制回放与容器检查空状态高度贴合。
- **关键词高亮边框及徽章与小地图重叠修复与视觉升级（`pawsh-app`、`pawsh.triggers`、`pawsh.scp`）**：修正 `workbench/render.rs` 中窗格图层顺序，使自定义滚动条/小地图先于窗格叠层挂载；将原全铺 `.inset_0()` 高亮框替换为带清晰缩进的圆角高亮边框（`highlight_overlay.rs`）与柔和内发光（高对比度主题下自动关闭），升级符合 WCAG 对比度的可点击关闭告警胶囊（`● LABEL ×`），在所有宽度与占位/悬浮模式下完整避让小地图并保持终端选择与小地图拖动穿透；同时将 `minimap_right_inset_px()` 统一应用于视觉响铃、文件拖放边框、Vi/Hints/OSC 52/粘贴保护/反馈/重连悬浮条及 SCP 轻提示。

## [2.1.0] - 2026-12-29

### 亮点

面向终端操作体验、SFTP 文件管理效率、渲染性能与界面专业度的重磅功能版本：将 `Ctrl+Shift+Space` **Vi / 复制模式**全面升级为全量滚动缓冲区导航、软换行感知逻辑行搜索（带画布与滚动条实时高亮）及抗实时输出漂移的多屏可视化选区与复制（#37）；为 **SFTP 文件浏览器**新增 Windows 资源管理器风格的多选、鼠标框选（Marquee 拖拽选框）、多选右键菜单与递归批量删除（#35）；深度优化 **Neovim `j`/`k` 滚动与 OSC 10/11 响应延迟**——彻底消除 Windows 15.6 ms 定时器卡顿，引入零跳直写 PTY、精确 `DECSTBM` 行复用与混合行 Tier 1+2 ASCII 直绘快路径（#38）；在输出高亮插件中引入通用**正则捕获组 / 分段着色引擎**与可视化配置界面，升级 Linux 与 PowerShell 文件权限语义分段高亮；彻底清理 **AI 助手面板**及 12 个内置插件中的冗余说明文字与装饰图标（#36）；并将全工作区 **Cargo 依赖**升级至最新稳定版（含 `smallvec 2.0.0` 与 `gpui-kit 1.2.0`）。

### 新增

- **全量滚动缓冲区 Vi / 复制模式（`pawsh-term`、`pawsh-app`，#37）**：将 `Ctrl+Shift+Space` Vi 模式从仅限当前视口升级为覆盖完整历史回滚与活动屏幕的全缓冲导航，支持自动视口跟随滚动、完整 Vim 移动与操作（`gg`/`[N]gg`、`G`/`[N]G`、`ge`/`gE`、`{`/`}`、`%`、`f`/`F`/`t`/`T` + `;`/`,`、`Ctrl+u`/`d`/`b`/`f`/`y`/`e`、`PageUp`/`PageDown`、`zz`/`zt`/`zb`、`H`/`M`/`L`、`yy`/`Y`、`o`/`O`）、跨软换行拼接的全缓冲逻辑行搜索（`/`、`?`、`n`、`N`、`*`、`#`）及带缓存 `SearchMatchSnapshot` 的画布与滚动条高亮、基于单调绝对行号 `abs_line` 锚定的可视化选择（`v`、`V`、`Ctrl+v`，后台持续输出时选区不漂移）、进入时自动清理已有鼠标选区、Vi 期间临时展开折叠的 OSC 133 命令块、鼠标滚轮与点击定位，以及展示 1-based 行号/总行数/百分比、待执行操作符与匹配序号的精简状态 HUD。
- **SFTP 多选、框选拖拽与批量删除（`pawsh.sftp`，#35）**：在远程与本地双栏文件列表中实现 Windows 资源管理器风格的多选交互（单击、`Ctrl/Cmd+单击`、`Shift+单击`、`Ctrl+Shift+单击`、`Ctrl/Cmd+A`、`Escape` 以及远程聚焦时的 `Delete` / macOS `Cmd+Backspace`）；新增支持边缘自动滚动与 `Ctrl/Cmd` 增量框选的橡皮筋框选组件（`MarqueeFileListElement`），同时完整保留双击进入、右键菜单与多选文件拖出传输；右键菜单支持视口边界防溢出与门户浮层定位并保留多选状态；顶部工具栏新增简洁的 `{count} selected` 计数提示；加入非活动标签页删除弹窗隔离与外部点击失焦守卫；新增带目录递归警告、可滚动条目预览、部分失败继续执行及双语结果横幅的批量删除确认弹窗。
- **输出高亮捕获组 / 分段着色引擎与设置界面（`pawsh.highlighter`）**：新增通用的 `CaptureGroupStyle` 与 `HighlightRule::group_styles` 捕获组着色引擎（向后兼容配置序列化，未配置分组的规则保持零开销快路径，支持 `RegexSet` 预过滤、嵌套/重叠捕获解析、UTF-8/CJK `col_map` 精确映射以及无损 `v2 → v3` 内置规则自动迁移）；升级内置 Unix（`preset.perm.unix`）与 PowerShell（`preset.perm.powershell`）文件权限规则为按权限位语义分段着色并完整保留防误匹配守卫；在 **偏好设置 → 输出高亮** 中新增**捕获组**可视化编辑器，提供规则卡多色圆点预览、实时正则分组校验、检测分组一键选择芯片、防溢出选择器胶囊以及正则切换关键词时的隐藏焦点清理。

### 性能优化

- **备用屏 Neovim `j`/`k` 滚动与 OSC 查询延迟优化（`pawsh-core`、`pawsh-term`、`pawsh-app`，#38）**：
  - 在 `ALT_SCREEN` 备用屏下无条件绕过第二阶段自适应输出合并，并新增基于 SIMD 的立即刷新检测（覆盖 OSC/CSI/APC/DCS 查询与 DEC 2026 同步结束 `?2026l`），彻底消除 Windows 15.6 ms 系统时钟粒度导致的 OSC 10/11 延迟毛刺与掉帧阶梯卡顿。
  - 在 VTE 解析完成后立即派发 `pty_writes`，新增零跳直写接口 `LocalPtyTransport::try_write_fast`（`<= 64 B` 零堆分配）配合 RAII `in_flight_cmds` 严格 FIFO 追踪，并将 `pawsh-io` 运行时线程扩展至 `available_parallelism().clamp(2, 4)`。
  - 在 `AbsLineTracker` 中新增精确的 `ViewportScrollTracker`，在备用屏 `DECSTBM`、`scroll_up`/`scroll_down`、`reverse_index`、`insert_blank_lines` 与 `delete_lines` 时按行来源直接复用 `Arc<TerminalRow>` 指针（160×50 备用屏 `DECSTBM` 滚动 + 状态栏快照基准达 ~2.59 µs）。
  - 为 `TransferDetector::can_bypass_fast` 增加跨分块安全的 2 字节前瞻与复用缓冲区，消除状态栏、SGR 冒号子参数及 Rust `::` 等包含 `:`/`*` 输出时的频繁堆分配。
  - 为 `CachedRowVisual::Shaped` 增加混合行 Tier 1+2 ASCII 直绘快路径，使包含竖线分屏符、缩进线、图标或中文的 Neovim 行中的 ASCII 字符免于调用系统文字整形（同时完整保留连字与 BiDi 排序）。
  - 新增零分配按键文本快路径 `TerminalPaneView::send_committed_text`，在备用屏跳过命令行追踪与无关事件，收紧 Windows 非 IME 组合时的冗余坐标失效调用，并将后台备用屏小地图同步节流至 100 ms。

### 变更

- **AI 助手面板与全应用界面专业度清理（`pawsh.ai`、`pawsh-app`、12 个内置插件，#36）**：移除 AI 助手抽屉与 AI 设置中的快速示例引导卡片、魔棒按钮、大块多行 API 密钥警告横幅及冗余的双行多胶囊元数据栏，替换为克制的单行模型/上下文底栏与紧凑行内密钥提示；同步审计并清理 `pawsh-app` 与 12 个内置插件（`command-blocks`、`cloud-sync`、`history`、`intellisense`、`notifications`、`quick-launch`、`runbooks`、`snippets`、`ssh`、`ssh-tunnels`、`triggers`、`window-effects`）中泄露的内部阶段标签 `(P1.5)`、非 AI 界面的装饰性星芒/魔棒图标、冗长说明文案与废弃 FTL 翻译键。
- **工作区 Cargo 依赖升级与 `smallvec 2.0.0` 迁移（`Cargo.toml`、`Cargo.lock`、`deny.toml`、`pawsh-components`、`pawsh-app`、`pawsh.rdp`）**：将工作区依赖升级至最新兼容稳定版本——包括 `smallvec 2.0.0`（全工作区迁移至 const 泛型 `SmallVec<T, N>` 与零分配 `RenderImage::new([Frame::new(...)])`）、`gpui-kit 1.2.0`、`bitflags 2.13.3`、`lru 0.19.3`、`reqwest 0.13.6`、`thiserror 2.0.27` 以及 29 个锁定传递依赖（`zbus 5.19.2`/`6.10.0`、`async-compression 0.4.56`、`hyper-util 0.1.23` 等）；并移除 `deny.toml` 中已由新版 `zbus` 修复的过时 `RUSTSEC-2026-0724` 忽略条目。

### 修复

- **Vi 模式 Win/Linux `Ctrl+C`/`Ctrl+V` 路由与 CI `--no-default-features` 修复（`pawsh-app`、`pawsh-components`、`pawsh-ui`）**：在 `workbench/input.rs` 中为 Windows/Linux 智能 `Ctrl+C` 与 `Ctrl+V` 粘贴增加 Vi 模式守卫；格式化 6 个历史遗留未格式化 UI 文件，并为 `ui_layout_audit_settings_polish` 补齐插件特性 `cfg` 守卫以使 `--no-default-features` Clippy 与测试全量通过。

## [2.0.3] - 2026-12-29

### 亮点

Pawsh 2.0 的全面体验打磨与功能增强补丁版本：修复失效的 OSC 133 会话时间戳并新增面向本地与远程会话的左侧边栏每行输出时间戳（`[HH:MM:SS]`，全屏 TUI 自动隐藏）；扩充内置终端输出高亮规则，新增 IPv4/IPv6、MAC、URL、Unix/PowerShell 文件权限与多格式日期时间着色（自动执行 `builtin_version = 2` 配置迁移并修复误匹配）；支持配置 AI 代理最大超时时间（5–600 秒）并彻底消除 AI 设置中“令牌定价”等卡片下方约 605 px 的空白块；完善 SFTP Windows 多磁盘切换、虚拟“此电脑（磁盘）”根目录及绑定标签页下的路径输入；实现无 OSC 133 时远程 SSH 命令历史实时捕获与刷新；全面加固远程 SSH 命令块自动配置（慢速 MOTD/横幅等待、root/UTF-8/Fish 提示符、网络设备/TUI/密码安全守卫与 Bash 兼容修复）；全界面统一平滑滚动体验；在 **SSH → 实时延迟** 中新增标签页标题延迟显隐开关；并对核心设置与 25 个内置插件完成布局、中英文换行、对齐、密度与间距系统打磨。

### 新增

- **左侧边栏每行输出时间戳（`pawsh-term`、`pawsh-config`、`pawsh-app`）**：在本地与远程会话主屏幕的每行终端输出左侧提供可选的 `[HH:MM:SS]` 本地时间戳显示（在 `vim`/`htop` 等全屏备用屏 TUI 应用中自动隐藏，且不干扰终端文本框选与复制），可通过 **偏好设置 → 终端 → 显示输出行时间戳**（`terminal.show_line_timestamps`）或命令面板中的 **切换输出行时间戳** 实时开关。
- **内置终端输出高亮规则扩展（`pawsh.highlighter`）**：新增 IPv4/IPv6 地址、MAC 地址、URL、Unix（`drwxr-xr-x`）与 PowerShell（`-a----`）文件权限以及 ISO-8601、纯数字、紧凑 `yyyyMMdd` 与英文月份日期时间等内置语义着色规则，配套新增 **日期与时间** 与 **文件权限** 预设分组，并通过 `builtin_version = 2` 自动配置迁移无缝合入已有用户配置而不覆盖自定义规则。
- **可配置 AI 代理最大超时时间（`pawsh.ai`）**：在 **偏好设置 → AI** 中新增 **代理最大超时时间（秒）** 设置（支持 5–600 秒、默认 60 秒，提供常用预设与 ±5 秒微调），并在 AI 代理抽屉顶部新增可点击的 `超时 {secs}秒` 状态徽章，用于约束单次规划轮次与已批准步骤执行时长（同时遵循各 MCP 服务自身超时上限）。
- **SSH 标签页标题延迟显隐开关（`pawsh.ssh`）**：在 **偏好设置 → SSH → 实时延迟** 中新增 **在标签页标题中显示延迟** 开关，可独立控制是否在 SSH 标签页标题中显示 RTT 延迟读数，不影响状态栏与 SSH 侧边栏显示。

### 变更

- **全界面一致的平滑滚动（`pawsh-components`、`pawsh-ui`、`pawsh-app`、`pawsh.cloud_sync`、`pawsh.rdp`、`pawsh.recorder`、`pawsh.snippets`、`pawsh.vnc`）**：统一 `VirtualList`、`DynamicList`、偏好设置各列表（**插件**、**外部插件浏览器**、**快捷键**、**搜索结果**与**主题选择器**）以及工作台和插件中 21 处原生滚动容器的滚轮插值与遵循 `MotionPolicy` 的平滑滚动体验。
- **核心设置与 25 个插件界面布局、换行、对齐与密度打磨（`pawsh-app`、`pawsh-components`、25 个内置插件）**：系统审计并优化核心设置页、弹窗及 25 个内置插件的布局细节——修复中英文长文本折行截断、统一卡片对齐、内外边距、虚拟列表间距及密度缩放表现（含 SFTP **请求超时时间**卡片排版），并新增自动化布局回归测试（`ui_layout_audit_settings_polish`）。

### 修复

- **OSC 133 会话时间戳失效修复（`pawsh-term`、`pawsh.command_blocks`）**：为 PowerShell 集成脚本（`pwsh_init.ps1`）引入延迟 `PSReadLine` 回车钩子以解决后加载时丢失 `133;C` 执行标记的问题，为跳过 `133;C` 的 Shell 增加 `A -> B -> D` 回退推导，并确保终端缩放重排后命令块时间戳不丢失。
- **终端输出高亮误匹配修复（`pawsh.highlighter`）**：收紧词边界匹配逻辑，修复 PowerShell 权限字符串（`-a----`）被误判为 Git Diff 删行以及内核/版本号（`5.10.234-1`）误触发 IPv4 或日期高亮的问题。
- **AI 设置卡片下方大块空白修复（`pawsh.ai`、`pawsh-app`）**：彻底消除 **偏好设置 → AI** 中 **令牌定价**及同级 `VirtualList` 卡片下方约 605 px 的空白区块（并修正 AI 对话与代理抽屉中的列表高度），使嵌入式虚拟列表按实际内容高度精确布局。
- **SFTP Windows 多磁盘切换与绑定标签页路径输入修复（`pawsh.sftp`、`pawsh-app`）**：修复 SFTP 绑定活动 SSH 标签页时本地路径栏键盘输入被截获的问题；新增可点击的 Windows 磁盘快速切换条、`C:\` 上层的虚拟 **此电脑（磁盘）** 根目录视图以及完整的 Windows 盘符路径规范化（`D:`、`D:\` 与相对路径），覆盖本地浏览、目录对比与文件传输。
- **远程 SSH 命令历史实时更新修复（`pawsh-term`、`pawsh-core`、`pawsh-app`、`pawsh.history`）**：修复未启用 OSC 133 的远程 SSH 会话命令历史无法实时更新的问题——在 `TermProxy` 中新增经回显验证的提示符命令捕获机制，命令提交后即时刷新历史记录侧边栏，并优化跨 Shell `.bash_history` 去重逻辑。
- **远程 SSH 命令块自动配置全面加固（`pawsh-ssh`、`pawsh-term`、`pawsh.command_blocks`、`pawsh.ssh`）**：大幅提升远程 SSH Shell 集成（**内存注入**与**安装到远端**）的兼容性与安全性——增强对慢速 MOTD/登录横幅的等待容忍，支持 root（`#`）、UTF-8 与 `fish` 提示符，增加对非 POSIX 网络设备、全屏 TUI 与交互式密码提示的安全保护，过滤 Readline 折行与语法高亮回显干扰，并修复 Bash `PROMPT_COMMAND`、`DEBUG` 陷阱、`set -e`/`set -u` 及 Debian root 历史记录兼容问题。

## [2.0.2] - 2026-12-28

### 亮点

面向 Pawsh 2.0 的界面视觉打磨补丁版本：将标签页、状态栏与 SSH 侧边栏中的胶囊式延迟徽章改为简洁的纯彩色等宽文字显示；彻底修复 `pawsh-components` 中 `BoxShadow` 焦点环穿透透明/半透明控件并放大按钮尺寸的问题（解决粘贴确认等弹窗中取消按钮呈蓝色大块且文字发灰的异常）；全面统一核心界面与内置插件中的按钮尺寸、弹窗底部按钮规格、取消按钮样式及标题栏图标大小；并移除偏好设置左侧可折叠分组标题上的无用计数徽章。

### 变更

- **简洁纯彩色文字 SSH 延迟显示（`pawsh.ssh`）**：移除标签页、状态栏与 SSH 侧边栏中延迟徽章的胶囊底色、边框与圆点，改为仅展示带语义色彩的等宽文字（`< 80 ms` 绿色、`80–200 ms` 琥珀色、`> 200 ms` 红色），保留状态栏悬停统计提示与点击立即测速交互。
- **精简偏好设置导航分组标题（`pawsh-app`）**：移除偏好设置左侧可折叠分组标题右侧的静态数量胶囊徽章，保留折叠切换、搜索命中计数与底部固定徽章。
- **全界面按钮尺寸与标题栏图标统一（`pawsh-app`、`pawsh-components`、`pawsh.ssh`、`pawsh.ssh_tunnels`、`pawsh.sftp`、`pawsh.mosh`、`pawsh.snippets`、`pawsh.runbooks`、`pawsh.containers`、`pawsh.shortcuts_hud`、`pawsh.env_isolation`）**：将核心配置文件编辑器及 SSH、命令片段、操作手册弹窗底部按钮统一为 `ControlSize::Sm`；将工具栏、侧边栏、卡片、横幅、轻提示、快捷键与搜索栏中与文字按钮并排的硬编码 `.box_size(...)` 图标按钮统一为响应密度的 `ControlSize`；将多行粘贴确认与启动配置弹窗的取消按钮由 `Ghost` 调整为 `ButtonVariant::Secondary` 并统一 `8px` 间距；统一核心标题栏图标按钮为 `ICON_TOOLBAR`（`16px`）。

### 修复

- **焦点环底色穿透与按钮视觉放大修复（`pawsh-components`、`pawsh-ui`）**：将原先使用 `BoxShadow` 绘制焦点环（会穿透透明 `Ghost` 与半透明控件内部并向外膨胀）的逻辑全面替换为纯描边同心外框/内嵌焦点环叠层（`focus_ring_overlay_with_gap`、`focus_ring_inset_overlay`），覆盖 `Button`、`IconButton`、`Chip`、`ToggleRow`、`Slider`、`SegmentedControl`、`SegmentedOption`、`TabPill`、`NavRailItem`、`ListRow`、`TextInput` 与 `Modal`，并关闭 `gpui-kit` 内部按钮的重复焦点环。

## [2.0.1] - 2026-12-28

### 亮点

Pawsh 2.0 的首个综合打磨、渲染质量、长列表性能与安全补丁版本：重塑**偏好设置**信息架构，提供 6 组均衡可折叠导航、子分类页眉切换、单设置项级双语深度搜索与高亮定位滚动，以及设置列表/主题画廊虚拟化；在 `pawsh-components` 中新增零 `Entity` 的 GPUI 0.3 **通用虚拟列表引擎**（`VirtualList` 与 `DynamicList`），全量虚拟化工作台及 14 个内置插件共 17 处大列表并消除滚动每帧克隆与重排开销；彻底修复 **OSC 133 命令块**在 Windows PowerShell/ConPTY `cls`/`Clear-Host`、`Ctrl+L`、窗口缩放重排、备用屏缩放、DEC 2026 同步输出及字体缩放下的错位与幽灵绿条；修复**滚动条缩略图（Minimap）**空白断层、跨行采样混叠、窄窗格横向缺口与节流停滞问题；全面升级**应用内毛玻璃背景模糊**至 HiDPI 等比高清缓冲、IEC 61966-2-1 精确线性光预滤波、连续高斯/4 遍 Kovesi 模糊、IGN 抖动与 1:1 物理像素平铺微颗粒；并升级 **Cargo 依赖**（含修复 9 项安全公告的 `russh 0.67.1`）与 GitHub Actions 工作流。

### 新增

- **可复用 GPUI 0.3 虚拟列表引擎（`pawsh-components`）**：在 `crates/pawsh-components/src/virtual_list.rs` 中新增零 `Entity` 的 `VirtualList`（支持等高、自动首行测量等高及 `O(log N)` 前缀和变高行，内置 `VirtualScrollHandle`、预渲染过扫描、行间距与遵循 `MotionPolicy` 的平滑滚动）与 `DynamicList`（面向任意折行变高卡片的真 `O(visible)` 按需测量，支持 `FollowMode::Tail`、`append_only`、缩放感知自动重测与外部 `ListState` 同步）。

### 变更

- **偏好设置信息架构重构、深度检索与列表虚拟化（`pawsh-app`、`pawsh-ui`）**：将偏好设置侧边栏由 4 组拥挤平铺列表重组为 6 组均衡可折叠分组（每组 `<= 7` 项，带计数徽章与活跃项/搜索自动展开）；为超长页面（**终端**、**工作区与窗口**、**关于**）拆分子分类并新增固定页眉面包屑与分类胶囊栏；扩展中英双语搜索索引至单个具体设置项（结果上限由 60 提升至 200），新增固定搜索上下文横幅、命中设置高亮徽章及可靠的预绘制滚动定位；折叠未启用的 Quake 下拉终端控件，接入显式 `BackdropQualityTier` 并在终端页新增一键跳转**设置备份与重置**入口；全量虚拟化快捷键表、搜索结果、插件列表、外部插件浏览器与外观主题画廊。
- **全界面长列表虚拟化与每帧零冗余缓存（`pawsh-app`、`pawsh.sftp`、`pawsh.history`、`pawsh.command_palette`、`pawsh.ssh`、`pawsh.containers`、`pawsh.ai`、`pawsh.snippets`、`pawsh.tabs`、`pawsh.themes`、`pawsh.intellisense`、`pawsh.shortcuts_hud`、`pawsh.triggers`、`pawsh.runbooks`、`pawsh.recorder`）**：完成 14 个内置插件与 3 个工作台弹窗/浮层的滚动列表虚拟化，完整保留拖拽排序、键盘选中滚动跟随、右键菜单、悬停操作与无障碍支持；通过 SFTP 锁内原子版本号缓存（`snapshot_instance_with_revision`）、历史记录侧边栏与 `Ctrl+R` 浮层 `Rc<[HistoryMatch]>` 缓存（浮层上限由 150 提升至 1,000）、命令面板 `PaletteVirtualLayout` 缓存、容器活跃会话预索引（详情 JSON 虚拟化上限由 400 行提升至 50,000 行）以及触发器捕获输出 `O(1)` 会话映射彻底消除每帧克隆与重复过滤，并移除 SFTP、AI Agent 审计、命令片段与标签页侧边栏中的低截断上限。
- **依赖安全更新与 CI 工作流升级（`Cargo.toml`、`Cargo.lock`、`pawsh-ssh`、`pawsh-i18n-macros`、`pawsh.vnc`、`.github/workflows`）**：升级 `russh`（`0.66.2 → 0.67.1`，修复含客户端 GSSAPI/通道 DoS 与重协商主机密钥校验在内的 9 项 GHSA 安全公告）、`flate2`（`1.1 → 1.2`）、`uuid`（`1.29 → 1.30`）、`syn`（`2 → 3`）、`num-bigint`（`0.4 → 0.5`）及 46 个锁定依赖包（`tokio 1.55.1`、`zip 9.10.1`、`curve25519-dalek 5.1.1`、`gpui-fast* 0.1.25` 等）；同步升级 `ci.yml` 与 `fuzz-nightly.yml` 中的 `actions/upload-artifact@v7` 及 `actions/cache/{restore,save}@v6`。

### 修复

- **OSC 133 命令块定位与浮层同步修复（`pawsh-term`、`pawsh-app`、`pawsh.command_blocks`）**：通过在 `TermProxy` 中于 VT 清屏事件发生的精确时刻同步修订命令块并维护严格单调顺序，彻底修复 Windows PowerShell/ConPTY 执行 `cls`/`Clear-Host`（`ClearMode::Below`）、`ClearMode::Above`、`Ctrl+L`（`ClearMode::All`）、`CSI 3 J`（`ClearMode::Saved`）、`DECCOLM` 与终端重置后活动提示符下方残留幽灵绿条的问题；新增缩放时纵向 + 横向逻辑行（`WRAPLINE`）精确重排坐标映射与备用屏退出对齐；在 DEC 2026（`BSU`..`ESU`）同步输出期间遇到 OSC 133 或内联图形时精确刷新并恢复剩余超时窗口；为 PowerShell 包装脚本增加 `133;D` 保护避免空回车/`Ctrl+C` 误发完成标记；补齐缩放、字体缩放（`font_dirty` 即时重算行高）、显隐切换与亚行像素滚动时的浮层同步，并过滤越界提示符刻度与非有限浮层数值。
- **滚动条缩略图空白断层、混叠与同步停滞修复（`pawsh-term`、`pawsh-app`、`pawsh.minimap`）**：修复增量更新错误复用旧屏幕未填满空行导致缩略图出现大段空白的根因（严格以 `prev_abs_screen_top`、`layout_epoch` 与 `abs_line_zero` 对齐校验复用，并在 `RIS`/`CSI 2 J`/`CSI 3 J` 时递增 `layout_epoch`）；引入相位稳定不重叠采样窗口与窄窗格（`cols < 64`）全宽填充分箱，消除跨行空行混叠与横向缺口；在后台 Worker 镜像 `prompt_marks_rev` 防止陈旧发布；新增突发输出 120ms 节流尾沿刷新定时器与切回标准滚动条时的状态清理；修复已淘汰/越界标记误画在顶部、滑块与点击映射偏差及空回滚拖拽卡死问题。
- **应用内毛玻璃背景模糊画质与磨砂质感升级（`pawsh-components`、`pawsh-app`）**：将固定 `4×` / `320×200` 低分采样升级为保持宽高比且感知 HiDPI 的各向同性缓冲（`Full` 档最高 `768×480`，`BalancedLite` 档最高 `122,880` 像素），并纳入缩放因子与亚像素滚动哈希；新增线性光解析抗锯齿字符/矩形预滤波并校准字形密度权重，彻底消除偏好设置背后出现摩尔纹条纹与霓虹色块；模糊管线升级为精确 IEC 61966-2-1 sRGB 查找表、连续精确可分离高斯（`sigma <= 3.5`）+ 4 遍 Kovesi 盒式模糊 + 平滑 3 遍散射光晕、亮度衰减饱和度增强与交错梯度噪声（IGN）抖动；微颗粒纹理改为 1:1 物理像素无缝平铺并恢复高光玻璃倒角，同时在开启减弱动态效果时严格降级为 `Flat`。
- **SSH 隧道快捷模板发布顺序与异步竞态加固（`pawsh.ssh_tunnels`）**：在写入 `pending_clipboard` 与触发 `ui_notify` 之前先提交聚合统计与就绪提示横幅（并补齐关闭后 epoch 保护），消除多线程下剪贴板/界面观察者在提示或活跃计数落盘前提前看到已绑定端点的竞态；修复 `TunnelsSharedState` 回退 Tokio 运行时在异步上下文中释放时的 panic；同时将快捷模板异步测试中的固定短轮询替换为基于 `ui_notify` 的确定性等待，并新增发布顺序回归测试。
- **云同步与 Windows 运行时稳定性修复（`pawsh.cloud_sync`、`pawsh-app`、`pawsh-term`）**：消除云同步中的 `Notify` 唤醒丢失竞态，并加固 Windows 运行时命令重试与 ConPTY 边界场景。

## [2.0.0] - 2026-12-28

### 亮点

全面交付第六阶段**平台、生态与工程化升级**，以 100% 纯 Rust 完整构建涵盖 12 个核心 crate 与 36 个可独立热开关内置插件（共 48 个工作区 crate）的 Pawsh 2.0 架构：以纯 Rust **`wasmi` 2.0** 替换自定义 WASM 解释器（指令燃料计量、`StoreLimits` 上限、WIT/ABI v2、绑定清单权限的 Ed25519 签名校验、显式审批且可实时开关的权限模型、`pawsh-plugin-sdk`、`cargo-generate` 模板、3 套示例插件与内置**外部插件浏览器**）；新增**更新后健康检查自动回滚**、**Linux AppImage 与独立 `tar.gz` 自动更新**、最小权限 **Flatpak 沙箱**与跨平台 **Nix Flake**；建立 **`cargo-deny` 供应链治理**、**8 个夜间 `cargo-fuzz` 目标**、**`proptest` 解析器属性测试**、**覆盖率与基准性能回归 CI** 及 9 套弱覆盖密度测试；交付**配置健壮性升级**，提供 Draft 2020-12 JSON Schema（`assets/schema/config.schema.json` 与 `#:schema` 提示）、非阻断未知键警告横幅、带自动原子备份的 `v0 → v1 → v2` 版本迁移及**导出 / 预校验差异预览导入 / 重置设置**；将全部 81 个翻译目录（162 个 `.ftl` 文件、5,372 个词条）迁移至 **Project Fluent（`fluent-bundle`）**，提供编译期键校验（`pawsh-i18n-macros`）、数据驱动 BCP-47 `Locale` 与 CI 检查；新增纯 Rust **AccessKit 0.24** 桥接、后台线程 **Linux AT-SPI2 D-Bus** 信号发射与全主题 WCAG 焦点环/纯键盘导航审计；将全部 12 个超 3,000 行大文件及 `PawshWorkbench` 重构为 1,500 行以内的高内聚子模块与子状态（全工作区 0 非测试 `.unwrap()` 并启用 `clippy::undocumented_unsafe_blocks = "deny"`）；并完善开源社区治理模板、`docs/shell-integration.md`、`docs/translating.md`、`docs/migration-2.0.md` 与文档计数 CI 校验。

### 破坏性变更

完整升级步骤请参阅 **[Pawsh 1.x 升级至 2.0.0 迁移指南](docs/migration-2.0.md)**：

- **外部插件 ABI v2（`pawsh-plugin-runtime`、`pawsh-plugin-sdk`）**：外部 WASM 与 Lua 插件需升级至 `api_version = 2`，并在 `plugin.toml` 中声明所需权限，安装前必须经**权限审批弹窗**显式授权；可选 Ed25519 签名现同时绑定清单权限与入口字节。
- **Flatpak 沙箱最小权限收紧（`packaging/flatpak`）**：移除宽泛的 `--filesystem=home` 与 `--talk-name=org.freedesktop.Flatpak`，改用 XDG Desktop Portals、限定目录 `xdg-{config,data,cache}/pawsh:create` 与只读 `~/.ssh:ro`。如需访问宿主 Flatpak 或自定义目录，可通过 `flatpak override --user ...` 按需授权（详见 [`docs/packaging.md`](docs/packaging.md)）。
- **版本化配置（`config_version = 2`）与数据驱动 BCP-47 `Locale`（`pawsh-config`、`pawsh-core`）**：`config.toml` 新增 `config_version = 2` 与顶部 `#:schema` 提示，现有 1.x 配置会在创建原子备份后自动迁移（`v0 → v1 → v2`）；面向 Rust 贡献者，`pawsh_core::i18n::Locale` 已从双变体枚举升级为数据驱动 BCP-47 结构体（完整保留 `Locale::En` 与 `Locale::ZhCn` 关联常量）。

### 新增

- **2.0 完整文档、社区治理模板、Shell 集成与 2.0 迁移指南及文档计数 CI（`README.md`、`README_CN.md`、`docs/`、`.github/`、`scripts/check-docs-counts.py`）**：全面更新 `README.md`、`README_CN.md` 与 `docs/architecture.md`，补齐第 1–6 阶段全部特性、12 个核心 crate 与 36 个内置插件（共 48 个工作区 crate，含 RDP、VNC、Quick Launch、Runbooks、History）及全新远程桌面展示章节；新增 `scripts/check-docs-counts.py` 校验脚本、单元测试与 `docs-counts` CI 任务以自动对齐 `Cargo.toml` 中的 crate/插件数量与 36/36 覆盖率；新增 `CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`、GitHub 表单 Issue 模板与 PR 模板；更新 `docs/plugin-api.md` 中的 2.0 `ServiceRegistry` 契约，并发布 `docs/shell-integration.md` 与 `docs/migration-2.0.md`。
- **Project Fluent（`.ftl`）国际化运行时、编译期键校验、数据驱动 `Locale` 与 CI 检查（`pawsh-i18n-macros`、`pawsh-core`、`pawsh-config`、`pawsh-app`、`scripts/check-i18n-keys.py`、`docs/translating.md`）**：将全部 81 个翻译目录（覆盖 40 个 crate/插件语言根目录、162 个 `en`/`zh-CN` `.ftl` 资源文件、5,372 个翻译键）从内联 Rust 宏字符串迁移至纯 Rust `fluent-bundle` 0.16（关闭双向隔离符并内置 `PLATFORM()` 平台选择器）与 `unic-langid` 0.9 驱动的 Fluent `.ftl` 资源；新增 `pawsh-i18n-macros` 过程宏在编译期校验 `.ftl` 语法、英文键存在性与 `$variable` 占位符一致性（含 `locale.toml` 元数据发现与 `concat_bundles!`）；将硬编码双枚举 `Locale` 重构为数据驱动 BCP-47 `Locale`，支持动态语言回退链（`zh-HK → zh → en`）、有界防符号链接的外部 `locales/<lang>/*.ftl` 目录加载、BCP-47 配置 Schema 及偏好设置/OOBE 动态语言选择器；新增 `scripts/check-i18n-keys.py` 校验脚本、`i18n-keys` CI 任务与翻译指南 `docs/translating.md`。
- **供应链治理、夜间模糊测试、属性测试、覆盖率/基准回归 CI 与弱覆盖模块测试密度提升（`deny.toml`、`.github/workflows`、`fuzz/`、`benches/`、`scripts/`）**：新增 `deny.toml`（cargo-deny v2 安全公告、宽松开源 SPDX 许可证白名单、禁用 OpenSSL/libssh2 等 C 绑定以强制纯 Rust 策略、仅允许 crates.io 源，覆盖含 `wasmi` 与 `schemars` 在内的全部 1,120 个依赖包）、`.github/dependabot.yml`（每周分组更新根目录 Cargo、`fuzz/` 及 GitHub Actions）与 `cargo-deny` CI 任务；新增独立排除的 `fuzz/` 模糊测试工作区，包含 8 个 libFuzzer 目标（`vt_osc_dcs_apc`、`osc133_parser`、`graphics_decoders`、`plugin_loaders`、`ssh_config_known_hosts_importers`、`rfb_pdu_parser`、`rdp_pdu_parser`、`zmodem_trzsz_decoders`）、46 个确定性语料种子、夜间模糊测试工作流（`.github/workflows/fuzz-nightly.yml`）及稳定版 Rust 语料回放冒烟测试；新增仅限开发依赖的 5 套 `proptest` 解析器属性测试、`cargo-llvm-cov` 覆盖率 CI（含 `35.0%` 基线下限）、热点路径 Criterion 基准测试与 `scripts/check-bench-regression.py`（`>10%` PR 性能回退拦截门禁），并新增 9 套零冲突 `*_density.rs` 边界与集成测试覆盖内联图形、OSC 133、`SessionManager`、分屏、搜索、缩略图、广播、触发器与通知模块。
- **外部插件运行时（`wasmi` 2.0）与细粒度权限安全模型（`pawsh-plugin-runtime`、`pawsh-app`）**：以 100% 纯 Rust **`wasmi` 2.0** 替换自定义 WASM 子集解释器（支持指令燃料计量、`StoreLimits` 内存/表上限、完整 WebAssembly 2.0 规范以及稳定 WIT / 线性内存 ABI v2），配合模块化加固纯 Rust Lua 虚拟机、清单 `api_version` / `min_pawsh_version` 严格版本校验、可选 Ed25519 包签名验证（绑定清单权限与入口文件），以及用户显式审批且支持实时开关的 7 大核心能力（脱敏受限 `TERMINAL_READ`、遵循环境隔离防线的 `TERMINAL_WRITE`、`SESSION_EVENTS`、原生 GPUI `DECLARATIVE_UI` 声明式面板、`STATUS_BAR`、`COMMAND_PALETTE`、带域名白名单与 SSRF 重定向拦截的纯 Rust HTTPS `NETWORK_IO` 以及防路径穿越与符号链接越狱的 `FILESYSTEM_READ`）。
- **外部插件 SDK、示例、双语开发指南与插件浏览器（`pawsh-plugin-sdk`、`pawsh-app`、`examples/plugins`、`docs/plugin-dev-guide_CN.md`）**：新增 `pawsh-plugin-sdk` 依赖包（`wit/pawsh-plugin.wit` 与 `#![no_std]` 客体 SDK）、`cargo-generate` 模板、3 个完整示例插件（`rust-wasm-uptime`、`lua-quick-notes`、`tinygo-env-badge`）、中英双语开发指南（`docs/plugin-dev-guide.md`、`docs/plugin-dev-guide_CN.md`），并在**偏好设置 → 插件**中新增**外部插件浏览器**与**安装权限审批弹窗**，支持从本地归档、HTTPS 链接或 GitHub 索引 JSON 异步安装、更新、卸载并实时开关每项权限。
- **AccessKit 无障碍树桥接、完整 Linux AT-SPI2 D-Bus 信号发射与键盘/焦点环全面审计（`pawsh-ui`、`pawsh-components`、`pawsh-app`、`docs/accessibility.md`）**：新增纯 Rust AccessKit 0.24 无障碍树桥接模块（`crates/pawsh-ui/src/a11y/accesskit_bridge.rs`），完整映射工作台框架、标签页、侧边栏、偏好设置、弹窗、实时区域播报及终端文本/光标/选区（`Role::Terminal` 与 `Role::TextRun` 合成行），并支持双向 `ActionRequest` 路由与 GPUI 原生无障碍子树联动；补全 100% 纯 Rust 后台线程 Linux AT-SPI2 D-Bus 协议发现与信号发射（零 `libdbus` C 依赖、有界帧校验与无死锁释放），并增强 macOS NSAccessibility 与 Windows UI Automation 文本光标/选区事件通知；修复焦点环透明叠层对比度问题，确保 14 套内置主题（含全部 4 套高对比度主题 `>= 4.5:1`）满足 WCAG 标准，补全 `Slider` 键盘与 ARIA 支持，修复偏好设置、配置外观编辑器与多行粘贴确认弹窗的纯键盘焦点导航问题，并新增无障碍使用与测试指南 [`docs/accessibility.md`](docs/accessibility.md)。
- **配置 JSON Schema 与编辑器校验（`pawsh-config`、`assets/schema/config.schema.json`）**：基于纯 Rust `schemars` 新增确定性 JSON Schema Draft 2020-12 生成（`assets/schema/config.schema.json`），覆盖 `AppConfig`、所有嵌套配置及全部 36 个内置插件命名空间，并在保存的 `config.toml` 顶部自动写入 `#:schema` 提示以支持 Taplo / Even Better TOML 自动补全与校验。
- **未知配置键警告与版本化配置迁移（`pawsh-config`、`pawsh-app`）**：新增非阻断式基于 Schema 的未知配置键检测及可关闭的中英双语工作台警告横幅（支持**打开 `config.toml`** 与**忽略**，热重载修复后自动清除），并引入有序 `config_version` 迁移框架（`v0 → v1 → v2`），支持迁移前自动原子备份（备份失败时绝不覆盖原文件）与更高版本配置的安全前向兼容加载。
- **设置导出、校验导入与重置（`pawsh-config`、`pawsh-app`）**：在**偏好设置 → 关于**中新增**导出设置**（纯 Rust `.zip` 归档，严格排除凭据/钥匙串/信任记录，并通过 `SecretRedactor` 脱敏 `config.toml`、`launch_configs.toml`、`profiles`、`keybindings` 与 `themes` 中的敏感值）、**导入设置**（防 Zip-Slip / Zip-Bomb / SHA-256 与 TOML 预校验、按文件/键展示差异预览弹窗、自动备份当前配置并支持从损坏配置恢复导入）以及**重置所有设置**（二次确认并自动创建带时间戳的备份）。
- **更新后启动健康检查与自动回滚（`pawsh-app`）**：为 Windows、macOS 与 Linux 原地更新新增替换前完整备份与原子化的 `pending-update.json` 启动健康状态机——工作台正常初始化并稳定运行（15 秒观察窗口及正常退出确认）后自动清理备份；若新版本启动崩溃或异常退出，自动恢复上一版本并防无限回滚循环，同时在下次启动顶部展示支持中英双语、高对比度主题与无障碍播报的回滚通知横幅。
- **Linux AppImage 与独立 `tar.gz` 自动更新及包管理器升级指引（`pawsh-app`）**：新增 Linux 运行时安装方式检测（`AppImage`、`tar.gz`、`Flatpak`、`deb`、`rpm`、`AUR`、`Nix`），为 AppImage 与用户可写目录的独立 `tar.gz` 安装启用经 SHA-256 与 ELF 校验的原子替换自动更新及早期退出回滚守护；对 Flatpak、APT、DNF、AUR 与 Nix 等外部包管理器安装保持禁止自覆盖，并在**偏好设置 → 关于**中展示带一键复制命令的双语升级提示。
- **Flatpak 最小权限沙箱收紧、Nix Flake 与打包文档（`packaging`、`flake.nix`、`docs/packaging.md`）**：同步收紧 Flatpak 清单与清单生成脚本，移除宽泛的 `--filesystem=home` 与 `--talk-name=org.freedesktop.Flatpak`，改用 XDG Desktop Portals（`org.freedesktop.portal.Desktop`）、限定目录 `xdg-{config,data,cache}/pawsh:create` 与只读 `~/.ssh:ro`；新增纯 Rust 跨平台 `flake.nix`（支持 `x86_64`/`aarch64` Linux 与 macOS）以及完整的 `docs/packaging.md`（涵盖更新矩阵、自动回滚、Flatpak 权限覆写、Nix 用法、Snap 评估与暂缓代码签名说明）。

### 变更

- **`PawshWorkbench` 子状态拆分与全工作区安全卫生加固（`pawsh-app`、`Cargo.toml`）**：将 `PawshWorkbench` 的 145 个平铺运行时字段拆分为 5 个高内聚子状态结构体（`SessionsState`、`LayoutState`、`ChromeState`、`OverlayState`、`ServicesState`），并将 `workbench/mod.rs` 拆解至 1,500 行以内（新增 `appearance.rs`、`window_ops.rs`）；完成全工作区 911 个 `.rs` 文件非测试代码 0 `.unwrap()` 审计，补全跨平台（含 Windows/Linux/wasm32 条件编译块）全部 539 个 `unsafe` 块、19 个 `unsafe impl` 与 40 个非基准 `unsafe fn` 的 `// SAFETY:` / `# Safety` 文档，将 `clippy::undocumented_unsafe_blocks` 提升为 `deny`，并隔离双语单测消除单线程测试下的全局语言泄漏。
- **核心大文件模块化重构（`pawsh-term`、`pawsh-ssh`、`pawsh-app`）**：重构六个超过 3,000 行的核心模块文件（`pawsh-term` OSC 133 引擎、`pawsh-ssh` SFTP 客户端，以及 `pawsh-app` OOBE 向导视图、终端设置页、偏好设置全局搜索与跨平台窗口模式），拆分为 45 个职责内聚且均少于 1,500 行的子模块，零行为变更。
- **插件大文件模块化重构（`pawsh.sftp`、`pawsh.cloud_sync`、`pawsh.ssh`、`pawsh.intellisense`）**：重构六个超过 3,000 行的插件大文件（`pawsh-plugin-sftp` 状态模块、`pawsh-plugin-cloud-sync` 状态模块、`pawsh-plugin-ssh` 侧边栏与 UI 插件模块、`pawsh-plugin-intellisense` 补全引擎与动态路径提供者模块），拆分为 42 个职责内聚且均少于 1,500 行的子模块，零行为变更。

## [1.12.0] - 2026-12-28

### 亮点

全面交付第五阶段**生产力与工作流升级**，涵盖项目工作区、操作手册、命令片段、触发器、通知推送、云端/团队同步、智能补全扩展与可自定义侧边栏：推出可复用的**命名启动配置**（含 `pawsh cli launch` 与系统任务栏/Dock/`.desktop` 快捷菜单集成）及 SHA-256 绑定的 **`.pawsh/workspace.toml` 项目工作区信任机制**；发布基于共享参数化模板引擎（`pawsh_core::template`）的**交互式 Markdown 与 Warp YAML 操作手册插件**（`pawsh.runbooks`）；升级**命令片段 2.0 与触发器 2.0**，新增 YAML/JSON 导入导出、枚举选项变量、带危险命令守卫的 SSH 主机组批量执行、确认门控脚本、钥匙串 Webhook、WCAG AAA 行内文本高亮及捕获输出面板；升级**通知系统 2.0**，带来零空转静默/后台活动提醒与系统钥匙串托管的 ntfy/Webhook/Slack/Telegram 远程推送；全面加固**云端同步 2.0**，提供 5 大端到端加密个人同步范围、OOBE 可选防抖自动同步以及基于纯 Rust `ring` Ed25519 的共享团队保险库签名、密码学角色校验、密钥轮换/吊销与防篡改审计日志；新增有界外部 **Fig/withfig JSON 智能补全规范**加载与 SHA-256 校验社区规范包；并推出全局**插件侧边栏左右停靠位置可配置**与全新的**本地/远程命令历史侧边栏插件**（`pawsh.history`）。

### 新增

- **云端同步 2.0 个人端到端加密同步项（`pawsh.cloud_sync`、`pawsh-app`）**：新增可独立开关的 5 大个人端到端加密同步范围——**SSH 主机列表**（仅同步非机密元数据、嵌套文件夹与 TOTP/SSH 配置元数据，绝不导出密码、私钥或 TOTP 密钥）、**自定义快捷键**（原子持久化并立即实时生效）、**命名启动配置**（仅同步用户 `launch_configs.toml` 并强制脱敏敏感环境变量与命令，严格排除 `.pawsh/workspace.toml` 与 `workspace_trust.json`）、**Markdown 操作手册**（通过 `RunbooksSyncProvider` 解耦同步）以及加固后的**命令历史**（导出与导入双向脱敏、8 MiB 容量上限保护与幂等去重合并），并显式展示各同步项状态与错误信息。
- **首次引导可选防抖自动同步开关（`pawsh-app`、`pawsh.cloud_sync`）**：在 OOBE 首次引导与**偏好设置 → 云端同步**中新增默认关闭的可选自动同步开关及防抖间隔设置（`15 秒`–`1 小时`，默认 `60 秒`），可将高频编辑合并为单次加密推送；未启用或保险库锁定时零后台唤醒，在纯核心构建（`--no-default-features`）下自动隐藏。
- **共享团队保险库 Ed25519 签名校验、密钥吊销与防篡改审计日志（`pawsh.cloud_sync`）**：采用仅存于系统钥匙串的每成员纯 Rust `ring` Ed25519 密钥对每次团队推送进行签名，并引入单调纪元哈希链式 `SignedMemberManifest` 在拉取解密前执行密码学角色校验（彻底拦截只读成员伪造推送、载荷篡改、已吊销密钥、越权提权与清单回滚攻击）；支持自助轮换签名密钥、管理员吊销密钥并提示轮换共享加密口令，以及可搜索的防篡改哈希链团队审计日志面板。
- **插件侧边栏左右停靠位置可配置（`pawsh-config`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh-app`）**：新增全局插件侧边栏/抽屉左右停靠能力（覆盖 SSH 主机、容器、标签页、命令历史、操作手册、代码片段、SFTP、AI 助手及后续侧边栏插件），持久化于 `ui.plugin_panel_docks`，支持面板顶部一键左右切换、**偏好设置 → 工作区与窗口 → 侧边栏位置（左侧 / 右侧）** 分段切换器、命令面板快捷移动以及准确的毛玻璃背景与窗口拖拽区域同步。
- **命令历史侧边栏插件（`pawsh.history`）**：新增可热启停的内置命令历史侧边栏（`⌘⌥H` / `Ctrl+Alt+H`），基于 Layer-0 `HistoryService` 同时支持本地与远程会话，提供本地/远程/当前主机/当前目录/失败命令与时间范围筛选、实时模糊搜索、安全插入终端、经环境隔离守卫校验的一键执行、一键左右停靠，以及有界异步远程 SSH Shell 历史导入（支持 `zsh`/`bash`/`fish`，2 MiB 上限与 10 秒超时、强制 P1.5 敏感信息脱敏与幂等去重）。
- **智能补全 — 外部 Fig/withfig JSON 补全规范加载（`pawsh.intellisense`）**：支持在后台线程从 `<config>/completions/` 有界加载外部 Fig/withfig `.json` 补全规范（上限 1,000 个文件、单文件 1 MiB、最大嵌套深度 16），完整解析别名、递归子命令、`isRequired`/`isRepeatable`/`exclusiveOn`/`dependsOn` 选项、静态建议与安全内置模板（`filepaths`/`folders`/`history`/`help`），并严格拦截不可信的 `generators.script` 任意脚本执行；内置 Rust 规范始终优先于外部 JSON 规范。
- **智能补全 — SHA-256 校验社区规范包与设置界面（`pawsh.intellisense`）**：在**偏好设置 → 智能补全**新增可选社区规范包下载/更新/取消/移除流程、可配置清单地址、解压前强制 SHA-256 摘要校验、防 Zip 炸弹与严格仅限 `.json` 路径净化、原子安装至 `<config>/completions/community/`，以及**重载规范**、**打开补全目录**与错误状态展示。
- **通知系统 2.0 — 终端静默与后台活动提醒（`pawsh.notifications`）**：新增按会话开启的**静默提醒**（可配置 `10–3600` 秒阈值，默认 `30` 秒；有新输出时自动重置，每次静默仅触发一次桌面通知、应用内浮层与标签角标，未监控时零后台空转唤醒）和**后台活动提醒**（支持按标签页或全局监控非聚焦标签页的新输出，内置 `5–300` 秒防抖冷却，切回标签页后自动清除），并提供双语命令面板快捷指令与状态栏指示器。
- **通知系统 2.0 — 基于系统钥匙串的远程推送渠道（`pawsh.notifications`）**：新增纯 Rust 异步远程推送（`reqwest` + `rustls` + `ring`，10 秒超时、严格禁止 3xx 重定向、有界响应读取与单渠道限流），完整支持 **ntfy**、**通用 Webhook**、**Slack** 与 **Telegram**；所有令牌、Slack Webhook 地址与 Telegram Bot Token 均仅加密存储于操作系统钥匙串（内存 `Zeroizing` 擦除），所有外发内容在发送前均经 P1.5 `SecretRedactor` 强制脱敏，支持按命令完成、触发器匹配、静默提醒、活动提醒独立开关路由，并为每个渠道提供带明确成功/失败反馈的**发送测试推送**按钮。
- **命令片段 2.0 — YAML/JSON 导入导出、枚举选项变量与 SSH 主机组批量执行（`pawsh.snippets`）**：新增纯 Rust YAML/JSON 导入导出（严格 4 MiB 上限、非阻塞原生文件选择器、冲突预览及跳过/覆盖/重命名策略）、枚举选择变量语法（`{{env|choice:dev,staging,prod}}`，支持键盘导航的分段控件/下拉选择器并完全兼容原有变量语法），以及通过 `ServiceRegistry` 解耦发现的 **SSH 主机组批量执行**（强制预检确认弹窗、命令风险分级与 PROD/STAGING 防误操作校验、复用在线 SSH 会话或有界并发临时执行、超时与取消、P1.5 敏感信息脱敏，及可搜索的结果汇总面板，支持复制、重试失败主机与导出 Markdown/JSON 报告）。
- **输出触发器 2.0 — 确认门控脚本、钥匙串 Webhook、行内高亮与捕获输出面板（`pawsh.triggers`、`pawsh-plugin-api`）**：新增四类触发动作：沙箱化**运行脚本/命令**（每次触发前展示带倒计时与取消的显式确认横幅，直接传参绝不拼入 Shell，仅通过 `PAWSH_TRIGGER_*` 环境变量传递匹配与捕获组，支持 `kill_on_drop` 与超时上限）、纯 Rust 异步**发送 Webhook**（`reqwest` + `rustls` + `ring`，10 秒超时、禁止重定向、默认 P1.5 脱敏、认证密钥仅存系统钥匙串、防抖与并发限流）、无锁终端**行内文本高亮**（在全部 4 款高对比度主题下保证 WCAG AAA 可读性，热禁用即时清除），以及类 iTerm2 的**捕获输出面板**（`Cmd+Alt+O` / `Ctrl+Alt+O`，支持搜索/会话筛选、点击跳转至终端回滚行、复制单行/全部与清空）。
- **命名启动配置、`pawsh cli launch` 与系统快捷菜单集成（`pawsh-config`、`pawsh-app`、`pawsh.quick_launch`、`pawsh.tabs`）**：新增可复用的命名启动配置（`launch_configs.toml`），支持多标签页与递归分屏布局、按窗格配置工作目录、本地配置文件、环境变量、启动命令（自动接入危险命令保护拦截器）与 SSH 主机目标；新增**将当前布局保存为启动配置…**与**管理启动配置与项目工作区…**弹窗，集成至命令面板、`+ ▾` 快捷弹出菜单与标签页侧边栏，新增经本地认证 IPC 调度的 **`pawsh cli launch <name>`**（支持 `--list`、`--repo`、`--json`），并实时发布至 **Windows 任务栏跳转列表 / macOS 停靠栏菜单 / Linux `.desktop` 快捷操作**（严格防参数与命令注入转义）。
- **仓库级 `.pawsh/workspace.toml` 与 SHA-256 绑定项目工作区信任（`pawsh-config`、`pawsh-app`）**：新增非阻塞仓库级 `.pawsh/workspace.toml` 自动探测（严格 256 KiB 体积上限与符号链接越界拦截），配合 `0o600` 权限持久化的 SHA-256 信任注册表（`workspace_trust.json`）及类 VS Code 双语**项目工作区信任弹窗**，执行前清晰预览全部标签页、SSH 目标、经 P1.5 脱敏的环境变量与启动命令，支持**信任并打开**、**受限打开（跳过命令与环境变量）**、随时撤销信任，以及 `.pawsh/workspace.toml` 被修改后自动重新提示确认。
- **共享参数化模板引擎（`pawsh-core`）**：抽离并增强纯 Rust 模板引擎（`pawsh_core::template`），完整支持 `{{var|prompt|default}}`、`{{var:default}}`、枚举选择变量（`{{env|choice:dev,staging,prod}}`，支持可选提示语与默认值）、`\{{` 字面量转义，以及内置会话上下文变量（`{{host}}`、`{{user}}`、`{{cwd}}`、`{{session}}`、`{{date}}`、`{{time}}`）。
- **交互式工作流与操作手册插件（`pawsh.runbooks`、`pawsh-plugin-api`）**：新增可热开关的内置操作手册抽屉（`⌘⌥J` / `Ctrl+Alt+J`）与新建/编辑手册弹窗，支持原生 Markdown（`.md` YAML Frontmatter + 有序 `## Step` 代码块）无损导入/导出、纯 Rust Warp 工作流 YAML（`.yaml`/`.yml`，支持单文档与多文档）导入、实时参数化命令预览、带冲突策略（重命名/跳过/覆盖）的非阻塞原子持久化、面向云同步解耦的 `RunbooksSyncProvider` / `SyncContributor`（`scope: "runbooks"`）、防误执行的单行化安全**插入**，以及强制经过 `pawsh.env_isolation` PROD/STAGING 危险命令守卫的逐步骤**运行**（`HostAction::ExecuteGuardedCommand`）。

## [1.11.0] - 2026-12-27

### 亮点

全面交付第四阶段**远程工作流升级**，以纯 Rust 覆盖 SSH、SFTP、串口、容器、RDP 与 VNC 六大场景：新增终端带内 **ZMODEM 与 `trzsz` 文件传输**（支持 `ZRPOS` 断点续传、递归目录、拖放上传以及串口 XMODEM/XMODEM-1K/YMODEM）；发布 **SFTP 2.0**，带来可配置并发传输、速率/ETA 估算、断线自动续传、带预演预览表的单向/双向文件夹比对与同步、服务端压缩/解压/符号链接/`chown`/`copy-data`、语义化文件图标与持久化传输历史；新增面向 RDP、VNC 及常用数据库端口的**通过 SSH 主机连接**临时隧道与快捷模板；补齐 **OpenSSH 配置指令**、`Match exec`/`localnetwork`/`tagged` 求值与按主机开启的**旧设备弱加密兼容模式**；升级 SSH 认证体系，带来**macOS/Linux 原生纯 Rust FIDO2 CTAP2 HID**、**钥匙串托管 RFC 6238 TOTP 自动填充**与**运行时动态加载 GSSAPI/Kerberos**；并完善远程体验：SSH 实时延迟徽章与多级嵌套主机文件夹、容器全生命周期管理/详情/实时监控/托管 `kubectl port-forward`、RDP 沙箱驱动器重定向（`rdpdr`）/本地音频（`rdpsnd`）/纯 Rust RD Gateway/多显示器布局，以及 VNC Apple ARD 与 MS-Logon II 认证。

### 新增

- **SSH 实时延迟徽章与多级嵌套主机文件夹（`pawsh.ssh`）**：新增零空闲唤醒周期性 `session.ping()` 延迟测速（可在**偏好设置 → SSH** 配置间隔，断开或禁用时自动暂停），在标签页、状态栏与 SSH 侧边栏显示适配全部 4 款高对比度主题的语义色彩延迟徽章（`< 80 ms` 绿色、`80–200 ms` 琥珀色、`> 200 ms` 红色）；无缝兼容迁移原有单层 `group` 为斜杠分隔的多级嵌套文件夹树（如 `Prod/EU/DB`），支持侧边栏拖拽移动与键盘无障碍**移动到文件夹…**弹窗。
- **容器生命周期控制、详情查看、实时监控与端口转发（`pawsh.containers`）**：新增非阻塞后台容器 Start/Stop/Restart 与带二次确认弹窗的 Remove / `kubectl delete pod` 操作（支持本地及远程 SSH 上的 Docker、Podman、nerdctl 与 Kubernetes）、经校验的已发布端口解析与一键复制/浏览器打开、托管式 `kubectl port-forward` 隧道（启动超时、`kill_on_drop` 与热禁用确定性清理）、2 MiB 流式上限的可搜索 JSON **详情**弹窗，以及仅在打开时按需轮询、关闭即中止的**实时监控**面板。
- **RDP 沙箱驱动器重定向、本地音频、RD 网关与多显示器布局（`pawsh.rdp`）**：新增纯 Rust `rdpdr` 驱动器重定向（`O_NOFOLLOW` 文件描述符固定与规范化路径沙箱，拦截 `../` 与 TOCTOU 符号链接越界，支持只读开关）、`rdpsnd` 本地 PCM 音频通道解码（支持**本地播放**与实时静音开关，无 C 工具链依赖）、纯 Rust `rustls` HTTPS RD Gateway 隧道（凭据仅存系统钥匙串并自动清零，鉴权/TLS 错误立即终止避免 AD 锁定重试），以及遵循 `8192×4320` 上限与共享边校验的多显示器布局配置（`CS_MONITOR` 与 MS-RDPEDISP 动态更新）。
- **VNC Apple ARD 与 UltraVNC MS-Logon II 身份验证（`pawsh.vnc`）**：新增纯 Rust Apple ARD（RFB 安全类型 `30`，Diffie-Hellman + MD5 + AES-128-ECB，严格限制模数长度防 DoS）与 UltraVNC MS-Logon II（RFB 安全类型 `113`，64 位 Diffie-Hellman + DES-CBC）认证，全程自动清零凭据内存，同时完整保留 VeNCrypt TLS 优先策略与非加密链路上的明文认证二次确认拦截。
- **macOS 与 Linux 原生纯 Rust FIDO2 硬件安全密钥支持（`pawsh-ssh`、`pawsh.ssh`）**：新增零 C/CMake/`libhidapi` 构建依赖的纯 Rust CTAP2 HID 协议栈（CTAPHID 分包与重组、规范 CBOR、`GetInfo`、基于 ECDH P-256 + AES-256-CBC + HMAC-SHA-256 的 `ClientPin` v1/v2，以及面向 `sk-ed25519`/`sk-ecdsa` 的 `GetAssertion`），直接对接 Linux `/dev/hidraw*` 与 macOS `IOKit.framework` `IOHIDManager`，并集成双语实时触碰提示（`UPNEEDED`）、内存清零的 FIDO2 PIN 输入及 `CTAPHID_CANCEL` 取消流程。
- **按主机系统钥匙串托管 TOTP (RFC 6238) 与键盘交互自动填充（`pawsh-ssh`、`pawsh.ssh`）**：新增纯 Rust RFC 6238 TOTP 生成器（支持 `SHA1`/`SHA256`/`SHA512`、6/8 位及自定义周期），密钥仅安全存储于系统钥匙串（绝不写入 `config.toml` 或主机配置），主机编辑器支持粘贴 `otpauth://` URI 自动解析，支持按正则自动填充 SSH 键盘交互 MFA 验证码（带单次防循环保护），并提供关闭后零空闲唤醒的实时验证码与倒计时复制弹窗。
- **动态加载系统库实现 GSSAPI / Kerberos 认证（`pawsh-ssh`、`pawsh.ssh`）**：通过运行时动态加载系统 Kerberos 库（macOS `GSS.framework`、Linux `libgssapi_krb5.so.2`、Windows `Secur32.dll` SSPI，零 C 编译期依赖）接入 `russh` 的 RFC 4462 `gssapi-with-mic` 认证流程，具备有界 KDC 超时、RFC 2744 状态位掩码与缺少系统库或 Kerberos 票据时的自动回退。
- **终端带内 ZMODEM 与 trzsz 文件传输（`pawsh-term`、`pawsh-app`）**：新增纯 Rust、零额外外部依赖的 ZMODEM（`rz`/`sz`）与 `trzsz`（`trz`/`tsz`）传输引擎，在本地 PTY 与 SSH 会话中自动检测协议魔数并无损接管/恢复终端输出流。支持 CRC-16/CRC-32 校验、`ZRPOS` 断点续传、带 zlib 压缩与 MD5 校验的递归目录上传/下载、面向空闲非备用屏提示符的后台异步拖放上传、路径穿越/压缩炸弹/异常帧上限防护、非阻塞系统原生文件/保存对话框、面向模糊测试的独立解码入口，以及带实时速度、预计剩余时间与一键中止（`ZCAN` / `#FAIL:`）的双语 Z5 传输进度弹窗。
- **串口 XMODEM / XMODEM-1K / YMODEM 文件传输（`pawsh.serial`）**：在 `pawsh.serial` 中新增纯 Rust 实现的 XMODEM（校验和与 CRC-16，支持自动回退 `NAK` 校验和）、XMODEM-1K（1024 字节 `STX`）与 YMODEM（多文件批量 Block 0）收发协议，支持后台非阻塞串口流接管、`[CAN, CAN]` 中止、文件名安全校验及串口底部工具栏的双语实时进度与取消控制。
- **OpenSSH 配置指令完整支持与 `Match` 条件块求值（`pawsh-ssh`）**：补齐 `StrictHostKeyChecking`（`yes`/`accept-new`/`no`/`ask`，始终无条件拒绝 `@revoked` 吊销密钥）、`UserKnownHostsFile`/`GlobalKnownHostsFile`（多文件、`none` 与 `~`/`%` 展开）、`HostKeyAlias`、交互提示感知的 `ConnectTimeout`（含 `ProxyJump` `direct-tcpip`）、`ConnectionAttempts`、`RemoteCommand` + `RequestTTY`、带超时的 `AddKeysToAgent`、`ServerAliveInterval`/`ServerAliveCountMax`、`ForwardX11Timeout`、`Tag` 以及支持 `+`/`-`/`^` 语法的算法列表（`Ciphers`、`KexAlgorithms`、`HostKeyAlgorithms`、`MACs`、`PubkeyAcceptedAlgorithms`/`PubkeyAcceptedKeyTypes`）的首匹配优先解析与运行时接入；新增 `Match exec`（默认关闭防不可信配置风险，支持显式启用、3 秒超时、`kill_on_drop` 与 CVE-2023-51385 令牌校验）、`Match localnetwork`（纯 Rust 本机网卡枚举 + IPv4/IPv6 CIDR 与 `!` 取反）及 `Match tagged` 求值。
- **按主机开启的旧设备弱加密兼容模式（`pawsh-ssh`、`pawsh.ssh`）**：默认配置严格禁用弱 SHA-1 与 AES-CBC 算法；在 SSH 主机编辑器中新增按主机生效的**旧设备兼容模式**开关（`legacy_compatibility`，默认关闭），用于连接老旧路由器、交换机及嵌入式设备，并在侧边栏、标签页、状态栏与活跃会话顶部展示高对比度适配的双语「弱加密兼容」安全警示徽章与横幅。
- **SFTP 2.0 并发传输、剩余时间估算与断线自动续传（`pawsh-ssh`、`pawsh.sftp`）**：传输调度升级为可配置并发队列（**偏好设置 → SFTP** 中支持 `1–8` 并发，默认 `3`），提供实时滑动速率、单文件与总队列进度/ETA，并在临时断线或部分失败后自动校验偏移量续传（服务端不支持偏移寻址时安全回退为全量传输）。
- **SFTP 文件夹比对与单向/双向同步（`pawsh-ssh`、`pawsh.sftp`）**：新增非阻塞本地与远端目录递归比对，支持按大小/修改时间或可选 SHA-256 哈希（优先 `check-file-name`/`check-file-handle` 扩展，回退 SSH `sha256sum`），执行前强制展示预演预览表，支持逐项勾选、空目录创建与显式冲突裁决。
- **SFTP 服务端文件操作、文件类型图标与持久化传输历史（`pawsh-ssh`、`pawsh.sftp`）**：新增严格 POSIX 转义的服务端 `tar.gz`/`zip` 打包与解压、创建符号链接（`SSH_FXP_SYMLINK`）、修改属主（`chown`）、服务端复制（优先 `copy-data` 扩展，回退转义 `cp -RP`），为文件浏览器补齐语义化文件类型图标，并新增后台串行持久化、支持重试与清空的传输历史。
- **RDP 与 VNC 支持「通过 SSH 主机连接」（`pawsh-plugin-api`、`pawsh.ssh`、`pawsh.rdp`、`pawsh.vnc`）**：在 `pawsh-plugin-api` 中新增解耦的 `SshJumpTunnelProvider` 服务（由 `pawsh.ssh` 实现），并在 RDP / VNC 连接弹窗中新增**通过 SSH 主机连接**选择器（`RdpProfile` / `VncProfile` 向后兼容新增 `via_ssh_host_id`）。连接时自动建立仅监听回环地址的临时 `-L` 端口转发（`127.0.0.1:<ephemeral>`，优先复用已有 SSH 会话或支持完整 `ProxyJump` 拨号），TLS/TOFU 证书校验保持使用逻辑远程主机名，实时展示 `via <ssh-host> -> 127.0.0.1:<port>` 状态徽章，并在断开、取消、出错或热禁用 SSH 插件时确定性释放隧道。
- **SSH 隧道快捷数据库端口转发模板（`pawsh.ssh_tunnels`、`pawsh.ssh`）**：在 SSH 隧道页面及命令面板新增 **PostgreSQL (5432)**、**MySQL (3306)**、**Redis (6379)**、**MongoDB (27017)** 及可编辑**自定义端口**一键临时转发模板，支持通过任意已保存 SSH 主机（含 `ProxyJump`）启动后自动复制 `127.0.0.1:<port>` 到剪贴板，并提供双语提示、启动中取消、再次复制与一键停止控制。

## [1.10.0] - 2026-12-27

### 亮点

全面交付第三阶段 **AI 助手 2.0**，覆盖全部 5 家 BYOK 模型服务商（OpenAI、Anthropic、Gemini、OpenAI 兼容接口、Ollama）：升级**纯 Rust 实时 SSE/NDJSON 流式传输**，支持停止/Esc 即时中断与可折叠 `<think>` 思考过程；推出**多轮对话模式**，内置按会话/工作区隔离且支持云同步保险库加密的本地持久化、5 类 P1.5 脱敏终端上下文标签与流式安全 Markdown 代码块；新增**按服务商可配置的 `max_tokens`/`temperature`**、异步**获取模型列表**选择器、RFC 9110 **`Retry-After` 429/5xx 指数退避**与 **Token 用量及预估美元费用统计**；推出**逐步骤人工审批的 AI Agent 模式**、纯 Rust **MCP 客户端**（stdio 与 Streamable HTTP）、默认关闭并由超时默认拒绝弹窗保护的 **`pawsh mcp` 本地 IPC 服务器**以及 `0o600` 滚动 JSONL 审计日志；并通过 **123 项**专项测试全面加固 AI 插件，同时附带标题栏按钮显隐配置、中键右键菜单与终端/协议体验修复。

### 新增

- **逐步骤审批式 AI Agent 模式与审计日志（`pawsh.ai`）**：为 AI 浮层与命令面板新增 `Agent` 代理模式（`pawsh.ai.agent`），支持结构化多步提议（`RunCommand`、`ReadFile`、`McpTool`、`Complete`），每一步均强制要求用户显式审批（绝不自动执行）；集成四级风险分级与 `PROD`/`STAGING` 勾选+口令双重确认（确认前锁定填入终端按钮）、防符号链接（`O_NOFOLLOW`）且上限 64 KiB 带二进制保护与 P1.5 脱敏的文件读取、进程退出后有界可取消管道排空、遇失败/拒绝/取消/步数上限/热停用立即中止，以及线程串行化、`0o600` 权限、按大小轮转的 JSONL 审计日志（`ai-agent-audit.jsonl`）。
- **纯 Rust MCP 客户端——Stdio 与 Streamable HTTP（`pawsh.ai`）**：新增 JSON-RPC 2.0 MCP 客户端，支持本地 stdio 子进程（`kill_on_drop`、4 MiB 帧上限与超时控制）和远程 Streamable HTTP（`application/json` 与流式 `text/event-stream` SSE、`Mcp-Session-Id`、严格拒绝重定向、仅存系统钥匙串并自动清零的认证令牌），并在「偏好设置 → AI → MCP 服务器」提供服务增删改查、异步工具探测与逐工具 `Ask`/`Deny` 策略控制。
- **可选内置 Pawsh MCP 服务器（`pawsh-app`）**：新增默认关闭的本地 IPC 桥接 stdio MCP 服务器（`pawsh mcp`，在「偏好设置 → 工作区与窗口 → MCP 服务器」按需开启），暴露 `list_sessions`、整段 P1.5 脱敏后的 `read_scrollback` 与 `send_text` 三个工具；每次外部调用均弹出带目标会话固定、嵌入式换行高危告警与超时默认拒绝的双语应用内审批弹窗。
- **AI 多轮对话模式（`pawsh.ai`）**：在 AI 助手抽屉/浮层模式切换与命令面板（`pawsh.ai.chat`）中新增多轮**对话**模式，支持跨全部 5 家 BYOK 服务商流式发送带窗口上限的历史对话（完整复用按服务商配置的 `max_tokens`/`temperature`、429/5xx `Retry-After` 指数退避与按实际发送模型归因的 Token/费用统计），支持停止/Esc 保留部分回复、按消息独立折叠 `<think>` 思考过程，以及发送前与落盘前的强制 P1.5 敏感信息脱敏与发送预览。
- **按会话/工作区持久化与保险库静态加密（`pawsh-plugin-api`、`pawsh.ai`、`pawsh.cloud_sync`）**：支持按终端**会话**或全局**工作区**隔离管理多轮对话（新建、行内重命名、二次确认删除），在后台线程以 `0o600` 权限原子写入本地；当云同步保险库已解锁时，通过解耦的 `ServiceRegistry` 密钥服务自动使用 `ring` AES-256-GCM + HKDF-SHA256 + AAD 静态加密历史记录，锁定或文件损坏时显式报错且绝不静默覆盖原文件。
- **可挂载终端上下文标签与流式安全 Markdown 代码块（`pawsh-plugin-api`、`pawsh-app`、`pawsh.ai`）**：新增 5 类经 P1.5 脱敏的交互式上下文标签（**选中文本**、**上条命令块**、**当前目录**、2 秒超时非阻塞异步 **Git 状态**、**近期错误**），以及纯 Rust 流式安全 Markdown 渲染器，所有代码块均提供安全**填入**（剥离 `<think>`、风险告警、遵循 `PROD`/`STAGING` 确认且绝不自动执行）与**复制**按钮。
- **AI 助手可配置输出上限与异步模型选择器（`pawsh.ai`）**：新增按服务商独立配置的 `max_tokens`（64–128,000，取代原有的 1024 硬编码限制）与 `temperature`（遵循 Anthropic 0.0–1.0 上限并为 OpenAI `o1`/`o3`/`o4` 推理模型自动省略 temperature），并在「偏好设置 → AI 助手」新增非阻塞的**获取模型列表**选择器（支持 OpenAI、Anthropic、Gemini `generateContent` 过滤、OpenAI 兼容接口与本地 Ollama，同时保留手动输入自定义模型 ID）。
- **AI 429/5xx 指数退避与 `Retry-After` 自动重试（`pawsh.ai`）**：为请求阶段新增可配置的自动重试策略，支持 HTTP 429/5xx（含 Anthropic 529）及临时断连重试，完整解析 RFC 9110 `Retry-After`（相对秒数与 HTTP-date，单次上限 60 秒）并配合带抖动的指数退避，流式卡片实时显示重试倒计时且点击停止/按 Esc/停用插件时立即中止等待。
- **AI Token 用量与预估费用统计（`pawsh.ai`）**：全面采集 5 家服务商流式与非流式响应中的输入、输出、推理及缓存命中 Token 数，在 AI 面板展示单条与本会话累计 Token 及预估美元费用徽章，并在「偏好设置 → AI 助手」提供可查看、添加、编辑与重置的模型价格表（本地 Ollama 默认 `$0.00`，未知模型优雅仅显示 Token 数）。
- **AI 助手实时流式输出、即时中断与可折叠思考过程（`pawsh.ai`）**：为全部 5 个 BYOK 模型服务商（OpenAI、Anthropic、Gemini、OpenAI 兼容接口、Ollama）升级纯 Rust SSE/NDJSON 增量流式传输，支持有界缓冲限额、UTF-8/CRLF 跨分片边界保护、空闲与总超时控制、可保留已生成内容的「停止」按钮（`Esc`）与热禁用即时中止，以及可折叠的思考过程区域（兼容结构化推理流与 `<think>` 标签，并严格从提取/填入的 Shell 命令中剔除思考内容）。
- **标题栏按钮显隐设置与鼠标中键上下文菜单（`pawsh-config`、`pawsh-ui`、`pawsh-app`）**：在「偏好设置 → 工作区与窗口」新增左右标题栏工具按钮的逐项显隐与重置选项，并为 `terminal.middle_click_action` 新增 `ContextMenu` 上下文菜单动作（#18）。

### 修复

- **AI 助手测试加固与边界缺陷修复（`pawsh.ai`）**：将 `pawsh-plugin-ai` 测试套件扩展至 123 项测试，全面覆盖全部 5 个供应商的流式解析（SSE/NDJSON、UTF-8 分片、`<think>` 分离与错误帧）、5 大 AI 流程的 P1.5 敏感信息脱敏、高危命令分类（`dd of=/dev/*`、分段作用域 base64 管道执行、拆分/长参数 `rm`、链式命令与 `PROD`/`STAGING` 双重确认）、加密对话持久化防篡改/防降级保护、人工审批驱动的 Agent 模式（`ReadFile`/`RunCommand`/`McpTool`/审计日志）及 Mock stdio / Streamable HTTP MCP 服务器；同步修复了 Anthropic 缓存输入 Token 合并覆盖、Gemini `promptFeedback.blockReason` 兜底、MCP JSON 转义导致敏感参数预览漏脱敏、按 `[A-Z0-9 ]*` 严格校验的截断 PEM 私钥正文防泄漏以及危险命令规则遗漏问题。
- **终端字形对齐、容器标签页复用与协议连接交互修复（`pawsh-components`、`pawsh-app`、`pawsh.containers`、`pawsh.rdp`、`pawsh.vnc`、`pawsh.telnet`、`pawsh.serial`、`pawsh.mosh`、`pawsh.ssh`、`pawsh.command_palette`）**：锁定 Tier 2 终端字形列边界并防止连字压缩网格；复用已打开的容器标签页并消除容器侧边栏刷新闪烁（#17）；修复多协议连接编辑/删除与快捷连接界面的按钮点击事件冒泡问题。

## [1.9.0] - 2026-12-27

### 亮点

全面升级第二阶段终端体验：新增 **OSC 133 提示符导航**、快捷选中/复制/受守卫保护的重运行命令操作与滚动条/缩略图状态刻度；推出面向 zsh、bash、fish、pwsh 与 nushell 的**零配置文件修改自动 Shell 集成**及按主机开启的 SSH 远程引导；支持**按本地配置与 SSH 主机独立外观覆盖**（内置实时迷你终端预览卡）与环境隔离自动主题着色；发布基于纯 Rust `redb` 的 **Pawsh 内置命令历史**、Fish 风格行内幽灵文本、双语 **Ctrl+R** 模糊搜索面板及可选加密云端历史同步；并补齐软换行跨行搜索、可选钥匙串加密滚动历史恢复、内置 `pawsh` terminfo 与可配置 `TERM`、SGR-Pixel 1016 像素鼠标、分屏窗格旋转、WCAG 最低对比度、Unicode 15.1 东亚模糊宽度、实验性双向文本重排以及模块化 Kitty 图形协议增强（`t=f`/`t=t`/`t=s`、`U=1` 占位符与基础动画）。

### 新增

- **软换行跨行搜索、内置 `pawsh` terminfo 与可配置 `TERM`、SGR-Pixel 鼠标（1016）及窗格旋转（`pawsh-core`、`pawsh-config`、`pawsh-term`、`pawsh-ssh`、`pawsh-app`、`pawsh.split_panes`、`pawsh.search`、`pawsh.minimap`、`pawsh.ssh`）**：搜索现可跨连续软换行逻辑行匹配并在终端画布与缩略图中精确高亮多行范围；内置 `pawsh` terminfo 定义与纯 Rust 编译安装器（自动前置 `TERMINFO_DIRS`），并在本地 PTY 与 SSH（含单主机 `term` 覆盖）中支持可配置 `terminal.term`；新增 DECSET 1016 SGR-Pixel 像素级鼠标模式，以及顺时针/逆时针旋转分屏窗格命令与无冲突快捷键。
- **可选静态加密滚动历史恢复、WCAG 最低对比度、自定义分词符、东亚模糊宽度与实验性双向文本（`pawsh-core`、`pawsh-config`、`pawsh-term`、`pawsh-app`）**：新增默认关闭的工作区滚动历史持久化（`workspace.persist_scrollback`、`scrollback_max_lines`、`encrypt_scrollback`），后台线程压缩并以私有权限原子写入各窗格历史、安全净化恢复 ANSI 流，可选通过系统钥匙串密钥以 `ring` AES-256-GCM 静态加密（支持批次缓存与敏感缓冲区清零）；「偏好设置 → 终端」新增 WCAG `terminal.minimum_contrast` 最低对比度保护（关闭 / `4.5 AA` / `7.0 AAA`）、自定义双击 `terminal.word_separators`、Unicode 15.1 `terminal.ambiguous_width`（窄/宽）以及默认关闭的实验性逐行 UAX #9 双向文本重排（`terminal.experimental_bidi`）。
- **模块化 Kitty 图形协议增强（`pawsh-term`、`pawsh-app`）**：将内联图形引擎拆分为模块化子模块，新增 `t=f` 本地文件、严格沙箱校验（`O_NOFOLLOW`）的 `t=t` 临时文件与页对齐有界 `t=s` POSIX 共享内存传输模式、面向 `tmux` 的 `U=1` Unicode 占位符（`U+10EEEE`）支持，以及受内存上限约束的 `a=f`/`a=a`/`a=c` 基础动画帧播放（暂停、隐藏、失焦或减少动态效果下零空闲唤醒）。
- **Pawsh 内置命令历史（`pawsh-core`、`pawsh-config`、`pawsh-term`、`pawsh-app`）**：新增纯 Rust 嵌入式 `redb` 命令历史存储（`history.redb`），支持 OSC 133 自动记录、首次启动后台幂等导入外部 Shell 历史（`zsh` 扩展/多行/元字符编码、`bash`、`fish`、PowerShell）、写入前强制 P1.5 敏感凭据脱敏、前导空格忽略、自定义正则排除规则以及可配置保留上限自动清理（默认 100,000 条）。
- **Fish 风格行内幽灵文本自动建议（`pawsh-core`、`pawsh-app`）**：基于前缀精确匹配、当前目录/主机加权与频率/近期度排序（自动跳过失败命令），在光标后渲染低干扰行内建议；支持 `Right`/`End` 接受整条、`Alt+Right` 逐词接受、备用屏幕应用自动禁用，并满足全部 4 套高对比度主题的 WCAG AA 可读性标准。
- **Ctrl+R 模糊历史面板与可选加密云端历史同步域（`pawsh-app`、`pawsh.intellisense`、`pawsh.cloud_sync`）**：新增中英双语 Ctrl+R 搜索浮层，支持当前目录/当前主机/仅失败/时间范围筛选、匹配高亮、完整元数据预览、`Enter` 安全插入（自动清理已有输入并保护多行粘贴）、`Alt+Enter` 经环境隔离危险命令守卫校验后执行、单条删除、清空历史二次确认与 `history.ctrl_r_mode` 模式切换；同时在 IntelliSense 中复用统一历史服务，并在云端同步中提供默认关闭的端到端加密 `history` 同步域（支持多机幂等去重合并）。
- **自动零配置修改 Shell 集成（`pawsh-config`、`pawsh-term`、`pawsh-app`、`pawsh.command_blocks`）**：新增 `terminal.shell_integration = "auto" | "manual" | "off"`（默认 `"auto"`），通过私有内容哈希运行时脚本与启动注入（`ZDOTDIR`、`--rcfile`、`XDG_DATA_DIRS`、`-NoExit -Command`、`-e`），自动为 **zsh**、**bash**、**fish**、**pwsh** 与 **nushell** 注入内置的 OSC 133（命令边界与退出码）、OSC 7（工作目录）及 OSC 1337（`SetUserVar`）集成，无需改写 `~/.zshrc`、`~/.bashrc`、`config.fish` 或 `$PROFILE`。同时在「偏好设置 → 终端」与命令面板（`core.remove_legacy_shell_integration`）提供可预览的旧版 rc 补丁安全清理工具，并保留 `manual` 手动模式。
- **可选的 SSH 远程 Shell 集成引导（`pawsh-ssh`、`pawsh.ssh`）**：在 SSH 主机配置中新增按主机开启的 `remote_shell_integration` 选项（关闭 / 内存注入 / 安装到 `~/.config/pawsh`），支持通过短行分块内存注入在远程 zsh/bash 会话中免落盘启用 OSC 133/7/1337 标记，或显式安装远程集成脚本，失败时以双语会话横幅清晰提示。
- **按终端配置与按 SSH 主机独立外观覆盖（含实时预览）（`pawsh-core`、`pawsh-config`、`pawsh-ssh`、`pawsh-ui`、`pawsh-app`、`pawsh.ssh`、`pawsh.themes`）**：本地终端配置（`[profile_appearances."<id>"]`）与 SSH 主机配置（`SshProfile.appearance`）现已支持按窗格独立覆盖配色主题、字体家族、字号、行高、光标样式与闪烁、窗格不透明度以及背景图片（支持 `~` 路径展开、填充模式与图片不透明度）。未覆盖字段会实时继承全局设置；不同标签页与分屏窗格可同时呈现各自外观，保存或重置为继承时已打开的窗格会即时生效。本地配置外观编辑弹窗（「偏好设置 → 终端」）与 SSH 主机编辑弹窗均内置可折叠外观配置区、嵌入式实时迷你终端预览卡与非阻塞图片选择器（完整版与核心版均可用）。
- **环境隔离自动切换主题与柔和背景着色（`pawsh.env_isolation`）**：在环境隔离插件中新增可选的按环境层级自动切换终端主题与柔和背景着色（支持强度调节与对比度保护），在高对比度主题下自动停用以保障 WCAG AAA 可读性，并在热停用插件时即时恢复原外观。
- **OSC 133 命令提示符导航与命令快捷操作（`pawsh-core`、`pawsh-term`、`pawsh-plugin-api`、`pawsh-app`、`pawsh.command_blocks`）**：新增核心命令 `core.prev_prompt`、`core.next_prompt`、`core.select_last_output`、`core.copy_last_output`、`core.copy_last_command` 与 `core.rerun_last_command`（完整版与核心版均可用，已注册到命令面板并配备无冲突默认快捷键：macOS 为 `Cmd+Up`/`Cmd+Down`/`Cmd+Alt+A`，Windows/Linux 为 `Ctrl+Alt+Up`/`Ctrl+Alt+Down`/`Ctrl+Alt+A`）。通过 `core.rerun_last_command` 或命令块浮层新增的「重新运行」按钮重新执行命令时，均会经过环境隔离命令拦截守卫（自动触发 PROD/STAGING 确认与拦截），并避免向全屏终端应用误注入。
- **滚动条与缩略图提示符标记刻度（`pawsh-app`、`pawsh.minimap`）**：在终端滚动条及缩略图插件中新增按退出状态着色的 OSC 133 提示符刻度标记（支持高对比度主题、增量缓存复用以及缩略图设置开关）。

## [1.8.1] - 2026-12-26

### 亮点

完成第一阶段全工作区安全性、可靠性、键盘输入与界面可读性加固：全面校验并替换 SSH X11 转发 Cookie 并强制执行 `ForwardX11Trusted` 与 `ForwardX11Timeout`，为 VNC 强制优先 TLS VeNCrypt 加密并拦截明文密码回退，通过共享 `SecretRedactor` 在发送 AI 请求前自动脱敏敏感凭据，引入 `config.toml` 原子备份与只读恢复模式防止配置静默丢失，新增 macOS Option 作为 Alt 与非美式键盘布局支持，解除 SFTP 并发锁瓶颈并补齐可配置请求超时与非阻塞文件 I/O，系统治理录制器、SSH、RDP、云同步与终端 Worker 的静默失败，完成动效感知视觉响铃接入与全部 80 项配置字段审计，并修复标签及分段控件在全部 14 套浅色、深色与 WCAG AAA 高对比度主题下的悬停文字可读性问题。

### 新增

- **动效感知视觉响铃与无效配置项审计（`pawsh-config`、`pawsh-app`）**：完整接入 `terminal.visual_bell`，在对应终端窗格收到 `BEL` 时呈现无回流、窗格隔离的边缘高亮提示（常规模式采用受 `MotionPolicy` 驱动的单调缓出脉冲并在结束后彻底停止零空转重绘；减弱动态效果 / `Off` 预设下切换为固定时长静态无闪烁边框；在全部 4 套高对比度主题下采用无文本遮罩的 WCAG AAA 边框保持文字对比度；完整适配 `ui_rem`、`DensityMetrics` 与 `--no-default-features` 核心模式）；在「偏好设置 → 终端 → 终端响铃」新增中英双语开关与搜索索引，并完成全部 80 个 `AppConfig` 字段审计确认无遗留无效配置项。
- **macOS Option 作为 Alt 与非美式键盘布局支持（`pawsh-config`、`pawsh-app`）**：新增 `terminal.option_as_alt` 配置（`none` / `left` / `right` / `both`，默认 `none`），在保留德语（QWERTZ）、法语（AZERTY）、瑞典/北欧及日语（JIS）键盘的 `@`、`€`、`{`、`}`、`[`、`]`、`\`、`|`、`~` 符号组合与死键输入的同时，支持按硬件左/右 Option 发送 Meta/Alt 转义序列；移除移位可打印按键的美式 QWERTY 布局假设并保持 Kitty 键盘协议编码精确无误；新增「偏好设置 → 终端 → 键盘」控件与命令面板快速切换项。
- **AI 助手敏感信息自动脱敏（`pawsh-core`、`pawsh.ai`、`pawsh.recorder`）**：将 `SecretRedactor` 抽取至 `pawsh-core` 并与会话录制插件共享，在发送任何 AI 请求前自动脱敏 AWS 密钥、JWT、密码/令牌（命令行/JSON/YAML）、PEM 私钥、GitHub/GitLab/Slack/API 密钥、HTTP 认证头及数据库连接凭据；AI 面板新增实时脱敏计数徽标与可折叠的「预览即将发送的内容」检查区，并在 AI 偏好设置中支持持久化配置黑名单/白名单正则表达式。

### 修复

- **标签与分段控件悬停文字可读性修复（`pawsh-components`、`pawsh-ui`、`pawsh-app`、`pawsh.tabs`）**：修复了 `SegmentedControl` 及 OOBE/标题栏中同类半透明色值覆盖问题（误用 `Hsla::alpha` 替换而非按比例缩放透明度），避免深色主题下悬停未选中项变为纯白底色（白底白字）或浅色主题下变为深炭黑底色（黑底黑字）导致如「偏好设置 → 动效 → 实时交互预览」文字难以辨认；在 `SegmentedControl`、`SegmentedOption`、`TabPill`、`NavRailItem` 及侧边栏标签列表中统一落实对比度校验（标准深浅色主题 `>= 4.5:1`，全部 4 套高对比度主题 `>= 7.0:1` WCAG AAA），并补充按压反馈与低配/关闭动效模式下的零帧悬停样式。
- **消除录制器、SSH、RDP、云同步与终端 Worker 静默失败（`pawsh-term`、`pawsh-ssh`、`pawsh.recorder`、`pawsh.ssh`、`pawsh.rdp`、`pawsh.cloud_sync`）**：全面治理五大子系统的静默吞错问题并补齐资源边界保护：会话录制与自动日志发生写入/刷盘 I/O 错误时安全停止录制，并展示中英双语错误浮窗提示与红色 `录制错误`/`日志错误` 状态栏徽标；SSH 交互通道请求（Agent 转发、X11、环境变量、PTY 与 Shell）统一启用 `want_reply=true`，将服务端对显式请求的拒绝与系统钥匙串保存失败以可关闭的双语终端顶部横幅及提示呈现；SSH 与 RDP 交互弹窗（含将 RDP TOFU 证书确认从阻塞 `std::sync::mpsc::recv` 迁移至异步 `tokio::sync::oneshot` 与指纹固定重连）全面支持超时与取消自动清理；云同步严格校验 WebDAV `MKCOL` 响应状态（接受 `201`/`405`，上报 `401`/`403`/`409`/`5xx` 错误），并拒绝损坏的配置、历史与远端同步信封，防止静默回退默认值或覆盖用户数据；终端 Worker 命令通道改为有界通道并支持非阻塞 16 KiB 分片背压与严格 FIFO 顺序，避免超大粘贴阻塞 UI 线程或导致内存无界增长。
- **SFTP 并发解耦、单请求超时与非阻塞本地文件 I/O（`pawsh-ssh`、`pawsh.sftp`）**：移除了外层 `Mutex<SftpClient>` 串行瓶颈并全面改为共享 `Arc<SftpClient>` 多路复用（支持 `&self` 通道重连，且不在网络 I/O 或文件冲突弹窗期间持有任何锁），确保大文件上传下载进行时仍可流畅浏览远程目录与查询文件属性；新增可配置的单请求 SFTP 超时（`SftpError::Timeout`，默认 30 秒，可在新增的双语「偏好设置 → SFTP」标签页中在 5–300 秒内调整并即时生效至活动连接，超时后自动清理待处理请求表避免内存泄漏）；同时将 SFTP 插件中的同步 `std::fs` 调用全部迁移至 `tokio::fs` 或 `spawn_blocking`。
- **配置文件防丢失与只读恢复模式（`pawsh-config`、`pawsh-app`）**：当 `config.toml` 在启动或热重载时解析失败，Pawsh 不再静默覆盖原文件，而是原子备份至 `config.toml.broken-<UTC>`（自动保留最近 5 份备份）、在热重载失败时保持最后一次有效配置并进入只读恢复模式以阻止自动保存覆写；工作台顶部显示持久双语恢复提示横幅，展示 TOML 错误行号与列号及备份文件名，并提供非阻塞的「打开文件」「重新加载」和「恢复默认」操作。
- **SSH X11 转发 Cookie 校验、替换与超时强制执行（`pawsh-ssh`）**：在连接本地 X11 显示服务前先对每条入站 X11 转发通道的首个连接建立包进行大小端（`'B'`/`'l'`）解析，强制执行字段长度上限与读取超时，并通过常量时间比对校验 `MIT-MAGIC-COOKIE-1` 伪造 Cookie，拒绝非法或失配通道。新增纯 Rust 二进制 `.Xauthority` 解析器与带超时的 `xauth list` 回退机制以替换为本地真实 Cookie（全程对敏感缓冲区清零并保持 4 字节对齐填充）；按 `ForwardX11Trusted` 在非信任模式下通过独立临时目录调用 `xauth generate ... untrusted timeout <N>` 生成受限 Cookie（失败时记录警告并回退）；完整支持并强制执行 `ForwardX11Timeout` 过期策略（非信任默认 20 分钟，`0` 禁用）及 `~/.ssh/config` 解析。
- **VNC 优先使用 TLS VeNCrypt 并拦截明文密码回退（`pawsh.vnc`）**：在 `Auto` 安全模式下严格优先协商加密的 VeNCrypt TLS 子类型（`X509Vnc`/`X509Plain`/`X509None` 优先于 `TLSVnc`/`TLSPlain`/`TLSNone`），新增单主机配置级「允许不安全的身份验证」开关（默认关闭，兼容旧版配置），并在服务器仅提供未加密的 `VncAuth` 或 `VeNCrypt Plain` 时于发送任何凭据前弹出带超时的双语风险确认弹窗。

## [1.8.0] - 2026-12-26

### 亮点

全面引入**标准 / 紧凑界面风格（UI Density）**设计系统，新增跨平台**系统高对比度**自动感知与 4 套 **WCAG AAA 高对比度**内置主题，针对亚克力背景模糊、增量小地图采样、动效控制器与遥测防抖进行深度 GPU/VRAM/CPU 性能优化，并完成大规模架构模块化拆分与共享基础设施去重（净精简约 2 万行代码）。

### 新增

- **标准 / 紧凑界面风格（`pawsh-config`、`pawsh-components`、`pawsh-ui`、`pawsh-app` 及各内置插件）**：在「偏好设置 → 工作区与窗口 → 界面缩放与风格」中新增 `UiDensity`（标准 / 紧凑）切换及命令面板快捷命令（切换紧凑界面风格、切换为标准界面风格、切换为紧凑界面风格），跨窗口实时同步；底层基于预计算的 `const DensityMetrics` 间距表（`pawsh-components/src/density.rs`）与 `UiScale`（`pawsh-components/src/scale.rs`）正交组合，统一覆盖顶栏、标签栏、状态栏、侧边栏、设置弹窗、抽屉、浮层与全部插件界面。
- **跨平台系统高对比度感知与 4 套 WCAG AAA 高对比度主题（`pawsh-core`、`pawsh-ui`、`pawsh-app`、`pawsh.themes`、`pawsh.window_effects`）**：新增事件驱动的系统高对比度监测（`crates/pawsh-ui/src/system_high_contrast.rs`：Windows 基于 `SPI_GETHIGHCONTRAST` + `GetSysColor` + Win32/注册表零空转监听；macOS 基于 AppKit `accessibilityDisplayShouldIncreaseContrast`；Linux 支持 XDG Desktop Portal、GNOME `gsettings` 与 KDE `kdeglobals`）。新增 4 套 WCAG AAA 内置高对比度主题（`High Contrast Dark`、`High Contrast Light`、`High Contrast Amber`、`High Contrast Desert`，内置主题增至 14 套），提供「自动应用系统高对比度主题」选项与命令（`pawsh.themes.toggle_auto_high_contrast`）、「高对比」筛选标签、OOBE 高对比度自动预选，并在高对比度模式下自动禁用毛玻璃模糊与系统强调色覆写。
- **核心共享基础设施、表单封装与 Criterion 基准测试（`pawsh-core`、`pawsh-plugin-api`、`pawsh-components`、`pawsh-motion`、`pawsh-ui`）**：在 `pawsh-core` 中统一收敛原子文件写入（Windows 升级为 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`）与 `~` 路径展开（`pawsh_core::fs`）、字节/速率/时长/UTF-8 截断格式化（`pawsh_core::fmt`）、十六进制转储与 Hex Send 解析（`pawsh_core::hex_dump`）、安全数值钳制（`pawsh_core::num`）、UTC 日历时间戳（`pawsh_core::time`）及单遍分屏树变更回传（`resize_pane_with_path`、`equalize_with_changes`）；新增 `PluginActions` 工厂、通用表单封装 `FormField`/`FormKeyDispatch` 以及 `acrylic_bench`、`motion_bench`、`theme_bench` 性能基准。

### 变更

- **亚克力分级渲染、增量小地图与遥测空转抑制（`Cargo.toml`、`pawsh-components`、`pawsh-motion`、`pawsh-term`、`pawsh-app`、`pawsh.telemetry`、`pawsh.minimap`）**：新增 `BackdropQualityTier`（`Full` / `BalancedLite` / `Flat`），将磨砂微颗粒纹理缩减至 `256×256`（显存占用降低约 43 倍至 256 KiB），采用 4 倍降采样背景模糊（上限 `320×200`）、150ms 节流与缩放冷却、忽略光标闪烁的 `content_fingerprint`、硬件 `sqrt` sRGB 转换与零内阴影卡片绘制，并将 `pawsh-components` 纳入发布模式 `opt-level = 3` 热路径；小地图升级为相位稳定的 `O(dirty_rows)` 增量桶复用与工作线程无锁 `ArcSwap` 发布；动效控制器缓存时长并短路同时间戳更新；系统监控条新增量化桶与迟滞阈值（`TelemetrySnapshot::display_changed`）以消除空闲重绘抖动。
- **工作台、终端窗格与组件测试模块化重构（`pawsh-app`、`pawsh-components`、`pawsh-ui` 及各内置插件）**：将超大型 `workbench/mod.rs`、`workbench/actions.rs`、`terminal_pane/mod.rs` 与 `pawsh-components/src/lib.rs` 测试拆分为职责清晰的子模块，移除废弃的 `pawsh-ui/src/widgets.rs`，并推动全部内置插件统一迁移至 `pawsh_core`、`PluginActions`、`FormField` 与 `DensityMetrics`。

### 修复

- **断开/重连时清理过期 OSC 9;4 进度状态（`pawsh-term`）**：在会话传输断开、退出或热切换时自动清除残留的 OSC 9;4 进度条，避免挂起或重连后的标签页残留旧进度状态。

## [1.7.12] - 2026-12-25

### 亮点

新增零分配、无锁的原生系统崩溃捕获与独立 Rust Panic 崩溃报告，全面补齐传输层、插件与工作台生命周期的结构化运行日志；彻底修复非 ASCII UTF-8 字节切片、嵌套动效元素状态借用及 Windows 中文 SSH 密钥路径同步引发的崩溃，并完成全部弹窗、浮层、抽屉与设置页在整体界面缩放下的布局适配。

### 新增

- **原生系统崩溃捕获与独立 Panic 崩溃报告（`pawsh-core`、`pawsh-app`）**：新增 `crash_handler`，通过双缓冲静态预编码路径在崩溃处理路径中实现零堆分配、无锁写入（Windows 基于 `SetUnhandledExceptionFilter` + `RtlCaptureStackBackTrace`，Unix 基于异步信号安全的 `sigaction` 捕获 `SIGSEGV`/`SIGABRT`/`SIGBUS`/`SIGFPE`/`SIGILL`）；致命 Rust Panic 自动生成含完整堆栈与日志遥测的独立 `pawsh-crash-*.log` 报告并按 `DEFAULT_MAX_CRASH_FILES` 自动清理，在后台日志通道不可用或关闭时自动回退至紧急同步落盘，并在下次启动时提示历史崩溃报告。
- **全链路运行日志诊断与日志轮转热更新（`pawsh-core`、`pawsh-config`、`pawsh-plugin-api`、`pawsh-plugin-runtime`、`pawsh-term`、`pawsh-ssh`、`pawsh-app` 及各插件）**：新增 `IsolatedPanicGuard` 隔离作用域，使被捕获的插件 Panic 记录完整负载消息（`extract_panic_payload`）且不误写致命崩溃报告；支持日志体积/保留份数热更新（`LogGuard::update_rotation`）、`PAWSH_LOG` 与 `stderr_enabled` 配置、线程 ID/文件行号输出与退出遥测摘要（`log_shutdown_summary`），并为 PTY/SSH/RDP/VNC/Mosh/Mux/串口/Telnet/容器传输、SFTP/SCP 传输、AI 请求、云同步、IPC、更新器与工作台会话补齐结构化生命周期与错误日志。

### 修复

- **UTF-8 切片、嵌套动效状态与 SSH 配置同步崩溃修复（`pawsh-core`、`pawsh-motion`、`pawsh-ssh`、`pawsh-plugin-ssh`、`pawsh-app`）**：修复 `RgbColor::from_hex` 与 `parse_ssh_command`（`-o ProxyJump`）在多字节 UTF-8 输入下切片越界 Panic 的问题；调整 `MotionValueElement::request_layout` 在渲染子元素前退出 `window.with_element_state` 以杜绝嵌套动效元素状态重入借用 Panic；修复 Windows 下 `format_ssh_path` 忽略大小写裁剪主目录前缀时在中文路径（如 `D:\工作\密钥\id_ed25519`）上触发字符边界 Panic 的问题，以及多别名 `Host` 块拆分删除前置重复项后索引偏移或仅余通配符时的越界问题，并补充完整生命周期的 SSH 主机编辑器 GPUI 回归测试。
- **弹窗宽度塌陷修复与全应用界面缩放布局审计（`pawsh-components`、`pawsh-app` 及各内置插件）**：修复 `Modal` 在进退场动效与焦点陷阱包裹下宽度塌陷的问题，为 `Modal` 与 `Popover` 增加随 `ui_scale` 自适应视口的宽高钳制，修复顶栏本地配置弹窗双重缩放问题，全面将核心设置、OOBE、终端/桌面窗格及 RDP/VNC/SSH/SFTP/串口/Telnet/AI/云同步/代码片段/触发器/搜索等内置插件的弹窗、抽屉、浮层与设置项尺寸及换行布局适配 `ui_rem`，并扩展跨主题、双语与多缩放倍率（`1.0x`/`1.5x`）的 `ui_layout_audit` 自动化审计测试。

## [1.7.11] - 2026-12-25

### 亮点

在「偏好设置」中新增高速中英双语全局搜索栏，完整索引全部核心设置页、快捷键、插件及内置插件设置项；同时新增可配置的新建本地会话起始工作目录，并在顶栏配置文件弹窗中集成工作目录选择器与分屏打开文件夹命令。

### 新增

- **中英双语「偏好设置」全局搜索（`pawsh-core`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh-app` 及 29 个内置插件）**：在「偏好设置」内新增两级缓存搜索引擎与全局搜索栏，索引全部 5 个核心页面（分组、控件、预设、动态字体链、本地配置、快捷键、插件与构建/版本信息）、全部 29 个可配置内置插件的结构化 `SettingsSearchItem` 描述，并针对外部/后续插件提供按所属方自动索引的 i18n 键回退（`I18nSnapshot::keys_for_owner`）。支持作用域筛选标签（全部、设置项、快捷键、插件）、UTF-8/CJK 安全高亮、键盘导航、跳转定位高亮与自动滚动以及「返回结果」操作。
- **新建会话起始工作目录与顶栏目录选择器（`pawsh-config`、`pawsh-app`）**：在「偏好设置 → 终端 → 新建会话工作目录」中新增 `NewSessionWorkingDirMode`（默认、当前目录、自定义、每次询问）与 `default_working_dir`（支持 `~` 展开），提供路径输入、原生文件夹选择（「浏览…」）、有效性校验与重置操作；在顶栏本地配置弹窗中新增工作目录选择区（默认、当前目录、浏览…、恢复默认目录），并新增两项快捷命令：**在分屏中打开文件夹…**（`core.open_folder_split`）与**在当前目录新建本地标签页**（`core.new_tab_in_current_folder`）。

## [1.7.10] - 2026-12-25

### 亮点

新增独立于终端字号的整体界面缩放（`75%–200%`），支持将命令面板中的单个命令固定到顶栏，并修复 Linux 下将 Pawsh 设为默认终端后其他 `Terminal=true` 的 `.desktop` 应用无法在终端内运行的问题。

### 新增

- **整体界面缩放（`pawsh-config`、`pawsh-components`、`pawsh-ui`、`pawsh-app` 及各插件）**（#11）：在「偏好设置 → 工作区与窗口 → 界面缩放」中新增 `75%–200%` 缩放设置（滑块、百分比显示、重置按钮与 `85%–200%` 预设标签），并新增命令面板快捷命令（放大界面、缩小界面、重置界面缩放）。基于 `rem` 同步缩放状态栏、设置窗口、顶栏、侧边栏、提示框、浮层及命令块折叠/复制等操作胶囊，与终端字体大小相互独立并跨窗口实时同步。
- **命令面板命令固定至顶栏（`pawsh.command_palette`）**（#13）：在命令面板的可固定命令条目上新增固定/取消固定按钮（最多固定 16 个命令，未显式指定图标的插件命令自动回退至对应插件图标）。固定命令显示在顶栏右侧（左键执行、右键取消固定），持久化至 `config.toml` 并跨窗口同步；对应插件禁用时自动跳过渲染但不丢失配置，同时新增「清除顶栏固定命令」命令。

### 修复

- **Linux 默认终端执行 `.desktop` 应用修复（`pawsh-app`、`pawsh.quick_launch`、`packaging/linux`、`scripts`）**（#12）：支持标准终端模拟器命令行参数（`-e`、`-x`、`--execute`、`--command`、`-T`/`--title`、`--workdir`、`-H`/`--hold`），直接通过 PTY 执行目标命令（单字符串含空格或 Shell 元字符时自动通过 `/bin/sh -c` 或 `cmd.exe /C` 运行）。保留调用方工作目录，跳过 OOBE 与工作区恢复，默认在进程正常退出后自动关闭标签/窗口（传入 `--hold` 时保留），完善单实例 IPC 转发，并在 Linux `.desktop` 文件中补充 `X-TerminalArgExec`、`X-TerminalArgTitle`、`X-TerminalArgDir` 与 `X-TerminalArgHold` 字段。

## [1.7.9] - 2026-12-24

### 亮点

新增高度可定制的 Quake 下拉窗口布局与自适应顶/底栏排版、命令行点击定位光标、可配置的启动窗口尺寸与自动记忆、为「偏好设置 → 插件」增加实时双语搜索与分类筛选，补充 Windows 资源管理器驱动器右键菜单并全面加固 Windows 工作目录路径处理，升级 macOS 26+/27+ Liquid Glass SDK 构建与窗口控制栏对齐，同时优化发布构建配置以显著减小二进制与安装包体积（热路径 Crate 保持 `opt-level = 3`）。

### 新增

- **Quake 下拉窗口布局定制与自适应界面（`pawsh-config`、`pawsh-ui`、`pawsh-app`、`pawsh.status_bar`、`pawsh.tabs`、`pawsh.themes`、`pawsh.window_effects`）**：新增一键布局预设（标准、底置标签、精简、专注）、顶/底标签栏与状态栏互换、紧凑栏高度、标签栏显示模式（始终 / 多标签 / 隐藏）、状态栏显示模式（完整 / 精简 / 隐藏）、隐藏窗口控制/工具栏按钮/侧边栏与抽屉/附加信息栏开关、副轴宽度、边缘间距与显示器选择，同步适配弹出层、右键菜单、标签拖拽与背景模糊坐标，并新增 5 项 Quake 快捷命令（互换顶底栏、切换紧凑栏高度、切换专注布局、切换停靠边缘、保持下拉窗打开）。
- **点击移动终端光标（`pawsh-config`、`pawsh-term`、`pawsh-app`）**：在活跃 Shell 命令行上点击或 `Alt`/`Option+Click` 即可将光标精准移动至目标字符位置，支持 OSC 133 与启发式提示符识别、CJK/Emoji 宽字符、软换行多行命令、DECCKM/Kitty 方向键编码、非鼠标上报备用屏幕编辑器下的 `Alt+Click` 二维定位，以及「偏好设置 → 终端」模式开关（关闭 / `Alt+Click` / 点击）。
- **可配置启动窗口尺寸（`pawsh-config`、`pawsh-ui`、`pawsh-app`）**：新增 `WindowStartupSizeMode`（记住上次尺寸、自定义尺寸、最大化启动），在「偏好设置 → 工作区与窗口」提供逻辑像素宽高输入框与常用预设，跨会话自动记忆上次正常窗口尺寸与最大化状态，并同步支持新建/拆离窗口默认尺寸。
- **「偏好设置 → 插件」实时搜索与分类筛选（`pawsh-app`）**：新增支持多关键词的中英双语实时搜索（匹配本地化名称、描述、插件 ID 与分类），新增分组分类筛选标签（全部、外观、效率、远程与传输、工作区）及启用/总数计数、无结果重置按钮，并通过稳定插件元素 ID 哈希避免筛选时动画状态错位。
- **Windows 资源管理器驱动器右键菜单（`packaging/windows/pawsh.iss`、`scripts/test_package_manifests.py`）**：新增 `Software\Classes\Drive\shell\Pawsh` 注册表项，支持在「此电脑」中右键磁盘盘符（如 `C:\`、`E:\`）直接用 Pawsh 打开。

### 修复

- **Windows 工作目录路径加固（`pawsh-term`、`pawsh-app`）**：通过 `sanitize_cli_cwd_arg` 修复 Windows Explorer `"%V"` 在盘符根目录下的引号转义问题，通过 `absolutize_ipc_cwd` 自动补全 IPC 相对路径，清理与显式目录冲突的 Shell 参数（`wsl.exe --cd`、`pwsh -WorkingDirectory`），在 `LocalPtyTransport` 与 `VSCMD_START_DIR` 中剥离 Windows 长路径前缀 `\\?\`，并补充 Windows ConPTY 下 `cmd.exe`/`powershell.exe` 回归测试。

### 变更

- **macOS Liquid Glass SDK 构建与窗口控制栏优化（`.github/workflows/`、`scripts/bundle-macos.sh`、`pawsh-ui`、`pawsh-app`）**：将 macOS CI/发布 Runner 升级为 `xcode-27`（`macos-arm64`）与 `macos-26-intel`（`macos-x86_64`），显式设置 `MACOSX_DEPLOYMENT_TARGET=14.0` 并通过 `vtool -show-build` 校验链接 SDK 版本；将 `MACOS_TRAFFIC_LIGHT_INSET` 调整为 `86 pt` 以适配 macOS 26+/27+ Liquid Glass 交通灯按钮，并微调 OOBE 交通灯位置。
- **发布版二进制体积优化（`Cargo.toml`）**：将 `[profile.release]` 调整为 `opt-level = "s"`、`lto = "fat"` 与 `debug = false`，同时显式将 11 个热路径工作区 Crate 与 17 个核心渲染、终端、搜索、解码及加密依赖锁定为 `opt-level = 3`（保留 `panic = "unwind"` 以确保插件故障隔离），显著缩小安装包体积且不牺牲运行性能。

## [1.7.8] - 2026-12-24

### 亮点

彻底修复所有 `ToggleRow` 开关、OOBE 插件页被动 `Switch` 以及独立 `Switch` 无法点击切换并错误显示禁用（停止）光标的问题，同步修复被动显示 `Chip` 拦截点击与覆盖父级光标的同类缺陷，并适配 `--no-default-features` 核心模式下的偏好设置导航栏布局审计测试。

### 修复

- **开关切换、动画与光标恢复（`pawsh-components`、`pawsh-app`）**：将 `Switch::render` 中的 `gpui_kit::component::switch::Switch` 替换为基于 `pawsh_motion` 与 `gpui_kit::base::Switch` 的原生动画开关实现。被动模式（`ToggleRow` 与 OOBE 插件卡片）不再将 `!interactive` 映射为 `disabled(true)`，恢复父级点击冒泡、正常启用外观、弹簧过渡动画与手型指针光标（不再显示禁用停止光标），同时为 `ToggleRow::render` 补齐 `Role::Switch`、`aria_toggled`、`aria_label`、禁用态 `.cursor_default()` 与 `.a11y_disabled(disabled)`。
- **独立 `Switch` 光标与键盘焦点（`pawsh-components`）**：启用态独立 `Switch` 现在显示手型光标，禁用态显示默认箭头光标（不再显示停止光标）；未显式传入 `focus_handle` 时保留父级焦点，显式传入 `focus_handle` 时通过 `.track_focus(...)` 绑定焦点以确保 `Space`/`Enter` 键盘切换正常生效。
- **被动显示 `Chip` 点击与光标行为（`pawsh-components`）**：调整 `Chip::render`，使非交互且未禁用的展示型标签（`on_click: None`、`!disabled`）渲染为保持 `ControlSize` 高度一致的纯视觉容器，不再使用会吞没父级点击、覆盖光标并上报 `a11y_disabled(true)` 的禁用按钮。
- **核心模式导航栏布局审计测试（`pawsh-app`）**：调整 `ui_layout_audit::preferences_nav_rail_items_never_shrink_duplicate_or_overlap`，在 `--no-default-features` 核心模式下按实际编译标签数自适应滚动视口高度与最小数量断言。

## [1.7.7] - 2026-12-24

### 亮点

新增支持热切换的自定义应用日志路径配置（#5），彻底修复在偏好设置中实时启用插件后输入框无法键入的焦点丢失问题（#6），实现禁用插件后工具栏/侧栏/抽屉图标实时隐藏并加固设置左侧导航栏布局（#7），修复云同步锁定/解锁保险库后在磁盘与纯内存模式下丢失服务商凭据的问题并优化保险库交互体验（#8），同时将 AI 终端助手升级为非阻塞右侧停靠抽屉，强化推理模型响应解析并实现插入命令后焦点无缝回归终端（#9）。

### 新增

- **自定义应用日志路径与实时热切换（`pawsh-config`、`pawsh-core`、`pawsh-app`，#5）**：新增向后兼容的 `logging.log_dir` 配置项（支持 `~` 展开、基于配置根目录的相对路径解析以及自动回退到系统默认日志目录），支持可写性探测校验与无需重启的 `LogGuard::switch_dir` 实时日志目录切换；在「偏好设置 → 终端 → 应用日志」中新增等宽可编辑路径输入框、系统原生文件夹选择器（「浏览…」）、带「自定义」徽章的条件式「恢复默认」按钮、动态「打开日志目录」以及中英双语状态与错误反馈。

### 修复

- **热启用插件后设置页输入框无法输入（`pawsh-components`、`pawsh-app`、`pawsh.ai`，#6）**：阻止 `Switch`、`Button`、`IconButton`、`SplitButton` 与 `Chip` 在未显式传入 `focus_handle` 时窃取 GPUI 窗口焦点，并新增 `PawshWorkbench::ensure_workbench_focus`（兼容 `gpui-component` 弹窗与抽屉）及 `PluginWindowView` 焦点恢复，确保在「偏好设置 → 插件」中热启用任意插件后键盘与输入法输入立即生效而无需重启；同步修复 AI 输入框粘贴处理、切换服务商时的配置刷写以及测试连接前自动保存未保存的 API Key。
- **禁用插件后工具栏、抽屉与界面入口实时隐藏（`pawsh-ui`、`pawsh-components`、`pawsh-app`、`pawsh.ssh`、`pawsh.containers`、`pawsh.command_palette`、`pawsh.notifications`，#7）**：通过 `WorkspaceRenderView::is_plugin_active` 零分配传递活跃插件状态，禁用插件时立即关闭已打开的插件标签页、独立窗口、浮层、弹出菜单与抽屉；SSH 侧栏底部与悬停操作的「SFTP」和「隧道」入口随 `pawsh.sftp` / `pawsh.ssh_tunnels` 实时显隐且不留空白占位，并全面审计与门控 `pawsh.split_panes`、`pawsh.search`、`pawsh.command_blocks` 在侧栏、标题栏弹窗、命令面板、终端右键菜单与通知设置中的入口。同时为偏好设置左侧导航栏（`NavGroupHeader`、`NavRailItem` 及导航分组）补齐 `.flex_shrink_0()` 约束，防止窄视口下挤压重叠。
- **云同步保险库锁定/解锁凭据保留与交互优化（`pawsh.cloud_sync`，#8）**：磁盘模式下在锁定、拉取、推送、测试连接、切换记忆开关与团队操作时自动持久化 `credentials.enc`；纯内存模式下新增基于 AES-256-GCM 与 Argon2id 的内存会话密文封存（`sealed_session_secrets`），锁定时立即清零内存中的明文凭据（不写入磁盘），解锁后无损恢复 S3、WebDAV、GitHub Gist 与团队凭据。同步重构加密区界面：常驻显示保险库锁定/已解锁状态徽章、锁定与已解锁状态互斥展示、移除空白密码框的虚假 `••••••••` 占位符、展示准确的凭据状态徽章、恢复「记住加密凭据」说明副标题并细化中英双语校验错误提示。
- **AI 助手命令插入焦点回归与推理模型响应解析（`pawsh.ai`，#9）**：持续追踪当前活跃会话与窗格上下文并拦截无活跃会话时的误操作，点击「插入」时发送清理后的安全命令字节（不含回车换行）并立即取消 AI 输入框焦点、通过 `HostAction::FocusPane` 将焦点归还活跃本地或 SSH 终端；同时增强 OpenAI 兼容与 Gemini 响应解析能力（支持 `reasoning_content`、`<think>` 标签剥离、多模态内容数组、括号配平 JSON 提取以及 Gemini `thought` 过滤）。

### 变更

- **AI 助手非阻塞右侧停靠抽屉与引导体验升级（`pawsh.ai`，#9）**：在标题栏右侧新增 AI 快捷开关按钮（禁用 `pawsh.ai` 时自动隐藏），将 AI 交互界面改造为与终端并排的非阻塞右侧停靠抽屉（`DrawerContainer`），从偏好设置点击「打开 AI 助手」时自动关闭设置弹窗，并新增快捷键徽章、缺失密钥一键跳转引导横幅、各模式使用指南、可点击示例提示词以及完整的中英双语本地化支持。

## [1.7.6] - 2026-12-23

### 亮点

引入基于纯 Rust 原生系统全局热键的跨平台 Quake 下拉窗口模式、支持嵌套远程会话感知的环境隔离与 `RemoteOnly` 智能触发器作用域及备用屏幕（Alt-Screen）防误触发机制、完整的 macOS TCC 权限说明与双语本地化及强化运行时（Hardened Runtime）授权文件、带动画且置于浮层之上的终端右键菜单、自动化 Homebrew Cask 与 Winget 发布流水线，并全面精简优化核心与所有内置插件的中英双语界面文案。

### 新增

- **跨平台 Quake 下拉窗口与系统全局热键（`pawsh-app`）**：新增纯 Rust 原生全局热键管理（Windows `RegisterHotKey`、macOS Carbon `RegisterEventHotKey`、Linux X11 运行时动态加载 `libX11` `XGrabKey`），支持延迟安全的跨平台窗口几何与层级控制（Windows/macOS/X11/Wayland）、显示器选择、失焦宽限与触发防抖、标题栏退出按钮（`core.exit_quake_mode`）、Dock/重启动唤醒以及 `pawsh cli toggle-quake` 命令。
- **嵌套远程会话环境隔离与智能触发作用域（`pawsh-core`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh.env_isolation`、`pawsh.triggers`、`pawsh-app`）**：新增参数感知的 `parse_interactive_remote_command`（覆盖 `ssh`/`mosh`/`telnet`/`kubectl`/`docker`/`podman`）、`HostEvent::SessionRunningCommandChanged`、会话级 `resolve_environment_style_for_session` 与 `EnvironmentStylePolicy`、嵌套远程检测开关、`TriggerScope::RemoteOnly` 以及 `in_alt_screen` 全屏 TUI 抑制，确保生产环境横幅仅在远程会话内触发且不会污染其他本地标签页。
- **macOS TCC 权限声明、双语本地化与强化运行时授权（`assets/icons/macos/`、`scripts/bundle-macos.sh`）**：为 `Info.plist` 补齐 32 项面向子进程的 `NS*UsageDescription` 声明，新增 `en.lproj`/`zh-Hans.lproj` 双语 `InfoPlist.strings` 与 Hardened Runtime `entitlements.plist`，更新 `bundle-macos.sh` 自动打包本地化资源、签名授权并执行 `plutil -lint` 校验，并补充 `scripts/tests/test_macos_bundle.py` 单元测试。
- **自动化 Homebrew Cask 与 Winget 发布阶段（`.github/workflows/release.yml`、`scripts/`）**：新增 `Publish Homebrew Cask`（在 `ubuntu-24.04` 上执行双架构 Ruby Cask DSL 校验）与 `Publish Winget Manifest` 自动发布阶段，并同步更新中英双语 README 安装指引与清单测试。

### 变更

- **浮层进出场动画与宿主托管终端右键菜单（`pawsh-motion`、`pawsh-app`）**：新增 `PresenceController::for_popover` / `PresenceSlot::for_popover`、边缘自动翻转动画，并将终端右键菜单提升至工作台宿主层渲染，确保始终显示在命令块、搜索、智能补全及小地图等浮层之上。
- **双语界面与文案精简（`pawsh-core`、`pawsh-ui`、`pawsh-app`、`plugins/*`）**：统一精简偏好设置、初始设置向导（OOBE）、远程桌面实时控制抽屉、高危命令拦截以及全部内置插件的中英双语标题、说明与冗余提示。

## [1.7.2] - 2026-12-23

### 亮点

修复鼠标悬停在左侧「标签树」侧边栏标签行时触发的 GPUI `prepaint`/`paint` 崩溃（Windows 上表现为 `0xC0000409` 快速失败，#4），并修复 `pawsh-plugin-quick-launch` 在 macOS 下的严格 Clippy 告警及 Unix 测试路径大小写问题。

### 修复

- **标签树侧边栏行悬停崩溃（`pawsh.tabs`，#4）**：将侧边栏标签行操作按钮的 `.hidden().group_hover(..., Styled::flex)` 替换为与其他侧边栏一致的浮动 `.invisible().group_hover(..., Styled::visible)` 胶囊样式，彻底消除 GPUI 0.3 悬停时子 `IconButton` 触发 `"must call prepaint before paint"` Panic 的问题，并新增覆盖置顶、分组及未分组标签行悬停扫描的无头 GPUI 回归测试。
- **快速启动插件跨平台静态检查与测试清理（`pawsh.quick_launch`、`.gitignore`）**：在 macOS 上通过 `cfg` 门控仅用于 Windows/Linux 的后台同步静态变量（`OS_MENU_SYNC_LOCK`、`OS_MENU_SYNC_GEN`）以通过严格 Clippy 检查，统一 Unix 路径测试大小写，清理已追踪的 `.pyc` 文件并在 `.gitignore` 中忽略 Python 字节码。

## [1.7.1] - 2026-12-23

### 亮点

紧急热修复版本，替代已撤回的 `v1.7.0`：修复 Windows 下启动后立刻卡死并触发堆损坏崩溃（`0xC0000374`）的问题——该问题由 `pawsh-plugin-quick-launch` 构建 Win32 任务栏 Jump List 时手工构造指向 Rust `Vec<u16>` 的 `VT_LPWSTR` `PROPVARIANT`，而在 `windows 0.101.0` 析构时 `PropVariantClear` 调用 `CoTaskMemFree` 导致。完整包含 `1.7.0` 的全部新特性：纯 Rust **VNC（`pawsh.vnc`）** 与 **RDP（`pawsh.rdp`）** 远程桌面插件、GPU 瓦片图集**远程桌面窗格**、跨平台**快速启动（`pawsh.quick_launch`）**与「最近工作区」，以及只读多路复用 **SSH 远程工作目录探测**与绑定 **SFTP 实时同步**。

### 修复

- **Windows 任务栏 Jump List 启动堆损坏崩溃（`pawsh.quick_launch`）**：将 `create_shell_link` 中手工构造的 `VT_LPWSTR` `PROPVARIANT` 替换为由 OLE 托管生命周期的 `PROPVARIANT::from(spec.title.as_str())`，并将 Windows COM STA 跳转列表同步隔离至独立短生命周期系统线程（避免污染 GPUI 共享的 Windows 线程池），同时补充 Windows `IShellLinkW` / `IPropertyStore` `PKEY_TITLE` 往返回归测试。

## [1.7.0] - 2026-12-23

### 亮点

将 Pawsh 扩展为集终端与图形化远程桌面于一体的纯 Rust 工作台：新增纯 Rust 实现的 **VNC（`pawsh.vnc`，RFB 3.8）** 与 **RDP（`pawsh.rdp`，IronRDP 0.19）** 远程桌面插件，配合 GPU 瓦片图集**远程桌面窗格**提供实时缩放、剪贴板互通、组合键发送与性能遥测；新增跨平台**快速启动（`pawsh.quick_launch`）**插件，原生打通 Windows 任务栏 Jump List、macOS 程序坞右键菜单与 Linux XDG `.desktop` 快捷列表，并配套持久化「最近工作区」存储；同时新增只读多路复用 **SSH 远程 Shell 工作目录探测**与绑定 **SFTP 目录/路径实时同步**。

### 新增

- **纯 Rust VNC 远程桌面插件（`pawsh.vnc`、`pawsh-core`、`pawsh-app`）**：实现完整的 RFB 3.8 客户端，支持 ZRLE、Tight/JPEG（`zune-jpeg`）、TLS/VeNCrypt（`rustls` + `ring`）、DES 认证、脏矩形追踪、光标渲染、X11 Keysym 键位映射、`vnc://`/`vncs://` 快速连接、实时参数调节及解码性能基准测试。
- **纯 Rust RDP 远程桌面插件（`pawsh.rdp`、`pawsh-core`、`pawsh-app`）**：基于模块化 IronRDP 0.19（纯 `rustls` + `ring`，零 OpenSSL/CMake 依赖）实现 EGFX 图形管线、CLIPRDR 剪贴板同步、Display Control 动态分辨率适配、NLA/TLS 已知主机校验、连接与凭据弹窗、画质/DPI/帧率实时控制、设置页、`rdp://` 快速连接与解码基准测试。
- **GPU 瓦片图集图形桌面窗格（`pawsh-core`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh-app`）**：新增 `pawsh_core::desktop` 帧缓冲/输入/能力契约与 `pawsh-app` 的 `desktop_pane` 渲染器（`tiles.rs`、`input.rs`、`toolbar.rs`），支持 `UpdateDesktopLiveSettings` 宿主动作、中英双语界面以及工作台标签/窗格无缝集成。
- **跨平台系统快速启动与最近工作区（`pawsh.quick_launch`、`pawsh-config`、`pawsh-app`、`packaging/`）**：新增 `RecentWorkspacesStore`（`recent_workspaces.json`）与 `pawsh-plugin-quick-launch`，将最近/置顶目录与会话同步至 Windows `ICustomDestinationList` 任务栏跳转列表（含 `AppUserModelID`）、macOS 程序坞右键菜单与文件夹打开声明（`CFBundleDocumentTypes`）以及 Linux XDG `.desktop` 快捷操作（支持 `--new-instance` / `--open-history` CLI 与 `DispatchCliFlags` IPC 转发）。
- **SSH 多路复用远程 Shell 工作目录探测与绑定 SFTP 实时同步（`pawsh-ssh`、`pawsh.sftp`）**：新增零 PTY 污染的只读 `LiveSshSession::probe_shell_cwd`（兼容 Linux `/proc` 与 macOS/BSD `ps`+`lsof`），升级绑定模式 SFTP 窗格以支持后台目录与终端工作目录实时联动、提示符路径提示感知、断线重连自动恢复及确定性同步测试。

### 修复

- **跨平台智能补全与 Linux 浮层光标测试（`pawsh.intellisense`、`pawsh-app`）**：修复 Unix 环境下的反斜杠路径补全问题以及 Linux 浮层光标遮挡测试。

## [1.6.1] - 2026-12-23

### 亮点

全面加固本地 PTY、Windows WSL（`WSLENV`）、SSH 交互与 PTY 执行通道、Docker/Podman/Kubernetes 容器 Shell、Mosh 以及 `tmux -u -CC` 全链路的 UTF-8 语言环境、分页器（`less`/`git diff`/`git log`）与真彩色透传，彻底消除各类环境下的 `<XX>` 字节转义；同时修复 Unix/macOS 下的严格静态检查项并升级 GitHub Actions 工作流组件版本。

### 新增

- **UTF-8 `LESSCHARSET` 校验与 Windows `WSLENV` 合并（`pawsh-core`、`pawsh-term`、`pawsh.containers`、`pawsh.mosh`、`pawsh.mux`）**：新增 `is_utf8_lesscharset` 与 `merge_wslenv_entries`，自动将继承的非 UTF-8 `LESSCHARSET`（如 `dos`/`ascii`/`latin1`）规范化为 `utf-8`；在 Windows 上无重复地通过 `WSLENV` 透传 `LESSCHARSET/u` 与 `COLORTERM/u` 至 WSL；并补充 Windows ConPTY 下 `git log` / `git diff` 分页中文渲染回归测试。
- **SSH PTY UTF-8 默认环境与严格净化（`pawsh-ssh`）**：新增 `resolve_ssh_pty_env_vars` 与 `resolve_process_pty_env_vars`，在交互式 Shell 与 PTY `SshExecTransport` 通道上自动注入安全的 `LANG`、`LESSCHARSET=utf-8` 与 `COLORTERM=truecolor` 默认值（完整尊重显式 `SetEnv` 覆盖及 `SendEnv -PATTERN` 排除规则），并过滤通过 `SendEnv` 传入的非 UTF-8 `LANG`/`LC_ALL`/`LC_CTYPE`/`LESSCHARSET`。

### 修复

- **容器 Shell UTF-8 自动初始化与 `tmux -u` 控制模式（`pawsh.containers`、`pawsh.mux`）**：在 `docker`/`podman exec` 中显式注入 `TERM=xterm-256color`、`COLORTERM=truecolor` 与 `LESSCHARSET=utf-8`，并在容器及 Kubernetes Shell 启动前执行 POSIX `/bin/sh` UTF-8 引导脚本（`CONTAINER_UTF8_BOOTSTRAP`，自动探测并启用镜像已安装的 UTF-8 Locale）；将 `tmux` 控制模式升级为 `-u -CC` 并在 SSH 远程连接时透传 `LANG`/`LC_*`/`LESSCHARSET`/`COLORTERM`。
- **Unix/macOS 静态检查修复与 CI 工作流升级（`workspace`、`.github/workflows/`）**：修复 `pawsh-app`、`pawsh-ssh`、`pawsh-term` 与 `pawsh-ui` 在 Unix/macOS 下的 rustc/clippy 告警，并将 GitHub Actions 工作流中的 Action 升级至最新稳定版本。

## [1.6.0] - 2026-12-22

### 亮点

全面打磨统一连接侧边栏，新增紧凑的「按类型筛选」弹出菜单、同质化徽章自动降噪与容器/Mosh 副标题净化，并配套窄屏与双语布局审计；升级基础交互组件，引入无内部溢出的描边聚焦环、浮层光标遮挡与 Win32 原生光标刷新、弹窗 `:focus-visible` 焦点策略以及原生弹簧动画 `Checkbox`；修复 Windows 环境下容器二进制与批处理垫片解析，彻底解决 Docker Desktop 启动时的 `ERROR_BAD_EXE_FORMAT` 报错；新增状态栏 CPU 型号展示、本地化复用器快速连接项、覆盖全部 41 个 Crate 的严格 Rust/Clippy 安全与数值转换静态检查，以及精简重构的中英双语 README 与全套新版截图。

### 新增

- **紧凑连接类型筛选浮层与侧边栏视觉降噪（`pawsh.ssh`、`pawsh-app`）**：将侧边栏协议筛选升级为紧凑的 `OVERLAY_TYPE_FILTER_MENU`（「按类型筛选」）弹出菜单；当同一分组下全部条目标签完全相同时自动隐藏重复徽章（`is_section_badge_homogeneous` / `should_show_sidebar_badge`）；自动剥离副标题中冗余的容器短哈希与默认 Mosh UDP 端口区间（`format_sidebar_entry_subtitle`）；补充中英双语词条并新增 `connections_sidebar_renders_cleanly_across_locales_themes_and_narrow_widths` 窄屏与双语布局审计测试。
- **描边聚焦环、浮层光标遮挡与原生动画 `Checkbox`（`pawsh-components`、`pawsh-app`）**：新增透明内腔的同心描边聚焦环 `focus_ring_overlay` / `apply_outline_focus_ring`（避免 `BoxShadow` 透染半透明/亚克力控件）；为 `Modal`、`Popover`、`Toast` 新增 `.interactive(bool)` 命中遮挡并在退场动画期间自动释放；在工作台接入浮层遮挡及 `refresh_native_cursor_if_hovered`（Win32 `WM_SETCURSOR` 刷新），防止弹窗/浮层下方透出终端 I 形光标；重构 `Checkbox` 原生弹簧动效与 `:focus-visible` 行为并补充 GPUI 交互测试。
- **状态栏 CPU 型号与核心数展示（`pawsh.telemetry`）**：新增 `format_cpu_model_label` 与 `status_bar_has_visible_ready_metric`，支持在状态栏展示精简 CPU 型号（详细样式下附带本地化核心数），即使仅启用 CPU 型号监控也能正常显示。
- **工作区级严格 Rust 与 Clippy 静态检查策略（`Cargo.toml`、`clippy.toml` 及全部 41 个 Crate）**：在全工作区启用 `clippy::suspicious = "deny"` 及涵盖 FFI/`unsafe` 安全、数值转换与位运算、Panic/错误处理、并发与资源释放、性能规范、`allow_attributes_without_reason` 与 `tests_outside_test_module` 的完整严格规则集。

### 改进

- **紧凑列表行与弹窗 `:focus-visible` 体验优化（`pawsh-components`、`pawsh-app`）**：微调紧凑型 `ListRow` 字号与内边距，并在关闭确认等对话框中对齐 CSS `:focus-visible` 规则，鼠标点击打开弹窗时不再无故绘制键盘聚焦环。
- **复用器快速连接词条本地化（`pawsh.mux`）**：为默认的 `tmux -CC (main)` 与 `Pawsh Mux (main)` 快速连接项补充中英双语标题与副标题。
- **中英双语 README 与产品截图全面更新（`README.md`、`README_CN.md`、`assets/screenshots/`）**：精简重组双语 README 结构并重拍全套功能截图，新增分屏与智能补全展示图 `split-intellisense.png`。

### 修复

- **Windows 容器可执行文件与批处理垫片解析（`pawsh.containers`）**：在 Windows 上按过滤后的 `PATHEXT` 顺序解析二进制（优先匹配带 PE `MZ` 头的 `.exe`/`.com` 原生程序，避开 Docker Desktop 附带的无扩展名 POSIX Shell 垫片），并将 `.cmd`/`.bat` 垫片经由 `COMSPEC`（`cmd.exe /D /C call`）启动，修复 Windows 下 `ERROR_BAD_EXE_FORMAT`（`os error 193`）报错并补充单元与 PTY 启动测试。
- **全工作区数值转换、`unsafe` 安全注释与测试规范加固（`workspace`）**：以安全截断/范围校验替换不安全强转，为全部 `unsafe` 块补充 `// SAFETY:` 说明、为 `#[allow(...)]` 补充显式 `reason`，并将集成测试统一收拢至 `mod tests` 模块中。

## [1.5.0] - 2026-12-22

### 亮点

推出 **IntelliSense v2** 智能补全引擎，内置方言感知命令行解析器、按 OS/发行版/`$PATH` 严格过滤的模块化命令规范库、异步本地与远程环境探测及全面升级的补全浮层；新增**跨窗口标签页拖拽与拖出独立窗口**，支持实时窗口命中检测、拖放提示浮层与多显示器精准定位；新增可配置的**活动会话显示位置**（顶部标签栏、左侧列表或两者都显示），完整联动分组、置顶与右键菜单；并将全部 32 个内置插件及界面控件统一迁移至全新扩展的 Lucide 矢量图标体系。

### 新增

- **IntelliSense v2 智能补全引擎（`pawsh.intellisense`、`pawsh-term`、`pawsh-app`）**：以模块化架构重构补全系统，包含方言感知解析器（`parser.rs`）、按 OS/发行版/`$PATH` 隔离的会话能力探测（`env.rs`）、五大带平台标签的命令规范目录（`shells`、`core_unix`、`dev_tools`、`cloud_ops`、`platform_pkg`）以及动态/本地/远程路径提供方（`paths/`）；新增光标后文本感知（`line_after_cursor`）、OS 进程工作目录缓存（`working_directory`）、实际 Shell 程序解析（`resolved_shell_program`）、`pane_in_mode`（如 `tmux` 复制模式）自动抑制、行尾右方向键采纳以及严格的本地/远程/WSL 隔离。
- **跨窗口标签页拖拽与拖出新窗口（`pawsh-app`、`pawsh-plugin-api`、`pawsh-ui`、`pawsh.tabs`）**：新增 `workbench/window_drag.rs` 并扩展 `WorkspaceHub`/`TabOrganizationProvider`，支持跨窗口 Z 序命中测试、标签槽位精准插入、目标窗口拖放浮层、拖出至光标所在显示器的新窗口（`pawsh_window_options_on_display`）、新窗口级联定位以及不断开后台会话 Worker 的实时跨窗迁移。
- **活动会话显示位置模式（`pawsh-config`、`pawsh-ui`、`pawsh-app`、`pawsh.tabs`、`pawsh.ssh`）**：新增 `ActiveSessionsDisplay`（顶部标签栏、左侧列表、两者都显示）并接入「工作区」与「标签页」设置，支持在左侧边栏或顶部标签栏完整展示活动会话、彩色分组、置顶、拖拽排序与右键菜单，附带 Core 回退保护与集成测试。
- **统一 Lucide 矢量图标体系（`pawsh-ui`、`pawsh-components` 及全部 31 个插件）**：扩展 `IconName` 统一描边 Lucide SVG 图标集并新增 `IconName::for_plugin`，为全部 32 个内置插件分配唯一规范图标，配套 SVG 格式与唯一性测试，并优化 `Button` 自定义变体绘制效果。

### 改进

- **多行软换行提示符与工作目录提取（`pawsh-term`、`pawsh-app`）**：在无 OSC 133 时向上回溯软换行（`WRAPLINE`）续行定位提示符并持续刷新工作目录提示以防嵌套子 Shell 停留在旧路径，同时提取光标后文本并自动过滤右侧 `RPROMPT`。
- **左侧边栏与标签页组织体验（`pawsh.ssh`、`pawsh.tabs`、`pawsh-app`）**：在左侧边栏与顶部标签栏中打通活动会话列表、分组折叠/右键菜单以及「移至窗口」跨窗操作。

## [1.4.0] - 2026-12-22

### 亮点

将左侧边栏升级为统一的多协议连接中心，支持按协议类型筛选、可折叠的提供方分组以及随插件启用状态动态更新的「+ 新建连接」弹出菜单（覆盖 SSH、Telnet/Raw TCP、串口、Mosh、容器/Kubernetes、Mux 与外部插件）；全面落地 UTF-8 PTY 语言环境规划与 SSH `IUTF8` 模式，让 `vim`/`less`/`git log` 直接正常显示中文与非 ASCII 字符；增强嵌套远程子 Shell 识别与远程智能补全 CWD/历史追踪；并完成向 `gpui-kit 1.1.0` 的迁移与跨平台 CI 稳定性修复。

### 新增

- **统一多协议连接侧边栏（`pawsh-plugin-api`、`pawsh-plugin-runtime`、`pawsh.ssh`、`pawsh.telnet`、`pawsh.serial`、`pawsh.mosh`、`pawsh.containers`、`pawsh.mux`）**：为 `QuickConnectProvider` 新增 `ConnectionProviderMeta`、`ConnectionCreateAction`、`provider_meta()` 与 `create_actions()`；将侧边栏升级为支持协议筛选胶囊（「全部」及各已启用协议）、可折叠提供方分组（含刷新与新建入口）、随插件开关实时联动的「+ 新建连接」菜单、多协议直连目标解析、响应式侧栏宽度钳制以及完整集成测试。
- **全链路 UTF-8 PTY 语言环境与分页器规划（`pawsh-core`、`pawsh-term`、`pawsh.containers`、`pawsh.mosh`、`pawsh.mux`）**：新增 `plan_utf8_pty_locale_env`、`is_valid_utf8_locale` 与 `is_bare_utf8_locale`，在本地 PTY、容器 PTY、Mosh、`tmux -CC` 与 Mux 守护进程中自动规范 `LANG`/`LC_*` 并注入 `LESSCHARSET=utf-8`，消除 `vim`/`less` 中的 `<E4><B8><AD>` 字节转义。
- **交互式远程子 Shell 与多行提示符识别（`pawsh-term`、`pawsh-app`）**：新增 `is_interactive_remote_command`、`is_interactive_subshell_command` 与 `SessionWorkerHandle::is_running_remote_command`，并支持多行提示符头及方括号/Nerd Font POSIX 路径提取，确保嵌套执行 `ssh`/`docker exec`/`kubectl exec`/`sudo -i`/`tmux` 时准确识别内层提示符且不泄露外层本地工作目录。

### 改进

- **远程智能补全工作目录与历史追踪（`pawsh.intellisense`、`pawsh-app`）**：为全部已连接 SSH 会话预加载远程 Shell 历史；在未启用 OSC 7 的服务器上默认回退至登录初始目录 `$HOME`（`~`）并在执行 `cd`/`pushd`/`popd` 后自动失效以避免陈旧目录补全；从 `~/...` SFTP 列表反推 `$HOME`；并在缺少 OSC 7 时回退使用经校验的 POSIX 提示符路径。
- **GPUI Kit 迁移与 CI 基础设施（`workspace`、`.github/workflows/ci.yml`）**：将工作区 UI Crate 与插件迁移至 `gpui-kit 1.1.0`，并在 CI 中切换使用 `cargo-nextest`。

### 修复

- **SSH UTF-8 PTY 模式与环境变量转发净化（`pawsh-ssh`）**：在交互式 Shell 与 `SshExecTransport` PTY 请求中显式启用 `russh::Pty::IUTF8 = 1`，并新增 `sanitize_forwarded_locale_env` 过滤通过 `SendEnv` 转发的非标准裸 `"UTF-8"` 语言变量（同时完整保留显式 `SetEnv` 配置）。
- **跨平台构建、静态检查与测试修复（`workspace`、`scripts/test_package_manifests.py`）**：修复 Linux/macOS 下的 Clippy 告警与测试失败，缓解 CI 中 `linux-arm64` 链接器 OOM，并修复 `scripts/test_package_manifests.py` 动态读取 `CHANGELOG.md` 发布日期及兼容 PyYAML 日期解析。

## [1.3.1] - 2026-12-22

### 亮点

修复 GPUI 窗口内终端高级设置动作的分发问题，使字体连字、OpenType 字体特性、剪贴板读取策略、粘贴安全与音频响铃等配置立即生效并同步至所有活动终端窗格；同时统一终端设置文本框的焦点互斥、剪贴板复制粘贴及配置热重载同步行为。

### 修复

- **终端高级设置动作分发（`pawsh-app`）**：将 `TerminalAdvancedActionHandler` 由 `window.defer` 切换为 `cx.defer`（并在分发失败时记录警告日志），修复在「偏好设置 → 终端」中点击高级选项时因窗口已被借用导致静默报 `"window not found"` 而失效的问题，确保配置实时同步至全部终端窗格。
- **终端设置输入框焦点、自动回填与剪贴板（`pawsh-app`）**：新增 `CoreTerminalUiState::clear_input_focus` 与 `sync_inputs_from_terminal`，确保 `font_input`、`font_features_input` 与 `audio_bell_path_input` 之间焦点互斥并自动收起选区；聚焦或选中空输入框时自动从当前配置回填内容；关闭连字或将音频响铃切离自定义模式时清除隐藏/禁用输入框焦点；`SetFontFeatures` 后始终规范化显示文本；并为这些输入框接入复制/粘贴快捷键及配置热重载与云同步刷新，附带无头 GPUI 回归测试。

## [1.3.0] - 2026-12-22

### 亮点

重构覆盖全部 41 个 Workspace Crate 的国际化（i18n）架构，引入编译期词典校验、零分配 `LocalizedText`/`SharedString` 桥接、ICU/CLDR 复数规则、多窗口作用域隔离与 macOS 原生语言检测；同时对 VTE/PTY 引擎、SFTP 帧收发、GPU 终端渲染、亚克力模糊、配置监听及全部 31 个内置插件开展全链路深度性能优化。

### 新增

- **编译期校验的全新 i18n 架构（`pawsh-core`、`pawsh-ui`、`pawsh-app`、`pawsh-plugin-runtime` 及全部 31 个插件）**：引入 `define_catalog!`/`assert_catalog_valid!` 编译期完整性校验、零分配 `LocalizedText` 与 GPUI `SharedString` 桥接、O(1) 无锁 `set_locale`、启动期批量注册、ICU/CLDR 复数分类、多窗口 `I18nScopeId` 隔离、Lua/WASM 沙箱外部插件 i18n 支持、模块化 `pawsh-app` 词典（`commands`、`settings`、`workbench`、`plugins_meta`）、单一事实源插件元数据以及 macOS 原生系统语言检测（`Info.plist` `CFBundleLocalizations` + `CFLocaleCopyPreferredLanguages`）。
- **共享通配符匹配器与核心性能基准（`pawsh-core`）**：新增 `pawsh_core::glob` 通配符匹配原语与 `core_perf_bench` 性能基准测试。

### 改进

- **终端与 SSH 热路径性能优化（`pawsh-term`、`pawsh-ssh`）**：将 `OscScanner` 升级为 AVX2/SSE2 单遍 SIMD 扫描器（ARM64 下采用标量 `memchr` 回退），新增隐藏标签页惰性快照、实时上滚行轮转、无锁元数据读取、缓存异步 Shell 配置档发现与单次快照 Windows 前台进程轮询；为 `pawsh-ssh` 优化零额外拷贝缓冲 SFTP 帧解析、流水线传输、节流进度上报、零分配排序与缓存 `spawn_blocking` `known_hosts` 加载。
- **GPU 渲染、毛玻璃模糊与启动速度优化（`pawsh-app`、`pawsh-ui`、`pawsh-components`、`pawsh-config`、`pawsh-motion`）**：新增整帧终端画布命中缓存、`FxBuildHasher` LRU 缓存、矢量字形复用缓冲与合并绘制、BGRA 直传 `RenderImage` 上传、基于 sRGB 查找表的惰性 `AcrylicBlurScratch` 背景模糊、失焦光标闪烁节流、共享字体包缓存、更快的 CLI/单实例启动、进程级系统强调色/动效/电源单例、`Condvar` + `(mtime, len)` 文件监听器以及命令片段抽屉布局优化。
- **插件宿主、外部运行时与内置插件效率提升（`pawsh-plugin-api`、`pawsh-plugin-runtime` 及全部 31 个插件）**：将输出观察器注册表升级为带动态 `ObserverInterest` 的无锁 `ArcSwap`，新增零外部插件快速路径，用事件驱动 `Notify` 刷新替代 UI 轮询定时器，引入惰性采集器/缓存与预编译 `pawsh.env_isolation` NFA，并过滤无效 `UiPlugin` 事件与输入分发。

### 修复

- 修复 `pawsh-term` PTY 读取中的多余零填充开销，并完善无头 UI 布局审计测试对 OOBE 与命令片段抽屉边界的覆盖。

## [1.1.0] - 2026-12-21

### 亮点

新增基于活动 SSH 会话复用的远程 Docker、Podman 与 Kubernetes 容器发现及交互式 `exec`/`logs` 流式传输；将 GPU 滚屏小地图升级为支持 `RowHighlighter` 联动的主题配色多段彩色渲染；并基于全新的 `SettingsGroup`/`SettingRow` 布局组件全面统一偏好设置、OOBE 首次引导、弹窗及全部内置插件的响应式排版，配套无头 GPUI 布局不变式审计测试套件。

### 新增

- **远程 SSH 容器与 Kubernetes 支持（`pawsh-ssh`、`pawsh-plugin-api`、`pawsh.containers`、`pawsh.ssh`）**：新增多路复用 `SshExecTransport` 与 `RemoteCommandRunner::create_exec_transport`，让 `pawsh.containers` 可直接复用已认证的远程 SSH 会话发现并执行 Docker、Podman 与 `kubectl` 的交互式 `exec` 及实时 `logs`，无需二次认证且内置 POSIX 安全参数转义与远程二进制名规范化。
- **多段彩色 GPU 滚屏小地图（`pawsh-core`、`pawsh-term`、`pawsh.minimap`）**：新增紧凑 8 字节 `MinimapRun` 水平色段（每行最多 12 段，含粗体/暗淡/背景标记）、`content_generation` 缓存追踪、`RowHighlighter` 联动采样（`sample_minimap_with_highlighter`）以及遵循 `bold_as_bright` 的主题色小地图绘制。
- **设置分组组件、Globe 图标与无头 UI 布局审计（`pawsh-components`、`pawsh-ui`、`pawsh-app`）**：新增 `SettingsGroup`、`SettingRow`、紧凑型变宽 `SegmentedControl` 胶囊对齐、`IconName::Globe`（共 42 个内嵌图标），以及 `crates/pawsh-app/tests/ui_layout_audit.rs` 自动化校验中英双语下所有核心/插件设置页、OOBE 四步骤与确认弹窗的排版与尺寸边界。

### 改进

- 重塑 4 步 OOBE 首次引导窗口，采用更克制的标题栏、统一顶部步骤指示与并排主题预览，并将核心偏好设置（`终端`、`快捷键`、`工作区`、`插件`、`关于`）与各传输、效率及外观插件统一迁移至 `SettingsGroup`/`SettingRow` 并精炼中英双语文案。
- 强化 `Modal`、`Popover`、`Toast`、`Slider`、`ToggleRow`、`CollapsibleSection`、标题栏更新徽章与状态栏的弹性截断（`min_w(0)`）、视口高度钳制、平滑滚动及右键/滚轮事件隔离。

## [1.0.0] - 2026-12-21

### 亮点

将 Pawsh 内置可切换插件由 22 个扩展至 **31 个**，并引入**纯 Rust 沙箱化 WASM / Lua 外部插件运行时**（`crates/pawsh-plugin-runtime`）；同时全面落地 Kitty/Sixel/iTerm2 内联终端图形、现代终端协议、带鉴权的单实例 `pawsh cli` IPC 远程控制、多协议原生传输（串口、Docker/Podman/Kubernetes、Mosh、Telnet/原始 TCP、`tmux -CC` 与无头复用器）、零知识 Argon2id+HKDF+AEAD 加密凭据与团队保险库同步、原生平台无障碍树以及全平台右键菜单与包管理器分发。

### 新增

- **9 个全新内置可切换插件（22 → 共 31 个）**：
  - **命令片段库（`pawsh.snippets`）**：文件夹层级命令模板库，支持内置上下文变量（`{{host}}`、`{{user}}`、`{{cwd}}`、`{{session}}`、`{{date}}`、`{{time}}`）、交互式 `{{var|提示|默认值}}` 弹窗、模糊搜索、插入/执行/广播模式及云同步集成。
  - **输出触发器（`pawsh.triggers`）**：微秒级无锁 Aho-Corasick + `RegexSet` Expect 自动化引擎，支持带冷却/限流/连续次数/单次防环护栏的 `SendText`、`Notify`、`HighlightBadge`、`OverrideEnvPreset` 与 `ToggleSessionLogging`。
  - **会话录制与导出（`pawsh.recorder`）**：一键导出 `.txt`/`.ans`/`.html` 记录、按主机流式自动日志与落盘前敏感信息脱敏，以及 Asciinema v2（`.cast`）录制与内置 GPU 回放查看器（进度拖动、0.5×–4× 倍速与标记跳转）。
  - **串口终端（`pawsh.serial`）**：纯 Rust 跨平台 `COM` / `/dev/tty*` 自动发现与串口传输，支持波特率/校验/流控、实时 DTR/RTS 切换与 Hex+ASCII 视图。
  - **容器与 Kubernetes（`pawsh.containers`）**：后台自动发现 Docker（`docker://`）、Podman（`podman://`）与 Kubernetes Pod（`k8s://`），支持交互式 `exec` 与实时 `logs` 流。
  - **Mosh 漫游连接（`pawsh.mosh`）**：Mobile Shell（`mosh://`）UDP 漫游传输封装，支持 Windows WSL 回退、配置管理与内置本地预测回显引擎。
  - **Telnet 与原始 TCP（`pawsh.telnet`）**：纯 Rust RFC 854 Telnet（`telnet://`，支持 IAC/NAWS/TTYPE/SGA/ECHO/BINARY 协商）与原始 TCP（`tcp://`）传输，带本地回显切换与 Hex 视图。
  - **终端复用器（`pawsh.mux`）**：iTerm2 风格 `tmux -CC` 控制模式原生窗格映射（`tmux-cc://`）与纯 Rust 无头持久化 `pawsh-mux-server` 客户端/服务端复用引擎（`mux://`）。
  - **可选 BYOK AI 助手（`pawsh.ai` — 默认关闭）**：零开销按需启用的 AI 助手，支持 OpenAI、Anthropic、Google Gemini、OpenAI 兼容自定义端点与本地 Ollama，密钥仅存于系统凭据库，严格遵循永不自动执行预览与 `PROD`/`STAGING` 二次确认护栏。
- **沙箱化 WASM & Lua 外部插件运行时（`crates/pawsh-plugin-runtime`）**：纯 Rust 燃料计量 WebAssembly 1.0 MVP 虚拟机与 Lua AST 解释器，从 `<config_dir>/plugins/external/` 加载第三方插件，提供权限校验、内存与调用深度上限、故障隔离及基于 mtime+SHA-256 的自动热重载（`external-plugins` Cargo feature）。
- **内联终端图形与精准矢量几何图形**：纯 Rust 解析 Kitty 图形协议（`APC G`）、Sixel（`DCS q`）与 iTerm2 内联图像（`OSC 1337;File=...`），内置纯 Rust PNG 解码器、按会话有界 LRU 淘汰及滚动裁剪 GPUI `RenderImage` 合成；新增单元格精准矢量绘制的盒绘图、块元素、阴影、盲文与 Powerline 字形。
- **现代终端协议、字体连字与键盘模式**：新增 OSC 8 与自动识别 URL/路径可点击超链接、Kitty 键盘协议（`CSI u`）+ `modifyOtherKeys`、VT 查询（OSC 10/11/12、CSI 14t/16t/18t、受策略控制的 OSC 52 剪贴板读取）、DEC Mode 2026 同步输出、OSC 9;4 进度条（联动 Windows 任务栏 `ITaskbarList3` 进度）、OSC 9/99/777 通知、编程字体连字与 OpenType 特性标签、Vi/复制模式（`Cmd/Ctrl+Shift+Space`）及快速选择提示模式（`Cmd/Ctrl+Shift+O`）。
- **单实例 IPC 与 `pawsh cli` 远程控制**：新增鉴权本地 IPC 服务端/客户端，支持 `pawsh cli` 全部子命令（`new-window`、`new-tab`、`split-pane`、`send-text`、`get-text`、`list-sessions`、`focus-session`、`set-theme`），并支持 `--cwd` / `--working-directory` / 位置目录 `[DIR]` 启动及 `--reuse-instance` / `--new-instance`。
- **工作区效率、个性化定制与视觉特效**：新增 `[keybindings]` 用户自定义快捷键覆盖与交互式**偏好设置 → 快捷键**编辑器、可选 `workspace.json` 工作区恢复与重新打开已关闭标签页、跨窗口实时标签拖出与合并、外部 `config.toml` 与 `themes/*.toml` 文件热重载、空间分屏方向导航/缩放/均分/交换/拆分标签、Quake 下拉速显窗 / 窗口置顶 / 系统托盘 / 提示音铃声、自定义壁纸与 GPU 着色器预设（`Subtle CRT`、`Soft Bloom`、`Cursor Trail`），以及 5 款纯 Rust 社区主题导入器（`.itermcolors`、Alacritty TOML、Kitty `.conf`、Base16 YAML、Windows Terminal JSON）。
- **企业级 SSH、SFTP 与远程智能补全升级**：新增 `ProxyCommand`、条件 `Match`、OpenSSH 证书与 `@cert-authority`/`@revoked`、X11 转发、`SetEnv`/`SendEnv`、内置 SSH 密钥管理器与 `ssh-copy-id`、6 款竞品主机导入器（Termius、Tabby、MobaXterm、Xshell、PuTTY、FinalShell）、SFTP 跟随终端目录 / 远程预览与编辑自动回传 / 断点续传 / 冲突解决弹窗 / 拖出下载 / 递归远程搜索 / 主机书签，以及远程 SSH 目录与历史智能补全。
- **零知识加密凭据与团队保险库同步（`pawsh.cloud_sync`）**：基于 Argon2id + HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305 Vault v2 加密同步 SSH 凭据、密钥对、命令片段与触发器，新增字段级冲突对比合并界面、有界加密历史版本回滚以及共享团队保险库（`ReadOnly` / `ReadWrite`）。
- **原生平台无障碍树（`pawsh-ui`、`pawsh-components`、`pawsh-app`）**：新增语义化 `A11yTree`、确定性 `FocusTrapManager` 与键盘焦点遍历/陷阱、`TerminalA11yAdapter` 节流实时播报、工作台 `A11yController` 与弹窗焦点陷阱集成、组件库无障碍扩展构建器，以及 Windows UIA、macOS NSAccessibility 与 Linux AT-SPI 纯 Rust 原生桥接。
- **系统右键菜单与包管理器分发**：新增 Windows Inno Setup 双语资源管理器右键菜单（`pawsh.iss`）、macOS 访达快速操作（`install-finder-service.sh`）、Linux Nautilus/Dolphin/Thunar 统一安装脚本（`install-context-menu.sh`），以及 Homebrew Cask、Winget、Scoop、AUR 与 Flatpak 自动化发布清单。

### 改进

- 将 Workspace 扩展至 41 个纯 Rust Crate（10 个 `crates/*` 核心/基础/应用 Crate + 31 个第 3 层插件 Crate），严格保持 5 层无环依赖、零新增 C/OpenSSL/libssh2/CMake 依赖以及 `--no-default-features` / `--no-plugins` 零开销微内核隔离。
- 在 `pawsh.command_palette` 中接入 `SnippetProvider` 模糊检索命令片段，并在启用 `pawsh.ai` 时于 `pawsh.command_blocks` 的失败 OSC 133 命令块上按需提供“AI 诊断修复”快捷按钮。
- 接入非阻塞 `SessionObserverBridge`（`ObserverHub` ↔ `TerminalOutputObserverRegistry`），为已启用的观察器插件实时分发终端输出流，无活跃观察器时零订阅开销。
- 将 `README.md`、`README_CN.md` 与 `docs/architecture.md` 同步更新至覆盖全部 31 个内置插件及外部 WASM/Lua 运行时的完整中英双语一致版本。

### 修复

- 彻底解决核心与全部 31 个内置插件在 Windows/Linux 平台的默认快捷键冲突（`pawsh.sftp` → `Ctrl+Alt+E`、`pawsh.broadcast` → `Ctrl+Alt+B`、`pawsh.tabs` 侧边栏 → `Alt+Shift+B`、`core.reopen_closed_tab` → `Alt+Shift+T`、`pawsh.containers` → `Ctrl+Alt+D`），并通过跨平台零冲突集成测试校验。
- 修复 Win32 系统托盘 `NOTIFYICONDATAW` V1 结构体尺寸兼容性，并修正 `KeyEvent` 命令行跟踪器同步、Vi 模式 Shift 标点输入以及粘贴防护弹窗的内联编辑行为。

### 安全

- 新增多行粘贴安全确认弹窗与 `PROD`/`STAGING` 高危命令拦截护栏（`ON_COMMAND_INTERCEPT`），有效防止在受保护环境中误执行破坏性命令。
- 新增受策略控制的 OSC 52 剪贴板读取开关（`禁用`/`询问`/`允许`）、超链接 URI 协议白名单与直接 argv 安全启动（零 Shell 拼接），以及 `pawsh.containers` 和 `pawsh.mosh` 的严格参数注入校验。
- 在 `pawsh.recorder` 落盘前强制执行敏感凭据脱敏（AWS 密钥、Bearer/JWT、GitHub/GitLab PAT、键值密文与多行 PEM 私钥）；为内联图形解码器加入防解压炸弹像素/字节上限；为本地 IPC 强制启用 `0600`/同用户权限与常量时间 256 位令牌校验；为 `pawsh-plugin-runtime` 强制实施燃料/内存/权限沙箱，并确保 `pawsh.ai` 仅按需启用且 API Key 严格存放于系统凭据库。

## [0.5.0] - 2026-12-21

### 亮点

内置中英双语更新日志并直接呈现在**关于**设置页与发布清单中；将拖拽上传全面迁移至流水线递归 SFTP；升级智能补全为异步非阻塞引擎并支持基于提示符的工作目录路径补全；同时引入悬停微交互动效、线性光照生动毛玻璃模糊以及 Windows WinRT / Linux XDG 系统强调色实时监听。

### 新增

- **双语内嵌更新日志与发布归档**：新增 `CHANGELOG.md` / `CHANGELOG_CN.md` 自动提取脚本（`scripts/extract-release-notes.py`）、编译期嵌入**关于**页的“更新内容”展示（`build.rs` + `release_notes.rs`）、双语 GitHub Release 说明、`release-notes.json` 归档与官网发布通知钩子。
- **流水线递归 SFTP 多路径上传**：在 `pawsh-ssh` 中新增 `SftpClient::upload_paths` 与 `SftpTransferSummary`，并将 `pawsh.scp` 拖拽文件/文件夹上传全面迁移至流水线 SFTP。
- **异步智能补全引擎 (`pawsh.intellisense`)**：基于 `pawsh-term` 无锁 `PromptSnapshot` 工作目录提示的非阻塞补全工作器，支持接受补全后链式触发、大幅扩充命令规范以及更精准的历史与路径排序。
- **悬停动效与生动亚克力模糊**：在 `pawsh-motion` 中新增 `HoverMotionElement`，并在 `pawsh-components`、`pawsh-app` 与内置插件中引入线性光照双尺度 `build_vibrant_backdrop_image_padded`（`1/2` 比例自适应节流模糊）。
- **系统强调色精准实时跟踪**：Windows 端优先采用 WinRT `UISettings::GetColorValue(Accent)` 及 `ColorValuesChanged`/Win32/注册表联合监听，Linux 端新增 XDG Desktop Portal 强调色检测。

### 改进

- 将 `TerminalCanvasCache` 行缓存槽位升级为基于 `Arc::ptr_eq` 不可变行身份校验以降低空闲与局部重绘开销，并补全 OSC 133 清屏时的活动提示符失效处理。
- 重新生成全出血 Windows `.ico` 与 `256x256` 图标资源，并为 `scripts/generate-icons.py` 新增 `--target` 平台筛选参数。
- 全面打磨标题栏、独立插件窗口、OOBE 向导、终端设置页及各内置插件的悬停过渡体验。

## [0.4.0] - 2026-12-21

### 亮点

内置可切换插件由 16 个扩展至 **22 个**，新增 Chrome 风格标签分组与标签树侧边栏、SIMD 终端内容搜索、GPU 滚屏小地图、零知识加密配置云同步、原生命令完成通知以及交互式快捷键速查浮层。

### 新增

- **标签分组与标签树 (`pawsh.tabs`)**：支持可折叠彩色标签分组、固定标签、弹性拖拽排序、右键上下文菜单、独立会话水印、未读提醒与左侧标签树侧边栏。
- **终端内容搜索 (`pawsh.search`)**：基于 SIMD 加速的增量滚屏缓冲区搜索，支持视口高亮、正则表达式、全词匹配与结果跳转。
- **滚动条与小地图 (`pawsh.minimap`)**：由 GPU 绘制的采样滚屏小地图，并显示搜索匹配标记。
- **命令完成通知 (`pawsh.notifications`)**：耗时较长的命令执行结束时推送原生桌面通知，支持耗时阈值、退出状态过滤与点击跳转会话。
- **配置云同步 (`pawsh.cloud_sync`)**：通过 GitHub Gist、WebDAV、S3 兼容存储或本地同步目录进行零知识端到端加密配置同步。
- **快捷键速查浮层 (`pawsh.shortcuts_hud`)**：长按修饰键即可在毛玻璃浮层中实时预览所有核心与已启用插件的快捷键。
- **关闭确认与实时命令标题**：关闭包含活动本地或 SSH 会话的窗口时弹出确认框，并在标签页与窗口标题中实时显示当前运行的命令。

### 改进

- 为 `pawsh-motion`、`pawsh-components`、`pawsh-ui` 及内置插件引入交互式 `TextEditState` 文本输入框与更丰富的 UI 扩展钩子。
- 升级 `pawsh-term` 终端引擎，支持采样滚屏小地图、增量搜索、选区优化以及 PTY/OSC 133 改进。
- 全面升级 SSH、SFTP、SCP、SSH 隧道、系统信息监控、智能补全、命令块、输出高亮、命令广播与环境视觉隔离插件。

## [0.3.0] - 2026-12-20

### 新增

- **IME 输入法组合 (`EntityInputHandler`)**：在终端窗格与界面输入框中提供原生中文及多语言输入法支持。
- **亚像素平滑滚动**：为终端视口（含过扫描行）和 UI 滚动容器新增策略感知的平滑滚动物理引擎，并在 `pawsh.motion` 中提供开关与命令。
- **Linux 中文字体解析器**：优化 Linux 静态 CJK 字体回退优先级与界面字体解析。

### 改进

- 在 `pawsh-components` 中优化带内边距的亚克力背景模糊与等高卡片 Flex 布局。
- 在 Linux 安装包（`.deb`、`.rpm`、AppImage、便携包）中禁用内置自动更新器，统一交由系统包管理器管理更新。

## [0.2.0] - 2026-12-20

### 新增

- **内置 GitHub Releases 自动更新器**：支持后台定期检查、稳定版/测试版发布渠道、强制 SHA-256 校验、Windows 与 macOS 原地重启更新以及统一的**关于**偏好设置页。
- **`pawsh-components` 与 `pawsh-motion` Crate**：独立封装的 GPUI 0.3 组件库、亚克力表面原语、支持 `reduce_motion` 的弹簧/缓动动效引擎以及交互式动效设置页。
- **OSC 133 Shell 托管自动配置**：在 `pawsh.command_blocks` 中支持自动配置 Shell 集成。

### 改进

- 将全部 16 个内置插件与实时工作区背景模糊迁移至 `pawsh-components`、`pawsh-motion` 及 `sysinfo 0.40`。
- 在 `scripts/package-windows.ps1` 中新增 Windows GUI PE 子系统校验。

## [0.1.0] - 2026-12-20

### 新增

- **核心 GPU 终端引擎**：基于 Rust + GPUI 0.3 的跨平台终端，具备双层 GPU 字形渲染画布（`AsciiDirect` + 缓存式 `Shaped` CJK/Emoji/Nerd Font 整形）、独立线程 VTE/PTY 工作器（`alacritty_terminal` + `portable-pty`）、OSC 133/OSC 7 跟踪与多字体回退链。
- **通用 16 插件微内核**：故障隔离的 `PluginHost` 支持实时热启停、`--no-plugins` / `--no-default-features` 纯核心模式、OOBE 引导式初始设置向导、多窗口 `WorkspaceHub` 以及 `en` / `zh-CN` 双语本地化。
- **纯 Rust SSH 套件**：`russh 0.66`（`ring`）SSH 客户端、系统凭据保险库（Apple Keychain、Windows Hello、Linux Secret Service）、SSH Agent 与 FIDO2/YubiKey 提示、`ProxyJump` 与 HTTP/SOCKS5 代理、双栏 SFTP v3 文件管理器、拖放传输、`-L`/`-R`/`-D` 端口转发隧道与实时系统信息监控。
- **效率与外观插件**：命令面板与快速连接、递归分屏窗格、跨窗口命令广播、OSC 133 命令块、智能补全、SIMD 输出高亮、10 套明暗主题与 32 色实时调色板工坊、亚克力窗口特效、环境视觉隔离与底部状态栏。
- **6 目标平台 CI/CD 与打包**：支持 macOS（`arm64`/`x86_64` `.dmg`）、Windows（`x86_64`/`arm64` `.exe` 与 `.zip`）以及 Linux（`x86_64`/`arm64` `.AppImage`、`.deb`、`.rpm`、`.tar.gz`）多格式发布，并自动生成 `SHA256SUMS.txt` 与 `release-manifest.json`。
