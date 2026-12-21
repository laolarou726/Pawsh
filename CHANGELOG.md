# Changelog

**English** | [简体中文](CHANGELOG_CN.md)

All notable changes to **Pawsh** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0] - 2026-12-21

### Highlights

Introduces bilingual release notes embedded into the About tab and release manifests, migrates drag-and-drop transfers to pipelined recursive SFTP, upgrades IntelliSense to an async non-blocking completion engine with prompt-derived CWD path resolution, and polishes UI craft with hover motion transitions, linear-light vibrant backdrop blur, and authoritative WinRT/XDG system accent tracking.

### Added

- **Embedded Bilingual Release Notes & Manifest Archive**: `CHANGELOG.md` / `CHANGELOG_CN.md` extraction (`scripts/extract-release-notes.py`), build-time What's New notes in the About tab (`build.rs` + `release_notes.rs`), localized GitHub Release notes, `release-notes.json` archive, and website notification hook.
- **Pipelined Recursive SFTP Multi-Path Uploads**: Added `SftpClient::upload_paths` and `SftpTransferSummary` in `pawsh-ssh`, migrating `pawsh.scp` drag-and-drop file and folder uploads to pipelined SFTP.
- **Async IntelliSense Engine (`pawsh.intellisense`)**: Non-blocking completion worker with lock-free `PromptSnapshot` CWD hints from `pawsh-term`, chained completions after accept, richer command specs, and improved history/path scoring.
- **Hover Motion & Vibrant Acrylic Blur**: Added `HoverMotionElement` in `pawsh-motion` and linear-light dual-scale `build_vibrant_backdrop_image_padded` (`1/2`-scale adaptive-throttled blur) across `pawsh-components`, `pawsh-app`, and built-in plugins.
- **Authoritative System Accent Tracking**: WinRT `UISettings::GetColorValue(Accent)` + live `ColorValuesChanged`/Win32/registry listener on Windows and XDG Desktop Portal accent detection on Linux.

### Changed

- Upgraded `TerminalCanvasCache` row slots to `Arc::ptr_eq` immutable row identity checks for lower idle/partial-frame overhead, and added OSC 133 `clear-all` active prompt invalidation.
- Regenerated full-bleed Windows `.ico` / `256x256` icon assets and added `--target` filtering to `scripts/generate-icons.py`.
- Polished titlebar, plugin windows, OOBE, terminal settings, and built-in plugin hover transitions.

## [0.4.0] - 2026-12-21

### Highlights

Expanded from 16 to **22 built-in toggleable plugins** with Chrome-like tab groups and a tree sidebar, SIMD console search, a GPU scrollback minimap, zero-knowledge encrypted cloud sync, native OS command notifications, and an interactive shortcuts HUD.

### Added

- **Tab Groups & Tree Sidebar (`pawsh.tabs`)**: Collapsible colored tab groups, pinned tabs, spring drag-and-drop reordering, right-click context menus, per-session watermarks, unread badges, and a left tab-tree sidebar.
- **Console Search (`pawsh.search`)**: Incremental SIMD scrollback search with viewport match highlights, regex, whole-word matching, and match navigation.
- **Scrollbar & Minimap (`pawsh.minimap`)**: GPU-painted strided scrollback minimap with search match markers.
- **Command Notifications (`pawsh.notifications`)**: Native desktop notifications when long-running commands finish, with duration thresholds, exit-code filters, and click-to-focus.
- **Settings Cloud Sync (`pawsh.cloud_sync`)**: Zero-knowledge end-to-end encrypted configuration sync via GitHub Gist, WebDAV, S3-compatible storage, or a local synced folder.
- **Shortcuts Cheat Sheet HUD (`pawsh.shortcuts_hud`)**: Modifier-hold frosted overlay previewing active Core and plugin keyboard shortcuts.
- **Close Confirmation & Live Command Titles**: Confirmation modal when closing windows with active local or SSH sessions, plus real-time running command titles in tabs and window chrome.

