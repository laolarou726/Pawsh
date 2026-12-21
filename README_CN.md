<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh 应用图标" src="assets/icons/pawsh-dark-1024.png" width="120" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>基于 Rust + GPUI 0.3 构建的高性能、模块化、跨平台 GPU 终端模拟器与纯 Rust SSH 工作台。</strong>
  </p>

  <p>
    <img alt="Rust 1.100.1+" src="https://img.shields.io/badge/Rust-1.100.1%2B%20(Edition%202024)-orange?logo=rust" />
    <img alt="GPUI 0.3" src="https://img.shields.io/badge/UI-GPUI%200.3-3b82f6" />
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="16 Built-in Plugins" src="https://img.shields.io/badge/Plugins-16%20Built--in-10b981" />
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

大多数现代终端往往让用户在“简陋的轻量终端”与“臃肿的单体应用”之间二选一。**Pawsh** 在严格的 5 层 Rust Workspace 架构上，将**零卡顿 GPU 终端微内核**与 **16 个可独立启停的内置插件**融为一体：

- **零开销微内核架构：** 所有非核心能力——SSH、SFTP、SCP、端口转发隧道、分屏窗格、命令面板、多窗广播、OSC 133 命令块、智能补全、输出高亮、系统监控、主题与配色工作室、亚克力毛玻璃特效、环境视觉隔离、状态栏与平滑动效——均为可选插件。你可以在**偏好设置 → 插件**中实时热开关，通过 `--no-plugins` 参数以纯核心模式启动，或在编译期使用 `--no-default-features` 彻底剥离，获得零插件开销的纯粹原生 GPU 终端。
- **极致吞吐与超低尾延迟：** 后台独立线程执行 VTE 解析与有界 PTY I/O（`<= 4 MiB` 流控背压），通过增量写时复制快照（`16B Copy CompactCell` + `ArcSwap`）推送至完全隔离的窗格级 GPUI 实体，并由双层 GPU 渲染器（零整形 ASCII 字形图集 + 带缓存的 CJK/Emoji/Nerd Font 整形器）高效绘制。
- **纯 Rust 企业级 SSH 技术栈：** 基于 `russh 0.66`（`ring` 后端），零 OpenSSL / libssh2 / CMake 依赖。原生集成操作系统凭据库、SSH Agent 自动发现、FIDO2/YubiKey 物理触摸认证、多跳 `ProxyJump`、HTTP CONNECT/SOCKS5 代理、休眠唤醒与网络切换无缝自动重连、SFTP v3 双栏传输、拖拽 SCP 上传以及 `-L`/`-R`/`-D` 端口转发管理。
- **原生中英双语界面（`en` / `zh-CN`）：** 无锁 `ArcSwap` 国际化注册表，支持核心与全部 16 个插件在 **跟随系统**、**English** 与 **简体中文** 之间零重启实时切换。

---

## 功能特性与界面截图

### 核心 GPU 终端引擎与多字体回退管线

即使禁用全部 16 个插件，以下核心能力仍始终可用：

- **后台线程 VTE 与有界 PTY 引擎（`pawsh-term`）：** 基于 `alacritty_terminal` + `vte`，支持 16/256 色与 24 位 TrueColor RGB、粗体/斜体/暗淡/下划线/双下划线/波浪下划线/删除线/反色、宽字符 CJK 与 ZWJ Emoji 对齐、备用屏幕、括号粘贴、SGR 鼠标报告、OSC 0/2 标题、OSC 133 Shell 语义标记与可配置回滚缓冲区（默认 10,000 行）。
- **零卡顿并发管道（`SessionWorkerHandle`）：** 独立后台 Tokio 工作线程，配备 64 KiB Slab PTY 读取器、有界通道背压（`<= 4 MiB`）、自适应突发合并、32 KiB 协作式 UI 让步、`Term::damage()` 增量写时复制快照（`16B Copy CompactCell` + `Arc<TerminalRow>` 复用）、SIMD `memchr` 回滚搜索以及无锁 `ArcSwap` 快照与输入编码。
- **双层 GPU 终端画布（`pawsh-app::terminal_pane`）：**
  - 按窗格隔离 `Entity<TerminalPaneView>`，确保 PTY 输出风暴、光标闪烁、选区拖拽与滚动操作永不触发工作台外框或其他窗格重绘。
  - **Tier 1（`AsciiDirect`）：** 零整形直接字形绘制（`window.paint_glyph`），依托预构建的 4×95 可打印 ASCII 图集，与 GPUI `ShapedLine` 实现 0px 基线误差对齐。
  - **Tier 2（`Shaped`）：** `RunStyleKey` 合并批处理、连续双列 CJK 整形、抗滚动的内容哈希 LRU 行缓存（512 条）以及 PUA/图标/ZWJ 字素缓存（1,024 条）。
