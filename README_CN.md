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
    <a href="https://github.com/laolarou726/Pawsh/releases"><img alt="Version 1.7.10" src="https://img.shields.io/badge/Version-1.7.10-3b82f6" /></a>
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="Built with Rust" src="https://img.shields.io/badge/Built%20with-Rust-orange?logo=rust" />
    <img alt="31 Modular Plugins" src="https://img.shields.io/badge/Plugins-31%20Built--in%20%2B%20WASM%2FLua-10b981" />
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

大多数终端往往让你在“简陋的轻量窗口”和“厚重臃肿的全家桶”之间二选一。**Pawsh** 以极致流畅的原生 GPU 终端为核心，搭配 **31 个可随时开关的内置模块**——需要时打开，不需要时关闭，全程无需重启。

- **丝滑流畅，处处顺手** — GPU 加速渲染在海量日志或构建输出下依然流畅跟手；清晰渲染编程连字、中日韩文字与 Emoji，原生支持可点击超链接与终端内联图像。
- **模块化设计，拒绝臃肿** — 需要 SSH、SFTP、分屏、智能补全、命令片段或会话录制？一键启用即可。想要纯净极简的终端？在 **偏好设置 → 插件** 中随时关闭不需要的功能（或使用 `--no-plugins` 启动纯核心模式）。
- **所有远程连接，尽在一处** — 原生集成 **SSH**、**SFTP**、**端口转发隧道**、**Docker / Podman / Kubernetes**、**Mosh**、**串口**、**Telnet / 原始 TCP** 以及 **`tmux`**，通过统一侧边栏按协议一键筛选与管理。
- **日常操作更安心** — 内置多行粘贴预览确认、**PROD / STAGING / DEV** 环境视觉隔离与高危命令拦截提示，所有密码和私钥口令均由操作系统凭据库加密保管。
- **高度可定制** — 内置 10 套明暗主题、实时配色工作室、社区主题导入、亚克力半透明与自定义壁纸、自定义快捷键、端到端加密云同步、第三方 **WASM / Lua** 插件支持，以及原生 **English / 简体中文** 双语界面。

---

## 界面与核心体验

### 分屏工作区、智能补全与彩色小地图

自由水平或垂直分屏，跨窗口拖拽合并或拆出标签页（支持顶部标签栏、左侧列表或双处同时显示），配合带退出码与耗时显示的命令块和彩色滚动小地图，高效驾驭多任务开发。按下 `Ctrl+Space` 即可呼出 **IntelliSense 智能补全**，支持 CLI 子命令、参数说明、本地路径以及远程 SSH 历史记录与目录补全。

<p align="center">
  <img src="assets/screenshots/split-intellisense.png" alt="Tokyo Night 主题下的分屏工作区、实时 IntelliSense 智能补全弹窗、彩色滚动小地图与命令块耗时徽章" width="100%" />
</p>

---

### 命令面板与日常提效工具

按下 `Cmd+K` *(macOS)* 或 `Ctrl+Shift+K` *(Windows / Linux)*，模糊搜索已保存主机、快速连接目标、工作台命令和带变量模板的命令片段。Pawsh 还内置快速终端搜索、多窗格命令广播、自动化输出触发器、带敏感信息自动脱敏的会话录制与回放（`.cast` / `.html` / `.txt`）、长耗时命令完成桌面通知，以及**可选启用的 AI 助手**（默认关闭，支持自备 API Key 或本地 Ollama，绝不自动执行命令）。

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Tokyo Night 主题下的命令面板与快速连接弹窗，支持模糊搜索主机与工作台命令" width="100%" />
</p>

---

### 统一多协议连接、SFTP 与系统凭据安全

在统一的连接侧边栏中通过协议筛选标签轻松切换 SSH、Mosh、容器、串口与终端复用器。支持与 `~/.ssh/config` 双向实时同步，内置 **SSH 密钥管理器**（含一键 `ssh-copy-id`），并支持直接从 **Termius、Tabby、MobaXterm、Xshell、PuTTY 和 FinalShell** 导入已有主机。

