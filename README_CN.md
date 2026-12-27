<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh 应用图标" src="assets/icons/pawsh-dark-1024.png" width="112" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>面向 macOS、Windows 与 Linux 的高性能 GPU 加速终端与一站式远程工作台。</strong>
  </p>

  <p>
    <a href="https://github.com/laolarou726/Pawsh/releases"><img alt="Version 1.12.0" src="https://img.shields.io/badge/Version-1.12.0-3b82f6" /></a>
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="Built with Rust" src="https://img.shields.io/badge/Built%20with-Rust-orange?logo=rust" />
    <img alt="36 个内置插件" src="https://img.shields.io/badge/Plugins-36%20Built--in%20%2B%20WASM%2FLua-10b981" />
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-blue" /></a>
  </p>

  <p>
    <a href="README.md">English</a> &nbsp;|&nbsp; <strong>简体中文</strong>
  </p>

  <p>
    <img src="assets/screenshots/hero-workspace.png" alt="Pawsh 工作台截图（Pawsh Obsidian 主题），展示多协议统一侧边栏、实时系统监控条、日志高亮、CJK 与真彩色渲染及滚动条小地图" width="100%" />
  </p>
</div>

---

## 为什么选择 Pawsh？

大多数终端往往让你在“简陋的轻量窗口”和“厚重臃肿的全家桶”之间二选一。**Pawsh** 以极致流畅的原生 GPU 终端为核心（**12 个核心 crate**，工作区共 **48 个 crate**），搭配 **36 个可随时开关的内置插件**——需要时打开，不需要时关闭，全程无需重启；同时坚持 100% 纯 Rust 供应链，零 OpenSSL、libssh2 或 CMake 依赖。

- **丝滑流畅的现代终端引擎** — 双层 GPU 文本渲染、免改 dotfiles 的自动 Shell 集成（`zsh`/`bash`/`fish`/`pwsh`/`nushell`）、OSC 133 提示符导航、纯 Rust `redb` 命令历史与行内幽灵文本补全/`Ctrl+R` 模糊搜索、自动换行感知搜索、可选加密历史回滚持久化、内置 `pawsh` terminfo、SGR-Pixel 像素鼠标（1016）、增强 Kitty 图形协议（`t=f`/`t=t`/`t=s`、`U=1` 占位符、动画）、WCAG 最低对比度保护、macOS Option-as-Alt 与非美式键盘布局优先、视觉响铃以及可选实验性 Bidi 双向文本重排。
- **模块化设计，拒绝臃肿** — 需要 SSH、SFTP 2.0、RDP/VNC 远程桌面、运维手册 Runbooks、历史记录侧边栏、分屏、智能补全、命令片段或可选 AI 助手？一键启用，并可将任意侧边栏自由停靠至**左侧或右侧**。想要纯净极简的终端？在 **偏好设置 → 插件** 中随时关闭（或通过 `--no-plugins` / `--no-default-features` 运行纯核心模式）。
- **所有远程连接，尽在一处** — 原生集成 **SSH**（纯 Rust FIDO2 CTAP2 HID、系统凭据库 TOTP 自动填充、动态 GSSAPI/Kerberos、完整 OpenSSH 配置与老旧设备兼容开关）、**SFTP 2.0**、**ZMODEM / `trzsz`**、**RDP 与 VNC 远程桌面**（支持**通过 SSH 主机跳板直连**）、**端口转发隧道与快捷数据库模板**、**Docker / Podman / Kubernetes**、**Mosh**、**串口（X/YMODEM）**、**Telnet / 原始 TCP** 以及 **`tmux`**，支持多级嵌套主机文件夹管理。
- **日常操作更安心** — 内置多行粘贴预览、**PROD / STAGING / DEV** 环境视觉隔离与高危命令拦截、SHA-256 绑定的 `.pawsh/workspace.toml` 工作区信任机制、VNC 明文认证二次确认、X11 转发 Cookie 校验、共享 `SecretRedactor` 脱敏引擎、系统凭据库密钥保管、`config.toml` 原子恢复以及更新后健康检查自动回滚。
- **无障碍、可扩展、高度可定制** — 内置 **14 套精选主题**（10 套明暗主题 + 4 套 WCAG AAA 高对比度主题）、按配置文件与按主机独立外观覆盖、32 槽位实时配色工作室、**AccessKit 0.24** + 纯 Rust Linux AT-SPI2 / macOS VoiceOver / Windows UIA 无障碍支持、沙箱化 **`wasmi` 2.0 WASM 与 Lua 外部插件**、**云同步 2.0** 与 Ed25519 签名团队保险库，以及基于 **Fluent（`.ftl`）** 的数据驱动多语言界面。