- **多字体回退链与交互体验：** 可自由排序的 **图标/Nerd Font → 英文等宽 → 中文/CJK → Emoji** 回退链编辑器，4 种光标闪烁模式（**常亮**、**闪烁**、**平滑淡入淡出**、**呼吸脉冲**），词/行/块鼠标选择，选中即复制，触控板小数像素平滑滚动，悬浮滚动条，字体缩放，以及多窗口 `WorkspaceHub`。
- **极简原生外框与诊断日志：** 无边框 `38px` 标题栏（Windows/Linux 显示 `IconName::Pawsh` 品牌图标，macOS 预留交通灯空间）、核心标签栏、`+` 新建本地标签按钮、右侧 `420px` **偏好设置** 抽屉（`终端` + `插件`），以及支持日志级别热重载的非阻塞轮转文件日志。

---

### 纯 Rust 企业级 SSH、SFTP、SCP 与端口转发隧道

- **SSH 客户端（`pawsh.ssh`）：** 纯 Rust `russh 0.66`（`ring`，零 OpenSSL/libssh2/CMake）传输引擎，支持 `~/.ssh/config` 导入、`~/.ssh/known_hosts` SHA-256 指纹校验、可折叠 `264px` 侧边栏（活动会话、收藏、分组、标签、颜色标记与环境徽章）、主机编辑器与认证/主机密钥弹窗、多跳 `ProxyJump`、HTTP CONNECT/SOCKS5 代理及快速连接提供者。
- **硬件级凭据安全与无缝重连：** 原生对接 **Apple Keychain**、**Windows Hello 与凭据管理器** 及 **Linux Secret Service**——明文密码与私钥口令永不写入 TOML 配置文件。支持统一 SSH Agent 自动发现（Windows OpenSSH 命名管道、1Password、PuTTY Pageant、Unix `$SSH_AUTH_SOCK`）、FIDO2/YubiKey 触摸认证弹窗，以及系统休眠唤醒与网络路由变化时的无缝自动重连。
- **SFTP 文件传输（`pawsh.sftp`）：** 流水线式 SFTP v3 双栏文件管理器与传输队列，支持作为绑定当前 SSH 会话的右侧抽屉（`Cmd+Shift+E` / `Ctrl+Shift+E`）、工作台标签页或独立操作系统窗口打开。
- **拖拽 SCP 上传（`pawsh.scp`）：** 将本地文件或文件夹直接拖拽至 SSH 终端窗格即可通过 SCP 上传，支持自动回退至 SFTP、自定义目标目录与传输历史记录。
- **SSH 端口转发隧道（`pawsh.ssh_tunnels`）：** 管理本地转发（`-L`）、远程转发（`-R`）与动态 SOCKS5 代理（`-D`），提供实时 RX/TX 流量计数、端口冲突提示及 `~/.ssh/config` 一键导入。

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Rosé Pine 主题下的 SSH 侧边栏与 SSH 安全设置，展示 Windows Hello 与凭据管理器、凭据策略开关以及 SSH Agent 自动发现" width="100%" />
</p>

---

### 开发者效率套件