所有密码与私钥口令均交由系统原生加密库保管（**Apple Keychain**、**Windows Hello 与凭据管理器** 或 **Linux Secret Service**），绝不以明文写入配置文件。内置双栏 **SFTP 文件管理器**支持跟随终端当前目录、拖拽上传下载、调用本地编辑器远程编辑并自动回传、断点续传以及可视化端口转发隧道。

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Rosé Pine 主题下的多协议连接侧边栏与 SSH 安全设置，展示 Windows Hello 凭据库与 OpenSSH 双向同步" width="100%" />
</p>

---

### 主题库、实时配色工作室与窗口视觉效果

内置 **10 套精选明暗主题**，支持跟随系统深浅色与系统强调色自动切换，也可导入 **iTerm2、Alacritty、Kitty、Base16 与 Windows Terminal** 社区配色。在实时 **配色工作室** 中微调任意颜色并即时查看可读性对比度评级，还能自由定制亚克力毛玻璃、自定义背景壁纸与柔和视觉特效。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Pawsh Porcelain 浅色主题下的主题设置页，展示跟随系统外观、系统强调色与 10 套内置主题" />
      <p align="center"><sub><strong>主题库（浅色模式）</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="Catppuccin Mocha 主题下的实时配色工作室，展示实时终端预览、RGB/HSL 滑块、对比度徽章与 ANSI 调色板" />
      <p align="center"><sub><strong>实时配色工作室</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### 模块化插件与原生双语界面

Pawsh 的每一项扩展功能都是独立插件，可在 **偏好设置 → 插件** 中实时开关，也可一键切换至“仅保留核心终端”。界面支持 **简体中文** 与 **English** 无缝热切换，内置直观的多字体回退链编辑器（图标字体、英文等宽、中文字体与 Emoji 自由排序），并支持通过 GitHub Gist、WebDAV、S3 或云盘目录进行端到端加密的个人/团队配置同步。

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Dracula 主题下的插件管理器，展示 31 个内置插件的实时开关与全部启用/全部禁用控制" />
      <p align="center"><sub><strong>实时插件管理器（31 个内置插件）</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Nord 主题下的简体中文界面，展示本地化侧边栏、语言切换、终端配置文件与字体回退链编辑器" />
      <p align="center"><sub><strong>原生简体中文界面与字体回退链</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## 内置插件一览

全部 **31 个内置插件**均可在 **偏好设置 → 插件** 中随时启停（其中 AI 助手**默认关闭**）；同时支持加载第三方沙箱化的 **WebAssembly（`.wasm`）** 与 **Lua（`.lua`）** 外部插件。

<details>
<summary><strong>查看全部 31 个内置插件</strong></summary>

- **远程连接与传输（9）：** SSH 客户端、SFTP 文件管理器、拖拽上传、端口转发隧道、串口终端、Docker / Podman / Kubernetes 容器、Mosh、Telnet 与原始 TCP、终端复用器（`tmux -CC` 与 Pawsh Mux）。
- **工作区与导航（4）：** 分屏窗格、命令面板与快速连接、标签分组与侧边栏会话、快捷键速查浮层。
- **效率、自动化与同步（11）：** 命令片段库、输出触发器、会话录制与回放、终端搜索、命令广播、语义命令块、本地与远程智能补全、实时系统监控条、桌面通知、加密云与团队同步、可选自备 Key AI 助手 *（默认关闭）*。
- **外观与动效（7）：** 主题与配色工作室、窗口特效与壁纸、环境视觉隔离与高危命令防护、输出关键词高亮、滚动条与彩色小地图、平滑动效、底部状态栏。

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

> **提示（macOS Gatekeeper）：** 预编译 macOS 应用目前采用 ad-hoc 签名，尚未经过 Apple 公证。如首次打开被系统拦截，请在 **系统设置 → 隐私与安全性** 中允许打开，或执行：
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

