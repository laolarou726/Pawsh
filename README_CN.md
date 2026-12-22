<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh 应用图标" src="assets/icons/pawsh-dark-1024.png" width="120" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>基于 Rust + GPUI Kit 1.1 (GPUI 0.3) 构建的高性能、模块化、跨平台 GPU 终端模拟器与纯 Rust 多协议 SSH 工作台。</strong>
  </p>

  <p>
    <img alt="Rust 1.100.1+" src="https://img.shields.io/badge/Rust-1.100.1%2B%20(Edition%202024)-orange?logo=rust" />
    <img alt="GPUI Kit 1.1 (GPUI 0.3)" src="https://img.shields.io/badge/UI-GPUI%20Kit%201.1%20(GPUI%200.3)-3b82f6" />
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="31 Built-in Plugins + WASM/Lua" src="https://img.shields.io/badge/Plugins-31%20Built--in%20%2B%20WASM%2FLua-10b981" />
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-blue" /></a>
  </p>

  <p>
    <a href="README.md">English</a> &nbsp;|&nbsp; <strong>简体中文</strong>
  </p>

  <p>
    <img src="assets/screenshots/hero-workspace.png" alt="Pawsh 工作台截图（Pawsh Obsidian 主题），展示 SSH 侧边栏、实时系统监控条、SIMD 输出高亮、CJK 与 TrueColor 渲染及底部状态栏" width="100%" />
  </p>
</div>

---

## 为什么选择 Pawsh？

大多数现代终端往往让用户在“简陋的轻量终端”与“臃肿的单体应用”之间二选一。**Pawsh** 在严格的 5 层、41-Crate Rust Workspace 架构上，将**零卡顿 GPU 终端微内核**、**31 个可独立启停的内置插件**以及**纯 Rust 沙箱化 WASM / Lua 外部插件运行时**融为一体：

- **零开销微内核架构：** 所有非核心能力——SSH、SFTP、SCP、端口转发隧道、串口、容器与 Kubernetes、Mosh、Telnet/原始 TCP、`tmux -CC`/无头终端复用器、分屏窗格、标签分组、命令面板、命令片段、输出触发器、会话录制与回放、终端搜索、小地图、多窗广播、OSC 133 命令块、智能补全、输出高亮、系统监控、完成通知、加密云同步、快捷键速查浮层、主题与配色工作室、亚克力/壁纸/着色器特效、环境视觉隔离、状态栏、平滑动效以及可选 AI 助手——均为独立可选插件。你可以在**偏好设置 → 插件**中实时热开关，通过 `--no-plugins` 以纯核心模式启动，或在编译期使用 `--no-default-features` 彻底剥离，获得零插件开销的纯粹原生 GPU 终端。
- **现代终端协议与超低尾延迟：** 后台独立线程执行 VTE 解析与有界 PTY I/O（`<= 4 MiB` 流控背压），通过增量写时复制快照（`16B Copy CompactCell` + `ArcSwap`）推送至完全隔离的窗格级 GPUI 实体，并由双层 GPU 渲染器高效绘制——原生支持 **Kitty / Sixel / iTerm2 内联终端图形**、精准**矢量盒绘图/盲文/Powerline 几何图形**、**编程连字与 OpenType 字体特性**、**Kitty 键盘协议（`CSI u`）+ `modifyOtherKeys`**、**DEC Mode 2026 同步输出**、**OSC 8 可点击超链接**以及原生**平台无障碍树**（Windows UIA、macOS NSAccessibility、Linux AT-SPI）。
- **100% 纯 Rust 多协议企业级技术栈：** 零 OpenSSL、libssh2、CMake 或 C 虚拟机依赖——基于 `russh 0.66`（`ring` 后端），原生集成操作系统凭据库、SSH Agent 与 FIDO2/YubiKey 物理触摸认证、多跳 `ProxyJump`、`ProxyCommand`、条件 `Match`、OpenSSH 证书与 `@cert-authority`/`@revoked`、X11 转发、`SetEnv`/`SendEnv`、内置 SSH 密钥管理器与 `ssh-copy-id`、6 款竞品主机导入器、流水线断点续传 SFTP v3、拖拽上传与 `-L`/`-R`/`-D` 隧道，同时内置 **串口**、**Docker / Podman / Kubernetes**、**Mosh**、**Telnet / 原始 TCP** 以及 **`tmux -CC` + 无头 Pawsh Mux** 传输协议。
- **可脚本化、安全可控与原生双语界面（`en` / `zh-CN`）：** 内置带身份鉴权的单实例本地 IPC 远程控制（`pawsh cli`）、零默认冲突的可自定义 `[keybindings]`、Vi 复制模式与快速选择提示、多行粘贴安全确认与 `PROD`/`STAGING` 高危命令拦截、零知识 Argon2id+HKDF+AEAD 加密凭据库与团队保险库同步，以及覆盖核心与全部 31 个内置插件的无锁 `ArcSwap` 双语热切换界面。

---

## 功能特性与界面截图

### 核心 GPU 终端引擎、现代协议与平台无障碍

即使禁用全部 31 个内置插件，以下核心能力仍始终可用：

- **后台线程 VTE 与现代终端协议（`pawsh-term`）：** 基于 `alacritty_terminal` + `vte`，支持 16/256 色与 24 位 TrueColor RGB、粗体/斜体/暗淡/下划线/双下划线/波浪下划线/删除线/反色、宽字符 CJK 与 ZWJ Emoji 对齐、原生多语言 IME 输入法组合（`EntityInputHandler`）、备用屏幕、括号粘贴、SGR 鼠标报告、**OSC 8 显式超链接与自动识别 URL / `文件:行:列` 可点击链接**（`Cmd`/`Ctrl`+点击，带协议白名单与直接 argv 安全调用）、**Kitty 键盘协议（`CSI u`）与 xterm `modifyOtherKeys`**、**VT 查询响应**（OSC 10/11/12 调色板查询、CSI 14t/16t/18t 几何尺寸查询、受策略控制的 **OSC 52 剪贴板读取** `禁用`/`询问`/`允许`）、**DEC Mode 2026 同步输出**、**OSC 9;4 进度条**（联动 Windows 任务栏 `ITaskbarList3` 进度指示）、**OSC 9 / 99 / 777 桌面通知**、OSC 0/2/7 标题与工作目录、OSC 133 语义标记及可配置回滚缓冲区（默认 10,000 行）。
- **内联终端图形与精准矢量几何图形：** 纯 Rust 解码 **Kitty 图形协议（`APC G`）**、**Sixel（`DCS q`）** 与 **iTerm2 内联图像（`OSC 1337;File=...`）**——内置纯 Rust PNG 解码器、防解压炸弹尺寸/内存上限及按会话有界 LRU 淘汰——直接合成至 `TerminalCanvas`，支持 `z_index` 分层与滚动视口裁剪；Unicode 盒绘图（`U+2500..=U+257F`）、块元素（`U+2580..=U+259F`）、阴影、盲文（`U+2800..=U+28FF`）与 Powerline（`U+E0B0..=U+E0B7`）全部采用单元格精准矢量绘制，彻底消除字体缝隙。
- **零卡顿并发管道与双层 GPU 画布（`SessionWorkerHandle` + `TerminalPaneView`）：**
  - 独立后台 Tokio 工作线程，配备 64 KiB Slab PTY 读取器、有界通道背压（`<= 4 MiB`）、自适应突发合并、32 KiB 协作式 UI 让步、`Term::damage()` 增量写时复制快照（`16B Copy CompactCell` + `Arc::ptr_eq` 不可变行身份校验）、SIMD `memchr` 回滚搜索以及无锁 `ArcSwap` 快照与输入编码。
  - 按窗格隔离 `Entity<TerminalPaneView>`，确保输出风暴、光标闪烁、选区拖拽与滚动操作永不触发工作台外框或其他窗格重绘。
  - **Tier 1（`AsciiDirect`）：** 零整形直接字形绘制（`window.paint_glyph`），依托预构建的 4×95 可打印 ASCII 图集，与 GPUI `ShapedLine` 实现 0px 基线误差对齐。
  - **Tier 2（`Shaped`）：** `RunStyleKey` 合并批处理、连续双列 CJK 整形、**编程字体连字与可配置 OpenType 特性**（`calt`、`liga`、`ss01`、`zero` 等）、抗滚动的内容哈希 LRU 行缓存（512 条）、PUA/图标/ZWJ 字素缓存（1,024 条）与亚像素平滑滚动。