### Changed

- Interactive `TextEditState` inputs and expanded UI extension hooks across `pawsh-motion`, `pawsh-components`, `pawsh-ui`, and built-in plugins.
- Terminal engine (`pawsh-term`) upgrades for strided scrollback minimap, incremental search, selection, and PTY/OSC 133 handling.
- Upgraded SSH, SFTP, SCP, Tunnels, Telemetry, IntelliSense, Command Blocks, Highlighter, Broadcast, and Environment Isolation plugins.

## [0.3.0] - 2026-12-20

### Added

- **IME Composition (`EntityInputHandler`)**: Native CJK and multi-language Input Method Editor support across terminal panes and UI inputs.
- **Sub-Pixel Smooth Scrolling**: Policy-aware smooth scroll physics for terminal viewports (with overscan row) and UI scroll containers, plus toggle and command in `pawsh.motion`.
- **Linux CJK Font Resolver**: Static CJK font fallback prioritization and Linux UI font resolution.

### Changed

- Padded acrylic backdrop blur and equal-height card flex layouts in `pawsh-components`.
- Disabled built-in auto-updater on Linux installations (`.deb`, `.rpm`, AppImage, tarball) so system package managers own updates.

## [0.2.0] - 2026-12-20

### Added

- **Built-in GitHub Releases Auto-Updater**: Background update checks, Stable/Prerelease channels, mandatory SHA-256 verification, in-place restart on Windows and macOS, and unified **About** preferences tab.
- **`pawsh-components` & `pawsh-motion` Crates**: Standalone GPUI 0.3 component library, acrylic surface primitives, spring/easing motion engine with `reduce_motion` support, and interactive Motion preferences tab.
- **Managed OSC 133 Shell Auto-Config**: Automatic shell integration setup in `pawsh.command_blocks`.

### Changed

- Migrated all 16 built-in plugins and live workspace backdrop blur to `pawsh-components`, `pawsh-motion`, and `sysinfo 0.40`.
- Added Windows GUI PE subsystem verification to `scripts/package-windows.ps1`.

## [0.1.0] - 2026-12-20

### Added

- **Core GPU Terminal Engine**: Cross-platform Rust + GPUI 0.3 terminal with two-tier GPU glyph canvas (`AsciiDirect` + cached `Shaped` CJK/Emoji/Nerd Font shaper), off-thread VTE/PTY worker (`alacritty_terminal` + `portable-pty`), OSC 133/OSC 7 tracking, and multi-font fallback chain.
- **Universal 16-Plugin Microkernel**: Fault-isolated `PluginHost` with live toggling, `--no-plugins` / `--no-default-features` pure Core mode, OOBE guided setup wizard, multi-window `WorkspaceHub`, and bilingual `en` / `zh-CN` localization.
- **Pure-Rust SSH Suite**: `russh 0.66` (`ring`) SSH client, OS credential vault (Apple Keychain, Windows Hello, Linux Secret Service), SSH Agent & FIDO2/YubiKey prompts, `ProxyJump` & HTTP/SOCKS5 proxies, SFTP v3 dual-pane browser, drag-and-drop transfer, `-L`/`-R`/`-D` port-forwarding tunnels, and real-time system telemetry.
- **Productivity & Appearance Plugins**: Command Palette & Quick Connect, recursive Split Panes, multi-window Command Broadcast, OSC 133 Command Blocks, IntelliSense completion, SIMD Output Highlighting, 10 Light/Dark themes + 32-slot Color Studio, Acrylic Window Effects, Visual Environment Isolation, and Status Bar.
- **6-Target CI/CD & Packaging**: Multi-format builds for macOS (`arm64`/`x86_64` `.dmg`), Windows (`x86_64`/`arm64` `.exe` & `.zip`), and Linux (`x86_64`/`arm64` `.AppImage`, `.deb`, `.rpm`, `.tar.gz`) with `SHA256SUMS.txt` and `release-manifest.json`.