---

## 界面与核心体验

### 分屏工作区、自动 Shell 集成、命令历史与智能补全

自由水平或垂直分屏（支持顺/逆时针**窗格旋转**），跨窗口拖拽合并或拆出标签页，配合带退出码标记的彩色滚动小地图，高效驾驭多任务开发。**免改 rc 文件的自动 Shell 集成**自动为 `zsh`、`bash`、`fish`、`pwsh` 和 `nushell` 注入 OSC 133 / OSC 7 / OSC 1337 标记（并支持可选 SSH 远端引导），开箱即享上下条提示符跳转、末次命令/输出选取复制与受保护重跑，以及基于纯 Rust **`redb`** 的命令历史库、Fish 风格行内**幽灵文本补全**与双语 **`Ctrl+R`** 模糊检索。

按下 `Ctrl+Space` 呼出 **IntelliSense 智能补全**，融合内置 CLI 规格、外部 **Fig/withfig JSON 补全规格**（含 SHA-256 校验的社区规格包）、本地路径与远程 SSH 目录/历史补全。同时内置软换行搜索、可选系统凭据库加密的滚动缓冲持久化、内置 `pawsh` terminfo、SGR-Pixel 鼠标（1016）、WCAG 最低对比度、Kitty 图形（`t=f`/`t=t`/`t=s`、`U=1`、动画）与可选 Bidi 重排。

<p align="center">
  <img src="assets/screenshots/split-intellisense.png" alt="Tokyo Night 主题下的分屏工作区、实时 IntelliSense 智能补全弹窗、彩色滚动小地图与命令块耗时徽章" width="100%" />
</p>

---

### 命令面板、工作流自动化与 AI 助手 2.0

按下 `Cmd+K` *(macOS)* 或 `Ctrl+Shift+K` *(Windows / Linux)*，瞬时跳转至已保存主机、**命名启动配置**（支持 `pawsh cli launch`、Windows Jump List / macOS Dock / Linux `.desktop` 快捷启动与 SHA-256 校验的 **`.pawsh/workspace.toml` 工作区信任**）以及各类自动化工具：

- **交互式运维手册 Runbooks（`pawsh.runbooks`）** — 侧边抽屉（`Cmd+Opt+J` / `Ctrl+Alt+J`）支持无损 Markdown 与 Warp YAML 导入导出、参数化模板预览、安全非执行插入以及受环境隔离保护的逐步执行。
- **命令片段 2.0 与输出触发器 2.0** — YAML/JSON 片段导入导出、枚举选项变量（`{{env|choice:dev,staging,prod}}`）、受高危与 PROD 保护的 **SSH 主机组批量执行**；触发器支持需确认的脚本动作、系统凭据库 Webhook、WCAG-AAA 行内高亮以及 iTerm2 风格的 **捕获输出（Captured Output）** 面板。
- **通知中心 2.0 与会话录制** — 支持按会话开启**静默告警**与**后台活动告警**，内置凭据库保护的远程推送渠道（**ntfy**、**通用 Webhook**、**Slack**、**Telegram**）；会话录制与回放（`.cast` / `.html` / `.txt`）全程经过 `SecretRedactor` 自动脱敏。
- **可选自备 Key AI 助手 2.0（`pawsh.ai`，默认关闭）** — 覆盖 **OpenAI、Anthropic、Gemini、OpenAI 兼容接口与本地 Ollama** 的纯 Rust 实时 SSE/NDJSON 流式输出与可折叠 `<think>` 推理块；保险库加密的多轮**对话模式**与 5 种已脱敏终端上下文芯片；每服务商可配置 `max_tokens`/`temperature`、异步模型选择器、`Retry-After` 退避重试与 Token/费用统计；以及严格逐步审批的 **Agent 模式**、纯 Rust stdio / Streamable HTTP **MCP 客户端**与可选 **`pawsh mcp`** 本地 IPC 服务端（绝不自动执行命令）。

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Tokyo Night 主题下的命令面板与快速连接弹窗，支持模糊搜索主机与工作台命令" width="100%" />
</p>