- **交互效率、安全防护与窗口模式：**
  - **Vi / 复制模式**（`Cmd+Shift+Space` / `Ctrl+Shift+Space`：`hjkl`/词/行移动、字符/行/块可视选择、`/` 与 `?` 搜索、`y` 复制）与 **快速选择 / 提示模式**（`Cmd+Shift+O` / `Ctrl+Shift+O`：输入标签复制，`Shift+标签` 直接打开 URL、路径、Git SHA、IP 或 UUID）。
  - **粘贴安全与高危命令拦截：** 多行粘贴确认弹窗（支持弹窗内联编辑、“合并为单行粘贴”规范化与括号粘贴感知），以及在 `PROD` / `STAGING` 保护环境中按回车前的**高危命令拦截确认弹窗**。
  - **工作区与窗口体验：** 可排序的 **图标/Nerd Font → 英文等宽 → 中文/CJK → Emoji** 多字体回退链、4 种光标闪烁模式（**常亮**、**闪烁**、**淡入淡出**、**呼吸脉冲**）、交互式 **偏好设置 → 快捷键** 编辑器（`[keybindings]` 自定义覆盖与实时冲突检测）、可选开启的**工作区/会话恢复**（`workspace.json`）、**重新打开已关闭标签页**、**跨窗口实时标签拖出与合并**、**Quake 下拉速显窗**（``Ctrl+` ``）、**窗口置顶**、**系统托盘**、**提示音铃声**（`关闭`/`系统`/`自定义`）、外部 `config.toml` 与 `themes/*.toml` 文件热重载、`--cwd`/位置目录启动，以及单实例 **`pawsh cli`** 远程控制。
- **原生平台无障碍树：** 语义化 `A11yTree`、覆盖工具栏/抽屉/弹窗的确定性 `FocusTrapManager` 与键盘焦点遍历/焦点陷阱、`TerminalA11yAdapter`（视口 UTF-16/字符偏移映射与节流实时播报），以及面向 **Windows UIA**、**macOS NSAccessibility** 与 **Linux AT-SPI** 的纯 Rust 原生无障碍桥接。
- **极简原生外框与诊断工具：** 无边框 `38px` 标题栏（Windows/Linux 显示 `IconName::Pawsh` 品牌图标，macOS 预留交通灯空间）、核心标签栏、`+` 新建本地标签按钮、居中悬浮式 **偏好设置** 弹窗（`终端`、`快捷键`、`工作区`、`插件`、`关于` + 动态插件设置页）、OOBE 首次运行向导、内置 GitHub Releases 自动更新器（macOS 与 Windows，强制 SHA-256 校验）以及非阻塞轮转文件日志。

---

### 纯 Rust 企业级 SSH、SFTP 与多协议工作台

- **企业级 SSH 客户端（`pawsh.ssh`）：** 纯 Rust `russh 0.66`（`ring`，零 OpenSSL/libssh2/CMake）传输引擎，实时同步 `~/.ssh/config`（支持 `Include`、多跳 `ProxyJump`、**`ProxyCommand`**、条件 **`Match`**、**`CertificateFile`**、**`ForwardX11`**、**`SetEnv` / `SendEnv`**）、`~/.ssh/known_hosts` SHA-256 及 OpenSSH **`@cert-authority` / `@revoked`** 校验、HTTP CONNECT/SOCKS5 代理、可折叠 `264px` 侧边栏（活动会话、收藏、分组、标签、颜色标记与环境徽章）、主机编辑器与认证/主机密钥弹窗及快速连接提供者。
- **硬件级凭据安全、密钥管理器与 6 款竞品导入：** 原生对接 **Apple Keychain**、**Windows Hello 与凭据管理器** 及 **Linux Secret Service**——明文密码与私钥口令永不写入 TOML。支持统一 SSH Agent 自动发现（Windows OpenSSH 命名管道、1Password、PuTTY Pageant、Unix `$SSH_AUTH_SOCK`）、FIDO2/YubiKey 触摸认证弹窗、休眠唤醒与网络变化无缝重连、内置 **SSH 密钥管理器**（生成/查看 Ed25519/RSA/ECDSA 密钥 + 一键 **`ssh-copy-id`**），以及 **6 款竞品主机导入器**：**Termius**（JSON/CSV）、**Tabby**（`config.yaml`）、**MobaXterm**（`.mxtsessions`）、**Xshell**（`.xsh`）、**PuTTY**（`.reg` 与原生 Windows 注册表）和 **FinalShell**（JSON）。
- **SFTP 文件传输（`pawsh.sftp`）、拖拽 SFTP（`pawsh.scp`）与端口转发隧道（`pawsh.ssh_tunnels`）：**
  - 流水线式 SFTP v3 双栏文件管理器与传输队列（支持会话绑定右侧抽屉 `Cmd+Shift+E` / `Ctrl+Alt+E`、工作台标签页或独立窗口），具备**跟随终端工作目录（Follow CWD）**、远程文本/图片预览与外部编辑器**远程编辑自动回传**、**断点续传**、交互式**冲突解决弹窗**、**拖出下载**、递归**远程文件名/内容搜索**与按主机**书签**。
  - 将本地文件或文件夹直接拖拽至 SSH 窗格即可递归流水线 SFTP 上传（`pawsh.scp`）。
  - 本地转发（`-L`）、远程转发（`-R`）与动态 SOCKS5 代理（`-D`）管理（`pawsh.ssh_tunnels`），提供实时 RX/TX 流量计数、端口冲突提示及 `~/.ssh/config` 导入。
- **多协议原生传输（`pawsh.serial`、`pawsh.containers`、`pawsh.mosh`、`pawsh.telnet`、`pawsh.mux`）：**
  - **串口终端（`pawsh.serial`）：** 纯 Rust 跨平台 `COM` / `/dev/tty*` 自动发现，支持波特率/数据位/校验位/停止位/流控、实时 DTR/RTS 信号切换及标准 Hex+ASCII 视图。
  - **容器与 Kubernetes（`pawsh.containers`）：** 后台自动发现 **Docker**、**Podman** 与 **Kubernetes（`kubectl`）** 上下文和 Pod，支持交互式 `exec`、实时 `logs` 流、侧边栏（`Cmd+Alt+D` / `Ctrl+Alt+D`）与快速连接（`docker://`、`podman://`、`k8s://`）。
  - **Mosh（`pawsh.mosh`）：** Mobile Shell UDP 漫游连接封装，支持 Windows WSL 回退、配置文件管理（`Cmd+Alt+M` / `Ctrl+Alt+M`）与内置**本地预测回显引擎**。
  - **Telnet 与原始 TCP（`pawsh.telnet`）：** 纯 Rust RFC 854 IAC / NAWS / TTYPE / SGA / ECHO / BINARY 协议状态机与原始 TCP 套接字（`telnet://`、`tcp://`），支持本地回显切换与 Hex 视图。
  - **终端复用器（`pawsh.mux`）：** iTerm2 风格 **`tmux -CC`** 控制模式集成（将 tmux 布局原生映射为 Pawsh 窗格）及纯 Rust 无头持久化 **`pawsh-mux-server`** 客户端/服务端复用引擎（`Cmd+Alt+X` / `Ctrl+Alt+X`、`tmux-cc://`、`mux://`）。

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Rosé Pine 主题下的 SSH 侧边栏与 SSH 安全设置，展示 Windows Hello 与凭据管理器、凭据策略开关以及 SSH Agent 自动发现" width="100%" />
</p>

---

### 开发者效率、自动化与可选 AI 套件

- **命令面板与快速连接（`pawsh.command_palette`）：** Raycast 风格 `560px` 全局检索弹窗（`Cmd+K` / `Ctrl+Shift+K`），模糊搜索所有已启用的核心/插件命令、全部传输协议的快速连接目标以及命令片段。
- **空间分屏窗格（`pawsh.split_panes`）与标签分组（`pawsh.tabs`）：**
  - 递归水平/垂直二分屏，支持拖拽分割线、方向焦点切换（`Ctrl+Shift+方向键`）、键盘调尺寸（`Alt+Shift+方向键`）、一键均分（`Cmd/Ctrl+Alt+=`）、方向与循环交换窗格、**拆分窗格为独立标签页**（`Cmd/Ctrl+Alt+Shift+T`）、最大化缩放及禁用时平滑提升为独立标签页。
  - Chrome 风格可折叠彩色标签分组、固定标签、弹性拖拽排序、右键菜单、独立会话水印、未读输出徽章以及左侧**标签树侧边栏**（`Cmd+Alt+B` / `Alt+Shift+B`）。
- **命令片段（`pawsh.snippets`）、输出触发器（`pawsh.triggers`）与会话录制（`pawsh.recorder`）：**
  - **命令片段库（`pawsh.snippets`）：** 文件夹层级管理的命令模板库，支持内置上下文变量（`{{host}}`、`{{user}}`、`{{cwd}}`、`{{session}}`、`{{date}}`、`{{time}}`）、交互式参数弹窗（`{{var|提示|默认值}}`）以及 **插入 / 执行 / 广播执行** 三种模式（`Cmd/Ctrl+Shift+S`、`Cmd/Ctrl+Alt+K`）。
  - **输出触发器（`pawsh.triggers`）：** 微秒级无锁 Aho-Corasick + `RegexSet` 匹配引擎，支持 Expect 风格自动发送 `SendText`（内置冷却、限流、连续自动发送上限与单次触发防环护栏）、`Notify`、`HighlightBadge`、`OverrideEnvPreset` 与 `ToggleSessionLogging`（`Cmd/Ctrl+Alt+G`）。
  - **会话录制与脱敏日志（`pawsh.recorder`）：** 一键导出 `.txt`、`.ans` 与带样式的 `.html` 终端记录；按主机策略实时流式自动记日志，并在落盘前通过内置+自定义正则**自动脱敏敏感凭据**（AWS 密钥、Bearer/JWT、PAT、键值密文与多行 PEM 私钥）；支持 **Asciinema v2（`.cast`）** 录制（`Cmd/Ctrl+Alt+R`）与内置 GPU **回放查看器**（`Cmd/Ctrl+Alt+Shift+R`，含进度拖动、0.5×–4× 倍速与标记跳转）。
- **终端搜索（`pawsh.search`）、小地图（`pawsh.minimap`）、命令块（`pawsh.command_blocks`）、本地与远程智能补全（`pawsh.intellisense`）、输出高亮（`pawsh.highlighter`）、命令广播（`pawsh.broadcast`）、系统监控（`pawsh.telemetry`）、通知（`pawsh.notifications`）与快捷键浮层（`pawsh.shortcuts_hud`）：**
  - SIMD 加速增量控制台搜索（`Cmd+F` / `Ctrl+Shift+F`）配合 GPU 绘制的采样滚屏小地图（`pawsh.minimap`）。
  - 基于 OSC 133 的语义命令块装订线、退出码、耗时、折叠/展开、快速复制、托管式 Shell 自动配置，以及在启用 `pawsh.ai` 时于失败命令块上按需显示的 **AI 诊断修复** 按钮。
  - 异步非阻塞**终端智能补全**（`Ctrl+Space`），结合 CLI 规范库、多 Shell 历史、提示符工作目录本地路径，以及通过活动 SSH 会话获取的**远程 SSH 目录与 Shell 历史补全**。
  - 双层 Aho-Corasick + `RegexSet` 输出高亮、跨窗口命令广播（`Cmd+Shift+B` / `Ctrl+Alt+B`）、本地与 SSH 实时系统监控条、长耗时命令完成及 OSC 9/99/777 原生桌面通知，以及长按修饰键唤醒的**快捷键速查浮层**（`Cmd+/` / `Ctrl+Alt+/`）。
- **可选 BYOK AI 助手（`pawsh.ai` — 默认关闭）：** 默认处于**关闭状态**（`enabled_by_default: false`），未显式开启时零网络请求、零监听、零运行时开销。纯 Rust 客户端支持 **OpenAI**、**Anthropic**、**Google Gemini**、**OpenAI 兼容自定义端点**与**本地 Ollama**。API Key 仅存于系统凭据库（`Zeroizing<String>`），且 **绝不自动执行任何命令**——每条生成指令或错误修复均以预览卡片呈现，提供**插入提示符**（自动剥离回车换行、永不自动回车）、**复制**或两步显式确认**执行**（并在 `PROD`/`STAGING` 环境下强制弹出高风险确认横幅）。

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Tokyo Night 主题下的命令面板与快速连接弹窗，展示 SSH 主机与核心命令模糊搜索" width="100%" />
</p>

---

### 主题、配色工作室、亚克力、壁纸、着色器与环境视觉隔离

- **主题、5 款社区导入器与 32 槽位配色工作室（`pawsh.themes`）：** 内置 10 款精选深/浅色主题（**Pawsh Obsidian**、**Pawsh Porcelain**、**Tokyo Night**、**Tokyo Night Day**、**Catppuccin Mocha**、**Catppuccin Latte**、**Dracula**、**Nord**、**Rosé Pine**、**Gruvbox Dark**），内置 **5 款纯 Rust 社区主题导入器**（**iTerm2 `.itermcolors`**、**Alacritty TOML**、**Kitty `.conf`**、**Base16 YAML**、**Windows Terminal JSON**）并自动推导符合 WCAG 2.1 AA 对比度的界面色彩；支持**跟随系统外观**深浅自动切换、支持外部热重载的 `themes/*.toml` 持久化、快速主题切换器（`Cmd+Alt+T` / `Ctrl+Alt+T`）以及带实时 WCAG 评级的 32 槽位 Hex/RGB/HSL 调色器。
- **窗口特效、自定义壁纸与视觉着色器（`pawsh.window_effects`）：** 支持系统原生 **亚克力 / Vibrancy 毛玻璃**（线性光照双尺度生动模糊）、**透明** 与 **纯色不透明** 背景模式（`Cmd+Alt+U` / `Ctrl+Alt+U`）、实时窗口/框架透明度滑块、终端内边距、焦点光晕、非焦点窗格暗化、**自定义背景壁纸**（`Cover`/`Contain`/`Fill`/`Tile`/`Center`、透明度、模糊度与色调叠层）以及可选 GPU **视觉着色器预设**（`Subtle CRT`、`Soft Bloom`、`Cursor Trail`）。禁用插件后自动恢复为纯色不透明表面且零开销。
- **环境视觉隔离与高危命令防护（`pawsh.env_isolation`）：** 为 **PROD**、**STAGING**、**DEV**、**TESTING**、**SANDBOX** 及自定义主机通配符规则配置专属顶部栏染色、高亮边框、低干扰水印、窗格徽章以及**高危命令拦截护栏**。
- **状态栏（`pawsh.status_bar`）与平滑动效（`pawsh.motion`）：** 极简 `26px` 底部状态栏承载会话状态、OSC 9;4 进度指示、网格尺寸、缩放重置与插件段；解析式弹簧/缓动动效引擎提供 5 档性能预设（`Ultra`、`Balanced`、`Low-End PC`、`Minimal`、`Off`）、悬停微交互、亚像素平滑滚动，并自动尊重系统 `reduce_motion` 无障碍设置。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Pawsh Porcelain 浅色主题及 10 款精选主题目录与跟随系统外观开关" />
      <p align="center"><sub><strong>主题目录（浅色模式）</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="Catppuccin Mocha 主题下的 32 槽位实时配色工作室，展示 Hex/RGB/HSL 滑块、WCAG 对比度徽章与 ANSI 调色板" />
      <p align="center"><sub><strong>32 槽位实时配色工作室</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### 通用插件平台、沙箱化外部插件、加密保险库同步与原生双语界面

- **实时插件生命周期管理（`偏好设置 → 插件`）：** 无需重启即可实时启停全部 **31 个内置插件**（`pawsh.ai` 默认关闭），或一键切换至 **全部禁用（纯核心模式）**。具备故障隔离能力的 `PluginHost` 会在禁用插件时自动清理其钩子、观察器、命令、服务、翻译词条与快捷键，不留任何悬空状态。
- **沙箱化 WASM & Lua 外部插件生态（`crates/pawsh-plugin-runtime`）：** 将第三方插件放入 `<config_dir>/plugins/external/<plugin>/` 目录，配合 `plugin.toml` 清单与 **WebAssembly（`.wasm`）** 二进制或 **Lua（`.lua`）** 脚本即可加载。由 Pawsh 100% 纯 Rust 燃料计量虚拟机运行（零 C / wasmtime / mlua 依赖），具备严格的 `PluginCapabilities` 权限校验、内存与调用深度上限、故障隔离以及基于 mtime+SHA-256 的自动热重载。
- **零知识加密凭据库与团队保险库同步（`pawsh.cloud_sync`）：** 客户端侧采用 **Argon2id + 域隔离 HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305** Vault v2 加密，将配置、自定义主题、可选 SSH 凭据与密钥对、命令片段及触发器安全同步至 **GitHub Gist**、**WebDAV**、**S3 兼容存储**或**本地/网盘同步目录**——内置**字段级冲突对比合并界面**、有界**加密历史版本回滚**以及**共享团队保险库**（`ReadOnly` / `ReadWrite`）。
- **原生双语国际化（`en` / `zh-CN`）：** 基于无锁 `ArcSwap<I18nSnapshot>` 的翻译注册表，覆盖核心与全部 31 个内置插件，支持 **跟随系统**、**English** 与 **简体中文** 实时热切换（并支持 `PAWSH_LOCALE` 环境变量覆盖）。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Dracula 主题下的插件管理器，展示按插件实时热开关及全部启用/全部禁用控制" />
      <p align="center"><sub><strong>插件管理器（按插件实时热开关）</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Nord 主题下的简体中文界面，展示多字体回退链编辑器与 SSH 侧边栏" />
      <p align="center"><sub><strong>简体中文界面与多字体回退链</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## 内置可切换插件（共 31 个）

每个内置插件均可在 **偏好设置 → 插件** 中实时开关，也可通过 `crates/pawsh-app/Cargo.toml` 中的 Cargo feature flag 在编译期单独排除（除 **`pawsh.ai`** 默认关闭需手动开启外，其余均默认启用）：

| 插件名称 | 插件 ID | Cargo Feature | 分类 | 功能简介 |
| :--- | :--- | :--- | :--- | :--- |
| **SSH 客户端** | `pawsh.ssh` | `plugin-ssh` | 传输 | 纯 Rust `russh 0.66` 传输、实时 `~/.ssh/config`（`ProxyJump`/`ProxyCommand`/`Match`/OpenSSH 证书/X11/`SetEnv`/`SendEnv`）、`known_hosts` + `@cert-authority`/`@revoked`、系统凭据库、Agent 与 FIDO2、密钥管理器与 `ssh-copy-id`、6 款竞品导入、自动重连与 `264px` 侧边栏。 |
| **SFTP 文件传输** | `pawsh.sftp` | `plugin-sftp` | 传输 | 流水线 SFTP v3 双栏管理器与传输队列（抽屉、标签页或独立窗口），支持跟随终端目录、远程预览/编辑自动上传、断点续传、冲突弹窗、拖出下载、远程搜索与书签。 |
| **拖拽 SFTP 上传** | `pawsh.scp` | `plugin-scp` | 传输 | 将本地文件与文件夹拖拽到 SSH 窗格直接通过流水线 SFTP 递归上传。 |
| **SSH 端口转发隧道** | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | 传输 | 管理本地（`-L`）、远程（`-R`）及动态 SOCKS5（`-D`）转发，带实时 RX/TX 流量计数与端口冲突提示。 |
| **串口终端** | `pawsh.serial` | `plugin-serial` | 传输 | 纯 Rust 跨平台 `COM` / `/dev/tty*` 串口传输，支持自动发现、波特率/校验/流控、实时 DTR/RTS 切换与 Hex+ASCII 视图。 |
| **容器与 Kubernetes** | `pawsh.containers` | `plugin-containers` | 传输 | 自动发现 Docker（`docker://`）、Podman（`podman://`）与 Kubernetes Pod（`k8s://`），支持交互式 `exec` 与实时 `logs` 流。 |
| **Mosh 漫游连接** | `pawsh.mosh` | `plugin-mosh` | 传输 | Mobile Shell（`mosh://`）UDP 漫游传输封装，支持 Windows WSL 回退、配置管理与本地预测回显引擎。 |
| **Telnet 与原始 TCP** | `pawsh.telnet` | `plugin-telnet` | 传输 | 纯 Rust RFC 854 Telnet（`telnet://`，支持 IAC/NAWS/TTYPE 协商）与原始 TCP（`tcp://`），带本地回显与 Hex 视图。 |
| **终端复用器** | `pawsh.mux` | `plugin-mux` | 传输 | iTerm2 风格 `tmux -CC` 控制模式原生窗格映射（`tmux-cc://`）与纯 Rust 无头持久化 `pawsh-mux-server` 复用引擎（`mux://`）。 |
| **分屏窗格** | `pawsh.split_panes` | `plugin-split-panes` | 布局 | 递归二分屏、拖拽分割线、方向聚焦/缩放/交换、均分、拆分为独立标签、窗格缩放，禁用时安全提升为独立标签页。 |
| **命令面板** | `pawsh.command_palette` | `plugin-command-palette` | 导航 | Raycast 风格 `560px` 全局检索弹窗，模糊搜索已启用命令、全传输协议快速连接目标与命令片段。 |
| **标签分组与标签树** | `pawsh.tabs` | `plugin-tabs` | 导航 | 可折叠彩色标签分组、固定标签、弹性拖拽排序、右键菜单、独立会话水印、未读提醒与左侧标签树侧边栏。 |
| **快捷键速查浮层** | `pawsh.shortcuts_hud` | `plugin-shortcuts-hud` | 导航 | 长按修饰键或快捷键呼出的毛玻璃浮层，实时预览全部核心与已启用插件快捷键（同步用户自定义覆盖）。 |
| **命令片段库** | `pawsh.snippets` | `plugin-snippets` | 工具 | 文件夹层级命令模板库，支持上下文/交互式 `{{var}}` 变量替换、模糊检索及插入/执行/广播模式（支持云同步）。 |
| **输出触发器** | `pawsh.triggers` | `plugin-triggers` | 工具 | 微秒级 Aho-Corasick + `RegexSet` Expect 自动化引擎（带防环护栏的 `SendText`、`Notify`、`HighlightBadge`、`OverrideEnvPreset`、`ToggleSessionLogging`）。 |
| **会话录制与导出** | `pawsh.recorder` | `plugin-recorder` | 工具 | 一键导出 `.txt`/`.ans`/`.html` 记录、按主机流式自动日志与落盘前敏感信息脱敏、Asciinema v2（`.cast`）录制及内置 GPU 回放查看器。 |
| **终端内容搜索** | `pawsh.search` | `plugin-search` | 工具 | SIMD 加速增量滚屏搜索，支持视口高亮、正则表达式、全词匹配与结果跳转。 |
| **命令广播** | `pawsh.broadcast` | `plugin-broadcast` | 工具 | 跨标签页与跨窗口多选终端窗格，通过统一输入栏同步广播指令。 |
| **命令块（OSC 133）** | `pawsh.command_blocks` | `plugin-command-blocks` | 工具 | 语义命令块装订线、退出码、耗时、折叠/展开、复制操作、托管 Shell 自动集成及可选 AI 诊断修复按钮。 |
| **智能补全** | `pawsh.intellisense` | `plugin-intellisense` | 工具 | 异步跟随光标补全弹窗，支持 CLI 规范、多 Shell 历史、提示符本地 CWD 路径及远程 SSH 目录与历史补全。 |
| **系统信息监控** | `pawsh.telemetry` | `plugin-telemetry` | 工具 | 本地与 SSH 远程 CPU、内存、网络 RX/TX、负载与运行时长实时监控条（顶部栏、底部栏或状态栏）。 |
| **命令完成通知** | `pawsh.notifications` | `plugin-notifications` | 工具 | 长耗时命令完成及 OSC 9/99/777 终端告警原生桌面通知，支持点击直接聚焦对应会话。 |
| **加密云同步与团队库** | `pawsh.cloud_sync` | `plugin-cloud-sync` | 工具 | 零知识 Argon2id+HKDF+AEAD Vault v2 加密同步（GitHub Gist、WebDAV、S3、本地目录），支持配置/凭据/密钥/片段/触发器同步、字段级冲突合并、版本回滚与团队保险库。 |
| **AI 助手 *（可选）*** | `pawsh.ai` | `plugin-ai` | 工具 | **默认关闭。** 零开销 BYOK AI 助手（OpenAI、Anthropic、Gemini、OpenAI 兼容、Ollama），密钥仅存于系统凭据库，严格遵循永不自动执行预览与 `PROD`/`STAGING` 二次确认护栏。 |
| **主题与配色工作室** | `pawsh.themes` | `plugin-themes` | 外观 | 10 款深/浅精选主题、5 款社区导入器（`.itermcolors`、Alacritty、Kitty、Base16、Windows Terminal）、跟随系统切换、实时 `themes/*.toml`、快速切换器与 32 槽位 WCAG 调色器。 |
| **窗口特效与着色器** | `pawsh.window_effects` | `plugin-window-effects` | 外观 | 系统原生亚克力/透明/纯色模式、自定义壁纸、GPU 着色器预设（`Subtle CRT`、`Soft Bloom`、`Cursor Trail`）、透明度、内边距、焦点光晕与非焦点窗格暗化。 |
| **环境视觉隔离** | `pawsh.env_isolation` | `plugin-env-isolation` | 外观 | 为 `PROD`/`STAGING`/`DEV`/`TESTING`/`SANDBOX` 及自定义主机规则提供顶部栏染色、边框高亮、水印、徽章与高危命令拦截护栏。 |
| **输出高亮** | `pawsh.highlighter` | `plugin-highlighter` | 外观 | 双层 Aho-Corasick + `RegexSet` 关键字与正则高亮，内置 4 组预设并支持热更新。 |
| **滚动条与小地图** | `pawsh.minimap` | `plugin-minimap` | 外观 | GPU 绘制的采样滚屏小地图，带视口定位与实时搜索匹配标记。 |
| **平滑动效** | `pawsh.motion` | `plugin-motion` | 外观 | 解析式弹簧、缓动曲线、5 档性能预设（`Ultra`–`Off`）、悬停微交互、亚像素平滑滚动与 30fps 呼吸光标（自动尊重系统 `reduce_motion`）。 |
| **状态栏** | `pawsh.status_bar` | `plugin-status-bar` | 外框 | 极简 `26px` 底部工作区状态栏，承载会话状态、OSC 9;4 进度指示、网格尺寸、缩放重置与插件段。 |

> **外部 WASM / Lua 插件生态（`external-plugins` Cargo feature）：** 除上述 31 个内置插件外，`crates/pawsh-plugin-runtime` 支持从 `<config_dir>/plugins/external/` 动态加载并热重载沙箱化的第三方 WebAssembly（`.wasm`）与 Lua（`.lua`）插件；目录为空时零开销，使用 `--no-default-features` 构建时零编译耦合。

---

## 性能基准亮点（Apple M3 Pro — 优化前后对比）

通过 Criterion（`--baseline before`）、受控 `TrackingAlloc` 分配统计与 Release 真实 PTY 压测测得（全部 41 项基准测试报告见 [`docs/benchmarks.md`](docs/benchmarks.md)）：

| 负载场景 | 优化前 | 优化后 | 提升幅度 |
| :--- | :---: | :---: | :---: |
| 4 窗格快照克隆（`200×60`） | `153.70 µs`（`1.92 MB`） | **`15.81 ns`（`0 B`）** | **快 9,719×** |
| 空闲光标闪烁准备（`200×60` / `4× 100×30`） | `169.2 µs` / `260.1 µs` | **`254.5 ns` / `541.1 ns`** | **快 665× / 481× · 0 分配** |
| 120Hz 高竞争 UI 快照读取（`p99`） | `707.4 µs` | **`1.08 µs`** | **尾延迟降低 655×** |
| 60Hz 高竞争输入编码（`p99`） | `960.0 µs` | **`6.50 µs`** | **尾延迟降低 148×** |
| 单行脏区域画布准备（`200×60`） | `169.67 µs`（`60` 次整形） | **`1.28 µs`（`0` 次整形）** | **快 132× · 内存少 270×** |
| 单行滚动像素准备（`200×60`） | `170.06 µs`（`60` 次整形） | **`2.37 µs`（`0` 次整形）** | **快 71.7× · 59/60 LRU 命中** |
| 31.3 MiB 真实 PTY 洪峰（吞吐 / 队列峰值） | `4.21 MiB/s` · `29.76 MiB` | **`47.92 MiB/s` · `0.15 MiB`** | **快 11.4× · 内存少 198×** |
| 5 万行回滚搜索（忽略大小写） | `27.15 ms` | **`5.54 ms`** | **快 4.90×（SIMD `memchr`）** |

---

## Workspace 架构

严格的 5 层无环 Cargo Workspace（**共 41 个 Crate**：10 个 `crates/*` 核心/基础/应用 Crate + 31 个第 3 层内置插件 Crate，Rust Edition `2024`，100% 纯 Rust 供应链）：

| 层级 | Crate | 职责 |
| :--- | :--- | :--- |
| **0 — 领域核心** | `crates/pawsh-core` | 零 UI 内核：`CompactCell`（16B `Copy`）、`TerminalRow`、`TerminalSnapshot`、`LayoutNode`（含空间操作）、`InlineImageData` / `VisibleImagePlacement`、`ThemePalette`、`SurfaceStyle`、`SessionTarget`、`SessionTransport`、无锁 `I18nRegistry`（`en` / `zh-CN`）、非阻塞轮转日志原语、`EnvironmentVisualStyle` 与 `RowHighlighter` 契约。 |
| **1 — 运行时与契约** | `crates/pawsh-config`、`crates/pawsh-plugin-api`、`crates/pawsh-term`、`crates/pawsh-ssh` | 原子 TOML 配置、`[keybindings]`/`[window]`/`[workspace]`、外部配置热重载监听与旧版 v0 自动迁移；故障隔离 `PluginHost` + 类型化 `ServiceRegistry` + `WorkspaceHub` + 观察器/同步/片段/命令拦截契约；高速 VTE + 现代协议 + 内联图形解析 + Vi/Hints + `ObserverHub` + 文本/Asciinema 导出 + `SessionWorkerHandle`；纯 Rust SSH 栈（`russh`、`ProxyJump`/`ProxyCommand`/`Match`/证书/X11、系统凭据库、Agent/FIDO2、密钥管理器、6 款导入器、断点续传 SFTP v3、SCP、隧道、远程智能补全与监控）。 |
| **2 — GPUI 基础库、UI 外观层与外部插件运行时** | `crates/pawsh-motion`、`crates/pawsh-components`、`crates/pawsh-ui`、`crates/pawsh-plugin-runtime` | 解析式弹簧/缓动动效与平滑滚动引擎（`pawsh-motion`）；独立 GPUI Kit 1.1（`gpui-component`）组件库、亚克力毛玻璃与无障碍扩展属性（`pawsh-components`）；`ResolvedTheme`（`[Hsla; 256]` 查找表）、41 个内嵌 SVG 图标、窗口框架、系统强调色监听、`UiPlugin`/`UiExtensionRegistry` 与原生 Windows UIA / macOS NSAccessibility / Linux AT-SPI 无障碍树（`pawsh-ui`）；纯 Rust 沙箱化 WASM + Lua 外部插件运行时（`pawsh-plugin-runtime`，零 UI 依赖）。 |
| **3 — 内置插件层** | `plugins/pawsh-plugin-*`（**共 31 个**） | 完全自包含、可独立启停的插件 Crate，涵盖多协议传输（SSH、SFTP、SCP、隧道、串口、容器、Mosh、Telnet、复用器）、布局与导航（分屏、命令面板、标签分组、快捷键浮层）、效率与自动化（命令片段、输出触发器、会话录制、搜索、广播、命令块、智能补全、系统监控、通知、加密云同步、可选 AI）、外观（主题、窗口特效、环境隔离、输出高亮、小地图、动效）与外框（状态栏）。 |
| **4 — 应用外壳** | `crates/pawsh-app` | 薄组合根（`main.rs` + feature-gated `bootstrap.rs`）、鉴权单实例 IPC 服务端/客户端（`ipc/`）与 `pawsh cli`、`ExternalPluginHost` 桥接、`SessionObserverBridge`、多窗口 `WorkspaceHub`、`TerminalPaneView`（双层画布 + 矢量字形 + 内联图形合成 + 壁纸/着色器 + 超链接 + Vi/Hints + 粘贴防护）、`CommandGuard`、窗口模式（Quake/置顶/托盘/铃声）、核心偏好设置弹窗（`终端`、`快捷键`、`工作区`、`插件`、`关于`）、OOBE、自动更新器与轻量 `PawshWorkbench`。 |

深入阅读：
- [架构总览（`docs/architecture.md`）](docs/architecture.md)
- [通用插件 API 指南（`docs/plugin-api.md`）](docs/plugin-api.md)
- [性能基准与压测报告（`docs/benchmarks.md`）](docs/benchmarks.md)
- [视觉设计规范（`docs/design-spec.md`）](docs/design-spec.md)

---

## 安装、系统集成与源码构建

### 包管理器与预编译发行版

GitHub Releases 提供各平台安装包与便携归档（`.dmg`、`.exe`、`.zip`、`.AppImage`、`.deb`、`.rpm`、`.tar.gz` 及 `SHA256SUMS.txt`），同时在 [`packaging/`](packaging/) 中维护自动化包管理器清单：

| 平台 | 分发渠道 | 清单文件 / 包标识 |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb)（`cask "pawsh"`） |
| **Windows** | Winget | [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml)（`Pawsh.Pawsh`） |
| **Windows** | Scoop | [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json)（`pawsh`） |
| **Linux (Arch)** | AUR | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD)（`pawsh-bin`） |
| **Linux (通用)** | Flatpak | [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml)（`io.github.pawsh.Pawsh`） |

### 系统文件管理器右键菜单（“在此处打开 Pawsh”）

- **Windows 资源管理器：** 内置于 Inno Setup 双语安装向导的可选安装项（[`packaging/windows/pawsh.iss`](packaging/windows/pawsh.iss)，自动调用 `pawsh --cwd "%V"`）。
- **macOS 访达快速操作（“New Pawsh Tab at Folder”）：**
  ```bash
  ./packaging/macos/install-finder-service.sh
  ```
- **Linux 桌面、GNOME Nautilus、KDE Dolphin 与 Xfce Thunar：**
  ```bash
  ./packaging/linux/install-context-menu.sh --all
  ```

### 从源码构建、测试与打包

#### 环境依赖

- **Rust 工具链：** Rust `1.100.1+`（由 [`rust-toolchain.toml`](rust-toolchain.toml) 固定）。
- **macOS：** Xcode Command Line Tools（`xcode-select --install`）。
- **Windows：** 安装了 MSVC C++ 工作负载的 Visual Studio Build Tools（零 OpenSSL / libssh2 / CMake 依赖）。
- **Linux：** Wayland/X11 + Vulkan/fontconfig 开发头文件（`libxkbcommon-dev`、`libwayland-dev`、`libxcb1-dev`、`libfontconfig1-dev`、`libvulkan-dev`）。

#### 常用命令

```bash
# 完整构建并运行（含全部 31 个内置插件 + WASM/Lua 外部插件运行时）
cargo run -p pawsh-app --bin pawsh

# Release 优化构建
cargo build --release -p pawsh-app --bin pawsh

# 纯核心运行时模式（禁用所有插件，可随时在“偏好设置 -> 插件”中重新启用）
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# 纯核心编译期构建（不编译任何 SSH、外部运行时或插件 crate）
cargo run -p pawsh-app --no-default-features --bin pawsh

# 自定义编译期插件子集（例如仅保留分屏、主题与状态栏）
cargo run -p pawsh-app --no-default-features --features "plugin-split-panes,plugin-themes,plugin-status-bar" --bin pawsh

# 运行全 41-Crate Workspace 测试（需安装 `cargo-nextest`：`cargo install cargo-nextest --locked` 或预编译二进制）、文档测试与 Clippy 检查
cargo nextest run --workspace                  # 别名：cargo test-all
cargo nextest run -p pawsh-app --no-default-features  # 别名：cargo test-core
cargo test --doc --workspace
cargo lint        # 别名：cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo lint-core   # 别名：cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings

# 运行 Criterion 基准测试与 Release PTY 压测（详见 docs/benchmarks.md）
cargo bench -p pawsh-term --bench engine_bench
cargo bench -p pawsh-app --bench render_prep_bench
cargo nextest run --release -p pawsh-term --test stress_tests --no-capture --test-threads=1
```

#### 打包与平台图标

```bash
# macOS .app 应用包（含自适应浅/深色 Assets.car 与 AppIcon.icns）
./scripts/bundle-macos.sh

# Linux Freedesktop hicolor 图标与 .desktop 启动器
./scripts/install-linux-icons.sh
```

> 在 Windows 上，`crates/pawsh-app/build.rs` 会自动将 `assets/icons/windows/pawsh.ico` 嵌入 `pawsh.exe`。

---

### 远程控制 CLI（`pawsh cli`）与单实例 IPC

每个运行中的 Pawsh GUI 实例均会启动带身份校验的本地 IPC 服务（macOS/Linux 使用 `0600` 权限 Unix 域套接字 + 256 位随机令牌；Windows 使用同用户隔离的 Named Pipe / 鉴权本地通道），方便脚本、编辑器与文件管理器直接操控终端而无需拉起额外 GUI 进程：

```bash
# 在运行中的 Pawsh 实例内打开新窗口或新标签页
pawsh cli new-window --cwd /srv/project
pawsh cli new-tab --cwd /srv/project --profile "PowerShell" --cmd "git status"

# 程序化分屏并向指定会话发送/读取终端文本
pawsh cli split-pane --direction right --cwd /srv/project --session <id>
pawsh cli send-text --session <id> "cargo test"
pawsh cli send-text --session <id> --no-newline "ls -la"
pawsh cli get-text --session <id> --scrollback --lines 200

# 查询活动会话、聚焦窗格或实时切换主题
pawsh cli list-sessions --json
pawsh cli focus-session <id>
pawsh cli set-theme tokyo-night
```

### 启动 CLI 参数与环境变量

| 参数 / 环境变量 | 所属模块 | 说明 |
| :--- | :--- | :--- |
| `[DIR]`、`--cwd <dir>`、`--working-directory <dir>` | 核心 | 在指定目录 `<dir>` 中启动初始本地 Shell（显式 `--cwd` 优先于位置参数 `[DIR]`）。 |
| `--cmd <command>` | 核心 | 在启动时的本地 Shell 中自动执行初始命令。 |
| `--reuse-instance` / `--new-instance` | 核心 | 通过本地 IPC 将启动请求（`new-tab` / `new-window`）转发到已运行的 Pawsh 实例，或强制启动独立新实例。 |
| `--no-plugins`, `--safe-mode` | 核心 | 禁用全部插件启动（纯核心终端模式）。 |
| `--enable-plugin <id>` | 核心 | 仅本次启动强制启用指定插件。 |
| `--disable-plugin <id>` | 核心 | 仅本次启动强制禁用指定插件。 |
| `--open-settings` | 核心 | 启动时打开偏好设置弹窗。 |
| `--settings-tab <slug>` | 核心 | 启动时直接打开指定设置页（`terminal`、`keybindings`、`workspace`、`plugins`、`about`、`themes`、`colors`、`acrylic`、`motion`、`minimap`、`highlighter`、`intellisense`、`command_blocks`、`telemetry`、`tabs`、`search`、`notifications`、`cloud_sync`、`shortcuts_hud`、`triggers`、`recorder`、`ai`、`ssh`、`env_isolation`、`ssh_tunnels`、`scp`、`sftp`、`serial`、`telnet`、`containers`、`mosh`、`mux`）。 |
| `--oobe` / `--skip-oobe` | 核心 | 启动时强制打开或跳过首次运行设置向导（OOBE）。 |
| `--no-update-check` | 核心 | 本次启动禁用后台自动检查 GitHub Releases 更新（macOS / Windows）。 |
| `--theme <id>` | `pawsh.themes` | 覆盖启动主题（如 `pawsh-obsidian`、`pawsh-porcelain`、`tokyo-night`、`catppuccin-latte`、`dracula`、`nord`）。 |
| `--backdrop <mode>` | `pawsh.window_effects` | 覆盖窗口背景模式（`acrylic` \| `transparent` \| `opaque`）。 |
| `--opacity <f32>` | `pawsh.window_effects` | 覆盖窗口不透明度（`0.45..=1.0`）。 |
| `--reduce-motion` | `pawsh.motion` | 本次会话强制启用减弱动效（0ms 瞬时过渡）。 |
| `--motion-preset <preset>` | `pawsh.motion` | 覆盖动效性能预设（`ultra` \| `balanced` \| `low_end` \| `minimal` \| `off`）。 |
| `--open-sidebar` / `--no-sidebar` | `pawsh.ssh` | 启动时强制显示或隐藏 SSH 与会话侧边栏。 |
| `--open-quick-connect` | `pawsh.command_palette` | 启动时打开命令面板 / 快速连接弹窗。 |
| `-V`, `--version` / `-h`, `--help` | 核心 + 插件 | 打印版本号或核心及已注册插件的 CLI 选项并退出。 |
| `PAWSH_LOCALE` | 核心（环境变量） | 当 `ui.locale` 设为“跟随系统”时，覆盖系统区域检测（`en`、`zh-CN`）。 |
| `PAWSH_LOG_FORMAT` | 核心（环境变量） | 结构化日志输出格式（`text` \| `json`；默认为 `text`）。JSON 格式包含当前 span 与 span 列表元数据。 |
| `PAWSH_LOG_STDERR` | 核心（环境变量） | 控制是否将日志同步输出到 `stderr`（`1`/`true`/`yes`/`on` 或 `0`/`false`/`no`/`off`；Debug 默认开启，Release 默认关闭）。 |

---

## 快捷键

在 **macOS** 上，工作台快捷键统一使用 `Cmd`，避免抢占 Shell 的 `Ctrl+A..Z`。在 **Windows 与 Linux** 上使用 `Ctrl+Shift` / `Ctrl+Alt` / `Alt`。核心与全部 **31 个内置插件**的默认快捷键在双平台均已通过**零冲突**校验；插件快捷键**仅在其所属插件启用期间**动态绑定，且所有操作均可在 **偏好设置 → 快捷键**（或 `config.toml` 的 `[keybindings]`）中自由重映射或解绑。

| 操作 | 所属模块 | macOS | Windows / Linux |
| :--- | :--- | :--- | :--- |
| 新建本地标签页 / 重新打开已关闭标签页 | 核心 | `Cmd+T` / `Cmd+Shift+T` | `Ctrl+Shift+T` / `Alt+Shift+T` |
| 新建窗口 | 核心 | `Cmd+N` | `Ctrl+Shift+N` |
| 关闭标签页 *（分屏启用时 `Cmd+W`/`Ctrl+Shift+W` 交由分屏关闭窗格）* | 核心 | `Cmd+Shift+W`（纯核心为 `Cmd+W`） | `Ctrl+Alt+W`（纯核心为 `Ctrl+Shift+W`） |
| 下一个 / 上一个标签页 | 核心 | `Cmd+]` / `Cmd+[`（`Ctrl+Tab` / `Ctrl+Shift+Tab`） | `Ctrl+Tab`（`Ctrl+PgDn`） / `Ctrl+Shift+Tab`（`Ctrl+PgUp`） |
| 跳转至标签页 1–9 / 打开配置档 1–9 | 核心 | `Cmd+1`..`9` / `Cmd+Alt+1`..`9` | `Alt+1`..`9` / `Ctrl+Shift+1`..`9` |
| 偏好设置 | 核心 | `Cmd+,` | `Ctrl+,` |
| 切换窗口置顶 / Quake 下拉速显窗 | 核心 | `Cmd+Alt+P` / ``Ctrl+` `` | `Ctrl+Alt+P` / ``Ctrl+` `` |
| 字体放大 / 缩小 / 重置 | 核心 | `Cmd+=`（`Cmd++`） / `Cmd+-` / `Cmd+0` | `Ctrl+=`（`Ctrl+Shift+=`） / `Ctrl+-`（`Ctrl+Shift+-`） / `Ctrl+0` |
| 复制 / 粘贴 / 全选 | 核心 | `Cmd+C` / `Cmd+V` / `Cmd+Shift+A` | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Ctrl+Shift+A` |
| 清空回滚缓冲区 | 核心 | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| 向上翻页 / 向下翻页 / 滚至底部 | 核心 | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` |
| 切换 Vi 复制模式 / 快速选择提示模式 | 核心 | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| 退出应用 | 核心 | `Cmd+Q` | `Ctrl+Shift+Q` |
| 向右分屏 / 向下分屏 | `pawsh.split_panes` | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| 窗格缩放 / 关闭窗格 | `pawsh.split_panes` | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| 聚焦下一 / 上一 / 相邻方向窗格 | `pawsh.split_panes` | `Cmd+Alt+→/←` / `Ctrl+Shift+方向键` | `Ctrl+Alt+→/←` / `Ctrl+Shift+方向键` |
| 调整窗格尺寸 / 均分窗格 | `pawsh.split_panes` | `Alt+Shift+方向键` / `Cmd+Alt+=` | `Alt+Shift+方向键` / `Ctrl+Alt+=` |
| 交换窗格（循环/方向）/ 拆分为标签页 | `pawsh.split_panes` | `Cmd+Alt+S` / `Cmd+Alt+Shift+方向键` / `Cmd+Alt+Shift+T` | `Ctrl+Alt+S` / `Ctrl+Alt+Shift+方向键` / `Ctrl+Alt+Shift+T` |
| 命令面板与快速连接 | `pawsh.command_palette` | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| 切换标签树侧边栏 / 固定当前标签 | `pawsh.tabs` | `Cmd+Alt+B` / `Alt+Shift+P` | `Alt+Shift+B` / `Alt+Shift+P` |
| 搜索终端 / 下一个 / 上一个匹配 | `pawsh.search` | `Cmd+F` / `Cmd+G` / `Cmd+Shift+G` | `Ctrl+Shift+F` / `F3` / `Shift+F3` |
| 切换快捷键速查浮层 | `pawsh.shortcuts_hud` | `Cmd+/` | `Ctrl+Alt+/` |
| 切换 SSH 侧边栏 / 新建主机 / 重连 | `pawsh.ssh` | `Cmd+B` / `Cmd+Shift+H` / `Cmd+Shift+R` | `Ctrl+Shift+B` / `Ctrl+Shift+H` / `Ctrl+Shift+R` |
| 切换 SFTP 抽屉（绑定会话） | `pawsh.sftp` | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| 切换命令广播模式 | `pawsh.broadcast` | `Cmd+Shift+B` | `Ctrl+Alt+B` |
| 触发智能补全 | `pawsh.intellisense` | `Ctrl+Space` | `Ctrl+Space` |
| 切换命令片段抽屉 / 快速运行片段 | `pawsh.snippets` | `Cmd+Shift+S` / `Cmd+Alt+K` | `Ctrl+Shift+S` / `Ctrl+Alt+K` |
| 打开输出触发器管理器 | `pawsh.triggers` | `Cmd+Alt+G` | `Ctrl+Alt+G` |
| 开始/停止 Asciinema 录制 / 打开回放 | `pawsh.recorder` | `Cmd+Alt+R` / `Cmd+Alt+Shift+R` | `Ctrl+Alt+R` / `Ctrl+Alt+Shift+R` |
| 切换容器与 Kubernetes 侧边栏 | `pawsh.containers` | `Cmd+Alt+D` | `Ctrl+Alt+D` |
| 打开 Mosh 快速连接 | `pawsh.mosh` | `Cmd+Alt+M` | `Ctrl+Alt+M` |
| 打开终端复用器控制面板（`tmux -CC` / Mux） | `pawsh.mux` | `Cmd+Alt+X` | `Ctrl+Alt+X` |
| AI 生成命令 / 诊断失败命令 *（可选）* | `pawsh.ai` | `Cmd+Alt+I` / `Cmd+Alt+Shift+I` | `Ctrl+Alt+I` / `Ctrl+Alt+Shift+I` |
| 快速主题切换器 | `pawsh.themes` | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| 切换背景模式 | `pawsh.window_effects` | `Cmd+Alt+U` | `Ctrl+Alt+U` |

---

## 配置、日志与凭据存储

人类可读的 TOML 配置文件、自定义主题、外部插件与轮转日志位于操作系统标准配置目录（首次启动时自动无损迁移旧版 v0 配置，且外部修改 `config.toml` 与 `themes/*.toml` 时自动热重载）：

- **macOS：** `~/Library/Application Support/pawsh/`
- **Linux：** `~/.config/pawsh/`
- **Windows：** `%APPDATA%\pawsh\`

| 路径 | 内容说明 |
| :--- | :--- |
| `config.toml` | 核心 `[terminal]`、`[ui]`、`[window]`、`[workspace]`、`[logging]`、`[update]`、`[keybindings]`、`[plugins]` 及各插件 `[plugins.settings."pawsh.*"]` 配置。 |
| `workspace.json` | 可选开启的多窗口/标签页/分屏工作区恢复快照（绝不保存密码或敏感凭据）。 |
| `themes/<theme-id>.toml` | `pawsh.themes` 持久化的自定义、复制或导入主题文件。 |
| `plugins/external/<plugin>/` | 第三方沙箱化 WebAssembly（`.wasm`）或 Lua（`.lua`）外部插件及 `plugin.toml` 清单（自动热重载）。 |
| `logs/` | 非阻塞轮转应用日志（可通过 **偏好设置 → 终端 → 打开日志目录** 快速定位）。 |

**凭据与保险库安全：** SSH 密码、私钥口令、代理凭据以及可选 AI 提供商 API Key **仅**保存在系统原生加密凭据库中（**Apple Keychain**、**Windows Hello 与凭据管理器** 或 **Linux Secret Service**），绝不以明文形式写入 `config.toml`。当通过 `pawsh.cloud_sync` 启用云同步或团队保险库时，所有数据在离开本机前均经客户端零知识 **Argon2id + HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305** 加密。

---

## 开源协议

基于 [MIT License](LICENSE) 开源。