- **命令面板与快速连接（`pawsh.command_palette`）：** Raycast 风格 `560px` 全局检索弹窗（`Cmd+K` / `Ctrl+Shift+K`），模糊搜索所有已启用的核心/插件命令与快速连接目标（即使禁用 `pawsh.ssh` 也可独立运行）。
- **递归分屏窗格（`pawsh.split_panes`）：** 支持任意层级水平/垂直二分屏布局、拖拽调整分割比例、按需显示的 `24px` 窗格顶栏、焦点光环与窗格最大化缩放。禁用插件时自动将已有分屏平滑提升为独立标签页，不会中断运行中的 Shell。
- **多窗口命令广播（`pawsh.broadcast`）：** 跨标签页、跨窗口多选任意终端窗格，通过统一输入栏同时广播命令。
- **语义命令块（`pawsh.command_blocks`）：** 基于 OSC 133 标记渲染命令块装订线、退出码、执行耗时、折叠/展开、一键复制命令或输出，并内置 Bash、Zsh、Fish 与 PowerShell 的 Shell 集成脚本片段。
- **终端智能补全（`pawsh.intellisense`）：** 跟随光标弹出的补全菜单（`Ctrl+Space`），内置零分配 CLI 规范库（Git、Docker、Kubernetes、Rust/Cargo、JS、Go、Python、SSH/文件传输、systemd 及常用 Unix 工具），结合多 Shell 历史记录索引与文件系统路径补全。
- **SIMD 输出高亮（`pawsh.highlighter`）：** 双层 Aho-Corasick + `RegexSet` 预筛选高亮引擎，内置 4 组精选规则预设（**日志级别**、**HTTP 状态码**、**网络与 ID**、**Git Diff**），支持自定义关键字/正则规则与无阻塞热更新。
- **实时系统信息监控（`pawsh.telemetry`）：** 同时支持本地与远程 SSH 会话的 CPU 占用率与型号、内存用量、网络 RX/TX 速率、负载与运行时长显示。支持停靠于 **顶部栏**、**底部栏** 或 **状态栏**，并提供 4 种视觉样式（**紧凑**、**进度条**、**详细**、**极简**）。

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Tokyo Night 主题下的命令面板与快速连接弹窗，展示 SSH 主机与核心命令模糊搜索" width="100%" />
</p>

---

### 主题、配色工作室、亚克力毛玻璃与环境视觉隔离

- **主题与 32 槽位配色工作室（`pawsh.themes`）：** 内置 10 款精选深/浅色主题（**Pawsh Obsidian**、**Pawsh Porcelain**、**Tokyo Night**、**Tokyo Night Day**、**Catppuccin Mocha**、**Catppuccin Latte**、**Dracula**、**Nord**、**Rosé Pine**、**Gruvbox Dark**），支持 **跟随系统外观** 自动切换深浅配对、`themes/*.toml` 持久化、快速主题切换器（`Cmd+Alt+T`）以及带实时 WCAG 对比度评级的 32 槽位 Hex/RGB/HSL 调色器。
- **窗口特效与亚克力（`pawsh.window_effects`）：** 支持系统原生 **亚克力 / Vibrancy 毛玻璃**、**透明** 与 **纯色不透明** 三种背景模式（`Cmd+Alt+U`），实时窗口/框架透明度滑块、终端内边距、焦点光晕及非焦点窗格暗化。禁用插件后自动恢复为纯色不透明窗口。
- **环境视觉隔离（`pawsh.env_isolation`）：** 为 **PROD**、**STAGING**、**DEV**、**TESTING**、**SANDBOX** 及自定义主机通配符规则配置专属顶部栏染色、高亮边框、低干扰背景水印及窗格环境徽章，有效防止误操作生产环境。
- **状态栏（`pawsh.status_bar`）与平滑动效（`pawsh.motion`）：** 极简 `26px` 底部工作区状态栏承载会话状态、网格尺寸、缩放重置与插件扩展段；平滑缓动曲线与 30fps 呼吸光标动画，并自动尊重系统 `reduce_motion` 无障碍设置。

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

### 通用插件平台与原生中英双语界面（`en` / `zh-CN`）