---

### 统一多协议连接、SFTP 2.0、文件传输与凭据安全

在统一连接侧边栏中使用**多级嵌套文件夹**（`Prod/EU/DB`）与**实时 SSH 延迟徽章**管理主机，同时集成 Mosh、**Docker / Podman / Kubernetes**（完整启停/重启/删除生命周期、可搜索 JSON Inspect、按需实时监控与受管 `kubectl port-forward`）、串口、Telnet/TCP 与 `tmux`。

- **完整 OpenSSH 与现代认证** — 完整支持 OpenSSH 首条匹配指令（`StrictHostKeyChecking`、`UserKnownHostsFile`、`HostKeyAlias`、`ConnectTimeout`、`RemoteCommand`、`+`/`-`/`^` 算法覆盖、`Match exec`/`localnetwork`/`tagged`）、X11 转发 Cookie 校验（`ForwardX11Trusted`/`ForwardX11Timeout`）、面向老旧网络设备的按主机**老旧协议兼容开关**、纯 Rust **FIDO2 CTAP2 HID** 硬件密钥、系统凭据库 **RFC 6238 TOTP** 自动填充、动态运行时 **GSSAPI/Kerberos**、SSH 密钥管理器（`ssh-copy-id`），以及 6 款竞品主机导入器（**Termius、Tabby、MobaXterm、Xshell、PuTTY、FinalShell**）。
- **SFTP 2.0 与带内传输协议** — 无锁异步 SFTP 多路复用与超时控制、可配置并发传输（`1–8` 并发）配实时速率/ETA 与校验偏移断点续传、支持 Dry-Run 预览的单/双向**目录比对与同步**、服务端 `tar.gz`/`zip` 打包解压/软链/`chown`/`copy-data`、文件类型图标与传输历史；终端原生内置纯 Rust **ZMODEM（`rz`/`sz`）**、**`trzsz`（`trz`/`tsz`）** 以及串口 **XMODEM / XMODEM-1K / YMODEM**。
- **快捷数据库转发模板与系统凭据库** — 一键通过任意 SSH 主机开启 **PostgreSQL、MySQL、Redis、MongoDB** 或自定义端口的临时 `-L` 转发。所有密码、私钥口令、TOTP 密钥与 Token 仅存于 **Apple Keychain**、**Windows Hello 与凭据管理器** 或 **Linux Secret Service**。

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Rosé Pine 主题下的多协议连接侧边栏与 SSH 安全设置，展示 Windows Hello 凭据库与 OpenSSH 双向同步" width="100%" />
</p>

---

### 远程桌面（RDP / VNC）与 SSH 跳板直连

直接在 Pawsh 标签页中打开 GPU 加速的 **RDP** 与 **VNC** 远程桌面（独立 **`DesktopPaneView`** 视图，基于紧凑 `254×254` 纹理图集，标签页切至后台时零唤醒、零编码开销），全程 100% 纯 Rust 实现（无 FreeRDP、OpenSSL 或 OpenH264 依赖）。

| 协议 | 插件 ID | 核心能力与安全防护 |
| :--- | :--- | :--- |
| **RDP（IronRDP）** | `pawsh.rdp` | 纯 Rust IronRDP 协议栈，支持 **`rdpdr` 沙箱化驱动器重定向**（`O_NOFOLLOW` 文件描述符路径牢笼与只读开关）、**`rdpsnd` 本地 PCM 音频播放**与实时静音、纯 Rust `rustls` **RD Gateway** 网关隧道（凭据库保管且内存清零）、动态**多显示器布局**（`MS-RDPEDISP`）、剪贴板互通及缩放/帧率实时调节。 |
| **VNC（RFB）** | `pawsh.vnc` | 优先协商 **TLS VeNCrypt** 加密，对明文 `VncAuth`/`Plain` 认证强制弹出定时二次确认与按配置显式放行，并原生支持 **Apple ARD（类型 30）** 与 **UltraVNC MS-Logon II（类型 113）** 认证。 |
| **通过 SSH 主机直连** | `pawsh.ssh` + `pawsh.rdp` / `pawsh.vnc` | 在 RDP 或 VNC 配置中直接勾选任意已保存 SSH 跳板机，连接时自动建立仅监听回环（`127.0.0.1:<随机端口>`）的临时 `-L` 隧道（优先复用活跃 SSH 会话并支持 `ProxyJump` 链路），保留逻辑目标主机名用于 TLS/TOFU 校验，断开或禁用插件时确定性清理隧道。 |

