# 更新日志

[English](CHANGELOG.md) | **简体中文**

本文件记录 **Pawsh** 的所有重要变更。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

## [Unreleased]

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