- **实时插件生命周期管理（`偏好设置 → 插件`）：** 无需重启即可实时启停任意内置插件，或一键切换至 **全部禁用（纯核心模式）**。具备故障隔离能力的 `PluginHost` 会在禁用插件时自动清理其钩子、命令、翻译词条与快捷键，不留任何悬空状态。
- **原生双语国际化（`en` / `zh-CN`）：** 基于无锁 `ArcSwap<I18nSnapshot>` 的翻译注册表，覆盖核心与全部插件，支持 **跟随系统**、**English** 与 **简体中文** 实时热切换（并支持 `PAWSH_LOCALE` 环境变量覆盖）。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Dracula 主题下的插件管理器，展示 16 个已启用插件及全部启用/全部禁用按钮" />
      <p align="center"><sub><strong>插件管理器（16 / 16 已启用）</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Nord 主题下的简体中文界面，展示多字体回退链编辑器与 SSH 侧边栏" />
      <p align="center"><sub><strong>简体中文界面与多字体回退链</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## 内置可切换插件（共 16 个）

每个插件均可在 **偏好设置 → 插件** 中实时开关，也可通过 `crates/pawsh-app/Cargo.toml` 中的 Cargo feature flag 在编译期单独排除：

| 插件名称 | 插件 ID | Cargo Feature | 分类 | 功能简介 |
| :--- | :--- | :--- | :--- | :--- |
| **SSH 客户端** | `pawsh.ssh` | `plugin-ssh` | 传输 | 纯 Rust `russh 0.66` 传输、`~/.ssh/config` 导入、`known_hosts` SHA-256 校验、系统凭据库、SSH Agent 与 FIDO2 硬件密钥、`ProxyJump`、HTTP/SOCKS5 代理、无缝自动重连、`264px` 侧边栏与弹窗。 |
| **SFTP 文件传输** | `pawsh.sftp` | `plugin-sftp` | 传输 | 流水线式 SFTP v3 双栏文件管理器与传输队列（支持会话绑定抽屉、标签页或独立窗口）。 |
| **拖拽 SCP 上传** | `pawsh.scp` | `plugin-scp` | 传输 | 将本地文件/文件夹拖拽到 SSH 窗格直接通过 SCP 上传，支持自动回退 SFTP。 |
| **SSH 端口转发隧道** | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | 传输 | 管理本地（`-L`）、远程（`-R`）及动态 SOCKS5（`-D`）转发，带实时流量计数与端口冲突提示。 |
| **分屏窗格** | `pawsh.split_panes` | `plugin-split-panes` | 布局 | 递归水平/垂直二分屏、拖拽分割线、窗格顶栏、最大化缩放，禁用时安全提升为独立标签页。 |
| **命令面板** | `pawsh.command_palette` | `plugin-command-palette` | 导航 | Raycast 风格 `560px` 命令面板与快速连接全局检索弹窗。 |
| **命令广播** | `pawsh.broadcast` | `plugin-broadcast` | 工具 | 跨标签页与跨窗口多选终端窗格，通过统一输入栏同步广播指令。 |
| **命令块（OSC 133）** | `pawsh.command_blocks` | `plugin-command-blocks` | 工具 | 语义命令块装订线、退出码、耗时、折叠/展开、快速复制与 Shell 集成脚本片段。 |
| **智能补全** | `pawsh.intellisense` | `plugin-intellisense` | 工具 | 跟随光标的 CLI 命令/参数、Shell 历史记录与文件路径补全弹窗。 |
| **输出高亮** | `pawsh.highlighter` | `plugin-highlighter` | 外观 | 双层 Aho-Corasick + `RegexSet` 关键字与正则高亮，内置 4 组预设并支持热更新。 |
| **系统信息监控** | `pawsh.telemetry` | `plugin-telemetry` | 工具 | 本地与 SSH 远程 CPU、内存、网络 RX/TX、负载与运行时长监控条（顶部/底部/状态栏）。 |
| **主题与配色工作室** | `pawsh.themes` | `plugin-themes` | 外观 | 10 款深/浅精选主题、跟随系统自动切换、`themes/*.toml` 持久化、快速切换器与 32 槽位 WCAG 调色器。 |
| **窗口特效与亚克力** | `pawsh.window_effects` | `plugin-window-effects` | 外观 | 系统原生亚克力/透明/纯色模式、实时透明度滑块、内边距、焦点光晕与非焦点窗格暗化。 |
| **环境视觉隔离** | `pawsh.env_isolation` | `plugin-env-isolation` | 外观 | 为 Prod/Staging/Dev 及自定义主机规则提供顶部栏染色、边框高亮、水印与徽章。 |
| **状态栏** | `pawsh.status_bar` | `plugin-status-bar` | 外框 | 极简 `26px` 底部工作区状态栏，承载会话状态、网格尺寸、缩放重置与插件段。 |
| **平滑动效** | `pawsh.motion` | `plugin-motion` | 外观 | 缓动曲线、面板/弹窗滑动动画与 30fps 呼吸光标（自动尊重系统 `reduce_motion`）。 |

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