---

### 主题库、按窗格外观定制、无障碍与窗口视觉效果

内置 **14 套精选主题**（10 套明暗主题 + **4 套 WCAG AAA 高对比度主题**，支持自动跟随操作系统高对比度与强调色），并可导入 **iTerm2、Alacritty、Kitty、Base16 与 Windows Terminal** 社区配色。支持**按本地配置与按 SSH 主机覆盖外观**（主题、字体、光标、不透明度与背景图）并自带实时迷你预览卡，在 32 槽位 **配色工作室** 中精调配色；同时支持**视觉响铃**、**macOS Option-as-Alt**（`none`/`left`/`right`/`both`）、非美式键盘布局优先以及亚克力/壁纸/着色器特效。

无障碍方面全面集成 **AccessKit 0.24** 与纯 Rust **Linux AT-SPI2 D-Bus**、**macOS VoiceOver**、**Windows UIA** 桥接，提供确定性弹窗焦点陷阱、全 14 套主题 WCAG 焦点环对比度校验、UI 缩放（`0.75x–2.0x`）与系统减弱动态效果同步。详见 [`docs/accessibility.md`](docs/accessibility.md)。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Pawsh Porcelain 浅色主题下的主题设置页，展示跟随系统外观、系统强调色与精选内置主题" />
      <p align="center"><sub><strong>主题库（浅色与高对比度）</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="Catppuccin Mocha 主题下的实时配色工作室，展示实时终端预览、RGB/HSL 滑块、对比度徽章与 ANSI 调色板" />
      <p align="center"><sub><strong>实时配色工作室</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### 模块化插件、左右侧边栏停靠、云同步 2.0 与 Fluent 本地化

Pawsh 的每一项扩展功能都是独立插件，可在 **偏好设置 → 插件** 中实时开关，也可一键关闭全部 **36 个内置插件** 切换至纯净核心终端。所有侧边栏与抽屉（**SSH 主机、容器、标签树、历史记录、Runbooks、命令片段、SFTP、AI 助手**）均支持一键自由停靠在工作区**左侧或右侧**。

- **外部插件平台（`wasmi` 2.0 与 Lua）** — 在 **偏好设置 → 插件** 中直接通过内置**插件浏览器**浏览、审批并安装沙箱化的 WebAssembly（`.wasm`）或 Lua（`.lua`）插件，配备 13 项细粒度实时权限开关（8 项核心能力 + 5 项 UI/扩展能力）、可选 Ed25519 清单签名验证与 [`pawsh-plugin-sdk`](docs/plugin-dev-guide_CN.md)。
- **云同步 2.0 与签名团队保险库** — 5 个可独立开关的端到端加密个人同步范围（`hosts`、`keybindings`、`launch_configs`、`runbooks`、`history`），支持首次引导与设置中的可选防抖自动同步，以及基于 **Ed25519 签名**的团队保险库（密码学角色校验、成员密钥吊销与防篡改团队审计日志）。
- **Fluent（`.ftl`）多语言架构** — 基于 Mozilla Fluent `.ftl` 与数据驱动 `Locale`，原生支持 **English** 与 **简体中文**，社区翻译流程见 [`docs/translating.md`](docs/translating.md)。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Dracula 主题下的插件管理器，展示 36 个内置插件的实时开关与全部启用/全部禁用控制" />
      <p align="center"><sub><strong>实时插件管理器（36 个内置插件 + 插件浏览器）</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Nord 主题下的简体中文界面，展示本地化侧边栏、语言切换、终端配置文件与字体回退链编辑器" />
      <p align="center"><sub><strong>Fluent 原生本地化与字体回退链</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## 内置插件一览

全部 **36 个内置插件**均可在 **偏好设置 → 插件** 中随时启停（其中 AI 助手 `pawsh.ai` **默认关闭**）；同时支持通过插件浏览器加载沙箱化的第三方 **WebAssembly（`.wasm`）** 与 **Lua（`.lua`）** 外部插件。

<details>
<summary><strong>查看全部 36 个内置插件</strong></summary>