### 预编译安装包

前往 [GitHub Releases](https://github.com/laolarou726/Pawsh/releases) 下载 **macOS**（`.dmg`）、**Windows**（`.exe`、`.zip`）与 **Linux**（`.AppImage`、`.deb`、`.rpm`、`.tar.gz`）安装包与校验文件。

仓库 [`packaging/`](packaging/) 目录同步维护了主流包管理器清单，并在正式版发布时自动推送更新：

| 平台 | 包管理器 | 安装命令 / 清单文件 |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | `brew install --cask laolarou726/tap/pawsh` · [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb) |
| **Windows** | Winget / Scoop | `winget install --id Pawsh.Pawsh --exact` · [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml) · [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json) |
| **Linux** | AUR / Flatpak | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) · [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml) |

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
| 开关连接侧边栏 | `Cmd+B` | `Ctrl+Shift+B` |
| 开关 SFTP 文件管理器 | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| 搜索终端内容 | `Cmd+F` | `Ctrl+Shift+F` |
| 触发智能补全 | `Ctrl+Space` | `Ctrl+Space` |
| 打开命令片段抽屉 | `Cmd+Shift+S` | `Ctrl+Shift+S` |
| 快速切换主题 | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Vi 复制模式 / 快速选择提示 | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| 打开偏好设置 | `Cmd+,` | `Ctrl+,` |

---

## 配置与隐私安全

配置文件（`config.toml`）、自定义主题（`themes/`）、外部插件（`plugins/external/`）与运行日志（`logs/`）均存放在系统标准配置目录，外部编辑配置与主题文件后会自动热重载：

- **macOS：** `~/Library/Application Support/pawsh/`
- **Linux：** `~/.config/pawsh/`
- **Windows：** `%APPDATA%\pawsh\`

**隐私与安全优先：** SSH 密码、私钥口令、代理凭据与可选 AI API Key 仅保存在系统原生加密凭据库中，绝不写入 `config.toml`；开启云同步或团队同步时，所有数据在上传前均在本地完成端到端加密。

---

## 从源码构建与技术文档

如果你想自行编译 Pawsh、通过命令行脚本控制终端，或深入了解底层设计：

```bash
# 运行完整版 Pawsh（包含全部内置插件）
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
pawsh cli list-sessions --json
pawsh cli set-theme tokyo-night
```

运行 `pawsh --help` 或 `pawsh cli --help` 查看全部启动参数与子命令。

#### 构建环境依赖

- **Rust 工具链：** 版本固定于 [`rust-toolchain.toml`](rust-toolchain.toml)（无需 OpenSSL、libssh2 或 CMake）。
- **macOS：** Xcode Command Line Tools（`xcode-select --install`）。
- **Windows：** Visual Studio Build Tools（MSVC C++ 工作负载）。
- **Linux：** `libxkbcommon-dev`、`libwayland-dev`、`libxcb1-dev`、`libfontconfig1-dev`、`libvulkan-dev`。

```bash
# 编译极简核心版（编译期排除所有插件）
cargo build --release -p pawsh-app --no-default-features --bin pawsh

# 运行全量测试与代码检查
cargo nextest run --workspace
cargo lint
```

</details>

### 深入技术文档

- [架构设计总览（`docs/architecture.md`）](docs/architecture.md) — 5 层 Rust Workspace 架构与模块划分
- [插件开发指南（`docs/plugin-api.md`）](docs/plugin-api.md) — 内置插件与 WASM / Lua 外部插件 API
- [性能基准报告（`docs/benchmarks.md`）](docs/benchmarks.md) — Criterion 基准测试与 PTY 压测数据
- [视觉设计规范（`docs/design-spec.md`）](docs/design-spec.md) — UI 色彩、间距与交互规范
- [更新日志（`CHANGELOG_CN.md`）](CHANGELOG_CN.md) — 完整版本演进记录

---

## 开源协议

基于 [MIT License](LICENSE) 开源。