严格的 5 层无环 Cargo Workspace（`v0.4.0`，Rust Edition `2024`）：

| 层级 | Crate | 职责 |
| :--- | :--- | :--- |
| **0 — 领域核心** | `crates/pawsh-core` | 零 UI 内核：`CompactCell`、`TerminalRow`、`TerminalSnapshot`、`LayoutNode`、`ThemePalette`、`SurfaceStyle`、`SessionTarget`、`SessionTransport`、无锁 `I18nRegistry`（`en` / `zh-CN`）、非阻塞轮转日志原语、`EnvironmentVisualStyle` 与 `RowHighlighter` 契约。 |
| **1 — 运行时与契约** | `crates/pawsh-config`、`crates/pawsh-plugin-api`、`crates/pawsh-term`、`crates/pawsh-ssh` | 原子 TOML 配置与旧版 v0 自动迁移、日志与 UI 设置、`PawshPlugin`/`PluginHost` 与类型化服务注册表/`WorkspaceHub`、高速 VTE + OSC 133 + `SessionWorkerHandle`，以及纯 Rust SSH 栈（`russh`、`ProxyJump`、代理、凭据库、Agent/FIDO2、自动重连、SFTP v3、SCP、隧道、监控解析器）。 |
| **2 — GPUI 基础组件** | `crates/pawsh-ui` | `ResolvedTheme`（`[Hsla; 256]` 查找表）、`MotionPolicy`、`PawshAssets`（SVG 图标含 `IconName::Pawsh`）、窗口框架（`app_id: "pawsh"`）、极简控件、`UiPlugin` 与 `UiExtensionRegistry`。 |
| **3 — 内置插件层** | `plugins/pawsh-plugin-*`（共 16 个） | 完全自包含、可独立启停的插件 crate：SSH、SFTP、SCP、SSH 隧道、分屏、命令面板、广播、命令块、智能补全、输出高亮、系统监控、主题、窗口特效、环境隔离、状态栏与动效。 |
| **4 — 应用外壳** | `crates/pawsh-app` | 薄组合根（`main.rs` + feature-gated `bootstrap.rs`）、多窗口 `WorkspaceHub`、`TerminalPaneView`、核心偏好设置（`终端` + `插件`）、`LogRuntime`、`power_monitor` 与轻量 `PawshWorkbench`。 |

深入阅读：
- [架构总览（`docs/architecture.md`）](docs/architecture.md)
- [通用插件 API 指南（`docs/plugin-api.md`）](docs/plugin-api.md)
- [性能基准与压测报告（`docs/benchmarks.md`）](docs/benchmarks.md)
- [视觉设计规范（`docs/design-spec.md`）](docs/design-spec.md)

---

## 构建、测试、运行与打包

### 环境依赖

- **Rust 工具链：** Rust `1.100.1+`（由 [`rust-toolchain.toml`](rust-toolchain.toml) 固定）。
- **macOS：** Xcode Command Line Tools（`xcode-select --install`）。
- **Windows：** 安装了 MSVC C++ 工作负载的 Visual Studio Build Tools（零 OpenSSL / libssh2 / CMake 依赖）。
- **Linux：** Wayland/X11 + Vulkan/fontconfig 开发头文件（`libxkbcommon-dev`、`libwayland-dev`、`libxcb1-dev`、`libfontconfig1-dev`、`libvulkan-dev`）。

### 常用命令