- **远程连接、桌面与文件传输（11）：**
  SSH 客户端（`pawsh.ssh`）、SFTP 2.0 文件管理器（`pawsh.sftp`）、拖拽 SFTP 上传（`pawsh.scp`）、SSH 端口转发隧道与快捷数据库模板（`pawsh.ssh_tunnels`）、RDP 远程桌面（`pawsh.rdp`）、VNC 远程桌面（`pawsh.vnc`）、串口终端含 X/YMODEM（`pawsh.serial`）、Docker / Podman / Kubernetes 容器（`pawsh.containers`）、Mosh 漫游传输（`pawsh.mosh`）、Telnet 与原始 TCP（`pawsh.telnet`）、终端复用器（`pawsh.mux`）。
- **工作区、布局与导航（5）：**
  分屏窗格（`pawsh.split_panes`）、命令面板与快速连接（`pawsh.command_palette`）、标签分组与侧边栏会话（`pawsh.tabs`）、快捷键速查浮层（`pawsh.shortcuts_hud`）、任务栏与 Dock 快速启动（`pawsh.quick_launch`）。
- **效率、自动化、历史与同步（13）：**
  命令片段库 2.0（`pawsh.snippets`）、交互式工作流与 Runbooks（`pawsh.runbooks`）、本地与远程历史侧边栏（`pawsh.history`）、输出触发器 2.0 与捕获输出（`pawsh.triggers`）、会话录制与回放（`pawsh.recorder`）、终端搜索（`pawsh.search`）、命令广播（`pawsh.broadcast`）、OSC 133 语义命令块（`pawsh.command_blocks`）、本地/远程/Fig 智能补全（`pawsh.intellisense`）、实时系统监控条（`pawsh.telemetry`）、通知中心 2.0（`pawsh.notifications`）、加密云与团队同步 2.0（`pawsh.cloud_sync`）、可选自备 Key AI 助手 2.0（`pawsh.ai`，*默认关闭*）。
- **外观、安全与动效（7）：**
  主题与配色工作室（`pawsh.themes`）、窗口特效/壁纸与着色器（`pawsh.window_effects`）、环境视觉隔离与高危命令防护（`pawsh.env_isolation`）、输出关键词高亮（`pawsh.highlighter`）、滚动条与彩色小地图（`pawsh.minimap`）、平滑动效（`pawsh.motion`）、底部状态栏（`pawsh.status_bar`）。

</details>

---

## 下载与安装

### 包管理器安装

#### macOS（Homebrew）

```bash
brew install --cask laolarou726/tap/pawsh
```

后续升级：

```bash
brew upgrade --cask laolarou726/tap/pawsh
```

> **提示（签名与 Gatekeeper 说明）：** 预编译发布包目前为**未签名 / ad-hoc 构建**（尚未启用 macOS Developer ID 公证、Windows Authenticode 或 minisign 签名）。所有官方发布包均通过 HTTPS 强制执行 **SHA-256 校验**（`release-manifest.json` / `SHA256SUMS.txt`），应用内更新配备**更新后健康检查自动回滚**。macOS 首次打开如被 Gatekeeper 拦截，请在 **系统设置 → 隐私与安全性** 中允许打开，或执行：
>
> ```bash
> xattr -dr com.apple.quarantine /Applications/Pawsh.app
> ```

#### Windows（Winget）

```powershell
winget install --id Pawsh.Pawsh --exact
```

后续升级：

```powershell
winget upgrade --id Pawsh.Pawsh --exact
```

#### Nix Flake（Linux 与 macOS）

```bash
nix run github:laolarou726/Pawsh
# 或安装到用户环境：
nix profile install github:laolarou726/Pawsh
```

### 预编译安装包与自动更新