```bash
# 完整构建并运行（含全部 16 个内置插件）
cargo run -p pawsh-app --bin pawsh

# Release 优化构建
cargo build --release -p pawsh-app --bin pawsh

# 纯核心运行时模式（禁用所有插件，可随时在“偏好设置 -> 插件”中重新启用）
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# 纯核心编译期构建（不编译任何 SSH 或插件 crate）
cargo run -p pawsh-app --no-default-features --bin pawsh

# 自定义编译期插件子集（例如仅保留分屏、主题与状态栏）
cargo run -p pawsh-app --no-default-features --features "plugin-split-panes,plugin-themes,plugin-status-bar" --bin pawsh

# 运行全 Workspace 测试与 Clippy 检查
cargo test --workspace
cargo test -p pawsh-app --no-default-features
cargo lint        # 别名：cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo lint-core   # 别名：cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings

# 运行 Criterion 基准测试与 Release PTY 压测（详见 docs/benchmarks.md）
cargo bench -p pawsh-term --bench engine_bench
cargo bench -p pawsh-app --bench render_prep_bench
cargo test --release -p pawsh-term --test stress_tests -- --nocapture --test-threads=1
```

### 打包与平台图标

```bash
# macOS .app 应用包（含自适应浅/深色 Assets.car 与 AppIcon.icns）
./scripts/bundle-macos.sh

# Linux Freedesktop hicolor 图标与 .desktop 启动器
./scripts/install-linux-icons.sh
```

> 在 Windows 上，`crates/pawsh-app/build.rs` 会自动将 `assets/icons/windows/pawsh.ico` 嵌入 `pawsh.exe`。

### 启动 CLI 参数与环境变量

| 参数 / 环境变量 | 所属模块 | 说明 |
| :--- | :--- | :--- |
| `--cmd <command>` | 核心 | 在启动时的本地 Shell 中自动执行初始命令。 |
| `--no-plugins`, `--safe-mode` | 核心 | 禁用全部插件启动（纯核心终端模式）。 |
| `--enable-plugin <id>` | 核心 | 仅本次启动强制启用指定插件。 |
| `--disable-plugin <id>` | 核心 | 仅本次启动强制禁用指定插件。 |
| `--open-settings` | 核心 | 启动时打开偏好设置抽屉。 |
| `--settings-tab <slug>` | 核心 | 启动时直接打开指定设置页（`terminal`、`plugins`、`themes`、`colors`、`acrylic`、`ssh`、`ssh_tunnels`、`telemetry`、`command_blocks`、`intellisense`、`highlighter`、`env_isolation`、`scp`）。 |
| `--theme <id>` | `pawsh.themes` | 覆盖启动主题（如 `pawsh-obsidian`、`pawsh-porcelain`、`tokyo-night`、`catppuccin-latte`、`dracula`、`nord`）。 |
| `--backdrop <mode>` | `pawsh.window_effects` | 覆盖窗口背景模式（`acrylic` \| `transparent` \| `opaque`）。 |
| `--opacity <f32>` | `pawsh.window_effects` | 覆盖窗口不透明度（`0.45..=1.0`）。 |
| `--open-sidebar` / `--no-sidebar` | `pawsh.ssh` | 启动时强制显示或隐藏 SSH 与会话侧边栏。 |
| `--open-quick-connect` | `pawsh.command_palette` | 启动时打开命令面板 / 快速连接弹窗。 |
| `-h`, `--help` | 核心 + 插件 | 打印核心及已注册插件的 CLI 选项并退出。 |
| `PAWSH_LOCALE` | 核心（环境变量） | 当 `ui.locale` 设为“跟随系统”时，覆盖系统区域检测（`en`、`zh-CN`）。 |

---

## 快捷键

在 **macOS** 上，工作台快捷键统一使用 `Cmd`，避免抢占 Shell 的 `Ctrl+A..Z`。在 **Windows 与 Linux** 上使用 `Ctrl+Shift` / `Alt`。插件快捷键**仅在其所属插件启用期间**动态绑定。

| 操作 | 所属模块 | macOS | Windows / Linux |
| :--- | :--- | :--- | :--- |
| 新建本地终端标签页 | 核心 | `Cmd+T` | `Ctrl+Shift+T` |
| 新建窗口 | 核心 | `Cmd+N` | `Ctrl+Shift+N` |
| 关闭标签页 | 核心 | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| 下一个 / 上一个标签页 | 核心 | `Cmd+]` / `Cmd+[`（`Ctrl+Tab` / `Ctrl+Shift+Tab`） | `Ctrl+Tab`（`Ctrl+PgDn`） / `Ctrl+Shift+Tab`（`Ctrl+PgUp`） |
| 跳转至标签页 1–9 | 核心 | `Cmd+1`..`Cmd+9` | `Alt+1`..`Alt+9` |
| 偏好设置 | 核心 | `Cmd+,` | `Ctrl+,` |
| 字体放大 / 缩小 / 重置 | 核心 | `Cmd+=`（`Cmd++`） / `Cmd+-` / `Cmd+0` | `Ctrl+=`（`Ctrl+Shift+=`） / `Ctrl+-`（`Ctrl+Shift+-`） / `Ctrl+0` |
| 复制 / 粘贴 | 核心 | `Cmd+C` / `Cmd+V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| 清空回滚缓冲区 | 核心 | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| 向上翻页 / 向下翻页 / 滚至底部 | 核心 | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` |
| 退出应用 | 核心 | `Cmd+Q` | `Ctrl+Shift+Q` |
| 向右分屏 / 向下分屏 | `pawsh.split_panes` | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E`¹ |
| 窗格缩放 / 关闭窗格 | `pawsh.split_panes` | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| 聚焦下一 / 上一窗格 | `pawsh.split_panes` | `Cmd+Alt+→` / `Cmd+Alt+←` | `Ctrl+Alt+→` / `Ctrl+Alt+←` |
| 命令面板与快速连接 | `pawsh.command_palette` | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| 切换 SSH 侧边栏 / 新建主机 / 重连 | `pawsh.ssh` | `Cmd+B` / `Cmd+Shift+H` / `Cmd+Shift+R` | `Ctrl+Shift+B`² / `Ctrl+Shift+H` / `Ctrl+Shift+R` |
| 切换 SFTP 抽屉（绑定会话） | `pawsh.sftp` | `Cmd+Shift+E` | `Ctrl+Shift+E`¹ |
| 切换命令广播模式 | `pawsh.broadcast` | `Cmd+Shift+B` | `Ctrl+Shift+B`² |
| 触发智能补全 | `pawsh.intellisense` | `Ctrl+Space` | `Ctrl+Space` |
| 快速主题切换器 | `pawsh.themes` | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| 切换背景模式 | `pawsh.window_effects` | `Cmd+Alt+U` | `Ctrl+Alt+U` |

> <sub>¹ 在 Windows/Linux 上，当前源码中 `Ctrl+Shift+E` 同时被 `pawsh.split_panes`（向下分屏）与 `pawsh.sftp`（切换 SFTP 抽屉）注册为默认按键；² `Ctrl+Shift+B` 同时被 `pawsh.ssh`（切换 SSH 侧边栏）与 `pawsh.broadcast`（切换命令广播模式）注册为默认按键。所有命令均可通过命令面板或工具栏按钮直接调用。</sub>

---

## 配置、日志与凭据存储

人类可读的 TOML 配置文件、自定义主题与轮转日志位于操作系统标准配置目录（首次启动时自动无损迁移旧版 v0 配置）：

- **macOS：** `~/Library/Application Support/pawsh/`
- **Linux：** `~/.config/pawsh/`
- **Windows：** `%APPDATA%\pawsh\`

| 路径 | 内容说明 |
| :--- | :--- |
| `config.toml` | 核心 `[terminal]`、`[ui]`、`[logging]`、`[plugins]` 及各插件 `[plugins.settings."pawsh.*"]` 配置。 |
| `themes/<theme-id>.toml` | `pawsh.themes` 持久化的自定义或复制主题文件。 |
| `logs/` | 非阻塞轮转应用日志（可通过 **偏好设置 → 终端 → 打开日志目录** 快速定位）。 |

**凭据安全：** SSH 密码、私钥口令与代理凭据**仅**保存在系统原生加密凭据库中（**Apple Keychain**、**Windows Hello 与凭据管理器** 或 **Linux Secret Service**），绝不以明文形式写入 `config.toml`。

---

## 开源协议

基于 [MIT License](LICENSE) 开源。