前往 [GitHub Releases](https://github.com/laolarou726/Pawsh/releases) 下载 **macOS**（`.dmg`）、**Windows**（`.exe`、`.zip`）与 **Linux**（`.AppImage`、`.deb`、`.rpm`、`.tar.gz`）安装包与 SHA-256 校验文件。

- **应用内自动更新与故障回滚：** 支持 Windows、macOS、Linux **AppImage** 及用户可写目录的 Linux **`.tar.gz`** 安装，更新前自动保存备份并在新版本启动异常时自动回滚；Flatpak、APT、DNF、AUR 与 Nix 安装方式则展示可一键复制的包管理器升级命令。
- **最小权限 Flatpak 沙箱：** 采用 XDG Desktop Portals、限定 `xdg-{config,data,cache}/pawsh` 目录与只读 `~/.ssh:ro`（已移除宽泛的 `--filesystem=home`）。详见 [`docs/packaging.md`](docs/packaging.md)。

| 平台 | 包管理器 | 安装命令 / 清单文件 |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | `brew install --cask laolarou726/tap/pawsh` · [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb) |
| **Windows** | Winget / Scoop | `winget install --id Pawsh.Pawsh --exact` · [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml) · [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json) |
| **Linux** | AUR / Flatpak / Nix | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) · [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml) · [`flake.nix`](flake.nix) |

### 文件管理器右键菜单（“在此处打开 Pawsh”）

- **Windows 资源管理器：** Windows 安装程序内置可选勾选步骤。
- **macOS 访达快捷操作：** 运行 `./packaging/macos/install-finder-service.sh`
- **Linux（Nautilus、Dolphin、Thunar）：** 运行 `./packaging/linux/install-context-menu.sh --all`

---

## 常用快捷键

在 Pawsh 中随时按下 **`Cmd+/`** *(macOS)* 或 **`Ctrl+Alt+/`** *(Windows / Linux)* 即可打开快捷键速查浮层，也可在 **偏好设置 → 快捷键** 中自由修改任意按键。

| 操作 | macOS | Windows / Linux |
| :--- | :--- | :--- |
| 命令面板与快速连接 | `Cmd+K` | `Ctrl+Shift+K` |
| 新建标签页 / 新建窗口 | `Cmd+T` / `Cmd+N` | `Ctrl+Shift+T` / `Ctrl+Shift+N` |
| 向右分屏 / 向下分屏 | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| 窗格最大化 / 关闭窗格 | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| 跳转上/下一条提示符（OSC 133） | `Cmd+Up` / `Cmd+Down` | `Ctrl+Alt+Up` / `Ctrl+Alt+Down` |
| 模糊搜索命令历史 | `Ctrl+R` | `Ctrl+R` |
| 开关历史记录侧边栏 | `Cmd+Opt+H` | `Ctrl+Alt+H` |
| 开关 Runbooks 抽屉 | `Cmd+Opt+J` | `Ctrl+Alt+J` |
| 开关连接侧边栏 | `Cmd+B` | `Ctrl+Shift+B` |
| 开关 SFTP 文件管理器 | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| 搜索终端内容 | `Cmd+F` | `Ctrl+Shift+F` |
| 触发智能补全 | `Ctrl+Space` | `Ctrl+Space` |
| 打开命令片段抽屉 | `Cmd+Shift+S` | `Ctrl+Shift+S` |
| 快速切换主题 | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Vi 复制模式 / 快速选择提示 | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| 打开偏好设置 | `Cmd+,` | `Ctrl+,` |

---

## 配置、Schema 与隐私安全

配置文件（`config.toml`）、命名启动配置（`launch_configs.toml`）、自定义主题（`themes/`）、外部补全规格（`completions/`）、外部插件（`plugins/external/`）与运行日志（`logs/`）均存放在系统标准配置目录，外部编辑后会自动热重载：

- **macOS：** `~/Library/Application Support/pawsh/`
- **Linux：** `~/.config/pawsh/`
- **Windows：** `%APPDATA%\pawsh\`

- **JSON Schema 校验与安全迁移：** 保存的配置自动带有指向 [`assets/schema/config.schema.json`](assets/schema/config.schema.json) 的 `#:schema` 提示以支持 Taplo / Even Better TOML 自动补全。拼写错误的键会弹出非阻塞未知键提示横幅而不影响启动；损坏文件进入只读恢复模式并自动保存 `config.toml.broken-*` 备份；版本升级（`v0 → v1 → v2`）自动创建迁移前备份；**偏好设置 → 关于** 内置自动脱敏的**导出设置**、带预览差异校验的**导入设置**以及**重置全部设置**。
- **隐私与供应链安全：** SSH 密码、私钥口令、TOTP 密钥、Webhook Token 与 AI API Key 仅存放于系统原生加密凭据库（内存自动清零）。CI 持续运行 `cargo-deny`、Dependabot、8 个夜间 `cargo-fuzz` 模糊测试目标、`proptest` 属性测试、代码覆盖率基线与性能回归守卫。详见 [`SECURITY.md`](SECURITY.md)。

---

## 从源码构建与技术文档

```bash
# 运行完整版 Pawsh（包含全部 36 个内置插件）
cargo run --release -p pawsh-app --bin pawsh

# 以纯核心模式运行（禁用所有插件）
cargo run -p pawsh-app --bin pawsh -- --no-plugins
```

<details>
<summary><strong>CLI 远程控制、启动参数与开发者构建命令</strong></summary>

#### 命令行远程控制（`pawsh cli`）

直接从脚本、编辑器或启动器控制正在运行的 Pawsh 实例：

```bash
pawsh cli new-tab --cwd /path/to/project --cmd "git status"
pawsh cli split-pane --direction right
pawsh cli launch my-workspace
pawsh cli list-sessions --json
pawsh cli set-theme tokyo-night
```

运行 `pawsh --help` 或 `pawsh cli --help` 查看全部启动参数与子命令。

#### 构建环境依赖

- **Rust 工具链：** 版本固定于 [`rust-toolchain.toml`](rust-toolchain.toml)（100% 纯 Rust，无需 OpenSSL、libssh2 或 CMake）。
- **macOS：** Xcode Command Line Tools（`xcode-select --install`）。
- **Windows：** Visual Studio Build Tools（MSVC C++ 工作负载）。
- **Linux：** `libxkbcommon-dev`、`libwayland-dev`、`libxcb1-dev`、`libfontconfig1-dev`、`libvulkan-dev`（或使用 `nix develop`）。

```bash
# 编译极简核心版（编译期排除全部 36 个插件与外部运行时）
cargo build --release -p pawsh-app --no-default-features --bin pawsh

# 运行全量测试、代码检查、国际化与文档计数验证
cargo nextest run --workspace
cargo lint
python3 scripts/check-i18n-keys.py
python3 scripts/check-docs-counts.py
```

</details>

### 深入技术文档与社区指南

- [Pawsh 2.0 升级迁移指南（`docs/migration-2.0.md`）](docs/migration-2.0.md) — 配置迁移、外部插件 ABI v2、Flatpak 与团队同步升级说明
- [架构设计总览（`docs/architecture.md`）](docs/architecture.md) — 5 层 Rust 工作区架构（12 个核心 crate + 36 个内置插件 = 共 48 个 crate）
- [Shell 集成指南（`docs/shell-integration.md`）](docs/shell-integration.md) — 自动免改 rc 注入、OSC 133/7/1337、SSH 远端引导与故障排查
- [内置插件 API 指南（`docs/plugin-api.md`）](docs/plugin-api.md) — `PawshPlugin`、`UiPlugin`、`ServiceRegistry` 与 `HostAction` 契约
- [外部插件开发指南（`docs/plugin-dev-guide_CN.md`）](docs/plugin-dev-guide_CN.md) — `wasmi` 2.0 WASM / Lua 沙箱插件、WIT ABI v2 与 `pawsh-plugin-sdk`（[English](docs/plugin-dev-guide.md)）
- [无障碍指南（`docs/accessibility.md`）](docs/accessibility.md) — AccessKit 0.24、Linux AT-SPI2、VoiceOver、UIA、全键盘导航与高对比度
- [打包与自动更新指南（`docs/packaging.md`）](docs/packaging.md) — 更新渠道、健康检查回滚、Flatpak 权限与 Nix Flake
- [参与翻译（`docs/translating.md`）](docs/translating.md) — Fluent（`.ftl`）多语言社区翻译指南
- [性能基准报告（`docs/benchmarks.md`）](docs/benchmarks.md) — Criterion 基准测试与 PTY 压测数据
- [视觉设计规范（`docs/design-spec.md`）](docs/design-spec.md) — UI 色彩、间距与交互规范
- [贡献指南（`CONTRIBUTING.md`）](CONTRIBUTING.md) · [安全策略（`SECURITY.md`）](SECURITY.md) · [行为准则（`CODE_OF_CONDUCT.md`）](CODE_OF_CONDUCT.md) · [更新日志（`CHANGELOG_CN.md`）](CHANGELOG_CN.md)

---

## 开源协议

基于 [MIT License](LICENSE) 开源。
