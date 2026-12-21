<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh App Icon" src="assets/icons/pawsh-dark-1024.png" width="120" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>A high-performance, modular, cross-platform GPU terminal emulator &amp; pure-Rust SSH workstation built with Rust + GPUI 0.3.</strong>
  </p>

  <p>
    <img alt="Rust 1.100.1+" src="https://img.shields.io/badge/Rust-1.100.1%2B%20(Edition%202024)-orange?logo=rust" />
    <img alt="GPUI 0.3" src="https://img.shields.io/badge/UI-GPUI%200.3-3b82f6" />
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="16 Built-in Plugins" src="https://img.shields.io/badge/Plugins-16%20Built--in-10b981" />
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-blue" /></a>
  </p>

  <p>
    <strong>English</strong> &nbsp;|&nbsp; <a href="README_CN.md">简体中文</a>
  </p>

  <p>
    <img src="assets/screenshots/hero-workspace.png" alt="Pawsh workspace showing the SSH sidebar, real-time system telemetry bar, SIMD output highlighting, CJK & TrueColor rendering, and status bar in Pawsh Obsidian" width="100%" />
  </p>
</div>

---

## Why Pawsh?

Most modern terminals force a choice between a bare-bones emulator and a bloated monolith. **Pawsh** combines a **zero-stall GPU terminal microkernel** with **16 independently toggleable built-in plugins** in a strict 5-layer Rust workspace:

- **Zero-Overhead Microkernel:** Every non-core capability—SSH, SFTP, SCP, port-forwarding tunnels, split panes, command palette, broadcast, OSC 133 command blocks, IntelliSense, output highlighting, telemetry, themes, acrylic backdrop, environment isolation, status bar, and smooth motion—is an optional plugin. Disable them all live (**Preferences → Plugins**), at launch (`--no-plugins`), or at compile time (`--no-default-features`) to run a lean, opaque native terminal with zero plugin overhead.
- **Built for Throughput & Low Tail Latency:** Off-thread VTE parsing and bounded PTY I/O (`<= 4 MiB` flow control) publish incremental copy-on-write snapshots (`16B Copy CompactCell` + `ArcSwap`) to isolated per-pane GPUI entities painted by a two-tier GPU renderer (zero-shaping ASCII glyph atlas + cached CJK/Emoji/Nerd Font shaper).
- **Pure-Rust Enterprise SSH Stack:** Powered by `russh 0.66` (`ring`) with zero OpenSSL, libssh2, or CMake dependencies—complete with OS Credential Vault integration, SSH Agent discovery, FIDO2/YubiKey touch prompts, multi-hop `ProxyJump`, HTTP CONNECT/SOCKS5 proxies, seamless auto-reconnect, SFTP v3, drag-and-drop SCP, and `-L`/`-R`/`-D` tunneling.
- **Native Bilingual UI (`en` / `zh-CN`):** Lock-free `ArcSwap` internationalization registry supporting live switching between **Follow System**, **English**, and **简体中文** across Core and all 16 plugins.

---

## Features & Screenshots

### Core GPU Terminal Engine & Multi-Font Pipeline

Always available—even when all 16 plugins are disabled:

- **Off-Thread VTE & Bounded PTY Engine (`pawsh-term`):** Built on `alacritty_terminal` + `vte` with 16/256-color & 24-bit TrueColor RGB, bold/italic/dim/underline/double-underline/undercurl/strikethrough/inverse, wide CJK & ZWJ emoji alignment, alternate screen, bracketed paste, SGR mouse reporting, OSC 0/2 titles, OSC 133 shell markers, and configurable scrollback (default 10,000 lines).
- **Zero-Stall Concurrency (`SessionWorkerHandle`):** Dedicated background Tokio worker with 64 KiB slab PTY reader, bounded channel backpressure (`<= 4 MiB`), adaptive burst coalescing, 32 KiB cooperative UI yields, incremental `Term::damage()` copy-on-write snapshots (`16B Copy CompactCell` + `Arc<TerminalRow>` reuse), SIMD `memchr` scrollback search, and lock-free `ArcSwap` snapshot & input encoding.
- **Two-Tier GPU Terminal Canvas (`pawsh-app::terminal_pane`):**
  - Per-pane `Entity<TerminalPaneView>` isolation ensures output bursts, cursor blink, selection drags, and scrolling never re-render workbench chrome or sibling panes.
  - **Tier 1 (`AsciiDirect`):** Zero-shaping direct glyph painting (`window.paint_glyph`) backed by a pre-populated 4×95 printable ASCII atlas aligned to GPUI `ShapedLine` with 0px baseline delta.
  - **Tier 2 (`Shaped`):** Coalesced `RunStyleKey` batching, contiguous 2-column CJK shaping, scroll-resilient content-hash LRU row cache (512 entries), and PUA/icon/ZWJ grapheme cache (1,024 entries).
- **Multi-Font Fallback Chain & Ergonomics:** Ordered **Icon/Nerd Font → English Mono → Chinese/CJK → Emoji** fallback editor, 4 cursor blink modes (**Solid**, **Blink**, **Fade**, **Pulse**), word/line/block selection, copy-on-select, fractional trackpad scrolling, overlay scrollbar, font zoom, and multi-window `WorkspaceHub`.
- **Minimal Native Chrome & Diagnostics:** Frameless `38px` titlebar (`IconName::Pawsh` brand mark on Windows/Linux, macOS traffic-light spacer), core tab strip, `+` New Local Tab, right-docked `420px` **Preferences** drawer (`Terminal` + `Plugins`), and non-blocking rotating file logs with hot-reloadable log levels.

---

### Pure-Rust Enterprise SSH, SFTP, SCP & Tunnels

- **SSH Client (`pawsh.ssh`):** Pure-Rust `russh 0.66` (`ring`, zero OpenSSL/libssh2/CMake) transport, `~/.ssh/config` importer, `~/.ssh/known_hosts` SHA-256 verification, collapsible `264px` sidebar (active sessions, favorites, groups, tags, color badges, and environment pills), Host Editor & auth/host-key modals, multi-hop `ProxyJump`, HTTP CONNECT/SOCKS5 proxies, and Quick Connect provider.
- **Hardware-Backed Security & Seamless Reconnect:** Integrates natively with **Apple Keychain**, **Windows Hello & Credential Manager**, and **Linux Secret Service**—plaintext passwords and passphrases are never written to TOML. Includes unified SSH Agent discovery (Windows OpenSSH named pipe, 1Password, PuTTY Pageant, Unix `$SSH_AUTH_SOCK`), FIDO2/YubiKey touch prompts, and sleep/wake/network-change auto-reconnect.
- **SFTP File Transfer (`pawsh.sftp`):** Pipelined SFTP v3 dual-pane file manager and transfer queue that opens as a session-bound right drawer (`Cmd+Shift+E` / `Ctrl+Shift+E`), a workspace tab, or a standalone OS window.
- **Drag-and-Drop SCP (`pawsh.scp`):** Drop local files and folders directly onto SSH terminal panes to upload via SCP with automatic SFTP fallback, configurable destination paths, and transfer history.
- **SSH Port-Forwarding Tunnels (`pawsh.ssh_tunnels`):** Manage Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) tunnels with live RX/TX traffic counters, port conflict hints, and `~/.ssh/config` import.

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="SSH sidebar and SSH Security Preferences showing Windows Hello & Credential Manager, credential policy toggles, and SSH agent discovery in Rosé Pine" width="100%" />
</p>

---

### Developer Productivity Suite

- **Command Palette & Quick Connect (`pawsh.command_palette`):** Raycast-style `560px` omni-search modal (`Cmd+K` / `Ctrl+Shift+K`) fuzzy-searching every active Core/plugin command and Quick Connect target (works seamlessly even when `pawsh.ssh` is disabled).
- **Recursive Split Panes (`pawsh.split_panes`):** Arbitrary horizontal and vertical binary split layouts, drag-resizable dividers, conditional `24px` pane headers, focus ring, and pane zoom. Disabling promotes open splits to standalone tabs without killing running shells.
- **Multi-Window Command Broadcast (`pawsh.broadcast`):** Multi-select terminal panes across tabs and windows and broadcast commands simultaneously from a single input bar.
- **Semantic Command Blocks (`pawsh.command_blocks`):** OSC 133 command block gutters with exit codes, execution duration, collapse/expand, quick copy (command or output), and built-in shell integration snippets for Bash, Zsh, Fish, and PowerShell.
- **Terminal IntelliSense (`pawsh.intellisense`):** Cursor-anchored completion popup (`Ctrl+Space`) backed by a zero-allocation CLI spec catalog (Git, Docker, Kubernetes, Rust/Cargo, JS, Go, Python, SSH/transfer, systemd, and Unix tools), multi-shell history indexing, and filesystem paths.
- **SIMD Output Highlighting (`pawsh.highlighter`):** Dual Aho-Corasick + `RegexSet` prefiltered highlighting engine with 4 curated preset packs (**Log Levels**, **HTTP Status**, **Network & IDs**, **Git Diff**) plus custom keyword/regex rules and live hot-swap.
- **Real-Time System Telemetry (`pawsh.telemetry`):** Live CPU utilization & model, memory usage, network RX/TX rates, load average, and uptime for both local and remote SSH sessions. Dockable to **Top Bar**, **Bottom Bar**, or **Status Bar** in 4 visual styles (**Compact**, **Bars**, **Detailed**, **Minimal**).

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Command Palette & Quick Connect modal in Tokyo Night showing fuzzy-searchable SSH hosts and Core commands" width="100%" />
</p>

---

### Themes, Color Studio, Acrylic & Environment Isolation

- **Themes & 32-Slot Color Studio (`pawsh.themes`):** 10 curated built-in Light & Dark themes (**Pawsh Obsidian**, **Pawsh Porcelain**, **Tokyo Night**, **Tokyo Night Day**, **Catppuccin Mocha**, **Catppuccin Latte**, **Dracula**, **Nord**, **Rosé Pine**, **Gruvbox Dark**), **Follow System Appearance** Light/Dark switching, `themes/*.toml` persistence, Quick Theme Switcher (`Cmd+Alt+T`), and a 32-slot Hex/RGB/HSL live color editor with real-time WCAG contrast badges.
- **Window Effects & Acrylic (`pawsh.window_effects`):** OS-native **Acrylic / Vibrancy**, **Transparent**, and **Opaque** backdrop modes (`Cmd+Alt+U`), live window & chrome opacity sliders, terminal padding, focus glow, and dim unfocused panes. Disabling restores solid opaque surfaces.
- **Visual Environment Isolation (`pawsh.env_isolation`):** Custom titlebar color washes, highlighted borders, subtle background watermarks, and per-pane badges for **PROD**, **STAGING**, **DEV**, **TESTING**, **SANDBOX**, and custom glob/host rules to help prevent production mistakes.
- **Status Bar (`pawsh.status_bar`) & Smooth Motion (`pawsh.motion`):** Quiet `26px` bottom workspace status bar hosting session status, grid dimensions, zoom chip, and plugin segments; easing curves and 30fps breathing cursor animations that automatically respect OS `reduce_motion`.

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Pawsh Porcelain light theme with the 10-theme catalog and Follow System Appearance toggle" />
      <p align="center"><sub><strong>Themes Catalog (Light Mode)</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="32-slot live Color Studio with Hex/RGB/HSL sliders, WCAG contrast badge, and ANSI palette in Catppuccin Mocha" />
      <p align="center"><sub><strong>32-Slot Live Color Studio</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### Universal Plugin Platform & Bilingual UI (`en` / `zh-CN`)

- **Live Plugin Lifecycle (`Preferences → Plugins`):** Toggle any of the 16 built-in plugins ON or OFF live without restarting, or switch to **Disable All (Core Only)** in one click. The fault-isolated `PluginHost` automatically purges disabled plugins' hooks, commands, translations, and keybindings with zero dangling state.
- **Bilingual Localization (`en` / `zh-CN`):** Lock-free `ArcSwap<I18nSnapshot>` registry covering Core and every plugin with instant hot-swap between **Follow System**, **English**, and **简体中文** (plus `PAWSH_LOCALE` override).

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Preferences Plugins manager listing all 16 active toggleable plugins and Enable All / Disable All controls in Dracula" />
      <p align="center"><sub><strong>Plugin Manager (16 of 16 Active)</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Simplified Chinese localized Pawsh interface showing the Multi-Font Fallback Chain editor and SSH sidebar in Nord" />
      <p align="center"><sub><strong>Simplified Chinese UI &amp; Multi-Font Chain</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## Built-in Toggleable Plugins (16)

Every plugin can be toggled live in **Preferences → Plugins** or excluded at compile time via its Cargo feature flag in `crates/pawsh-app/Cargo.toml`:

| Plugin | ID | Cargo Feature | Category | Description |
| :--- | :--- | :--- | :--- | :--- |
| **SSH Client** | `pawsh.ssh` | `plugin-ssh` | Transport | Pure-Rust `russh 0.66` transport, `~/.ssh/config` import, `known_hosts` SHA-256 verification, OS Credential Vault, SSH agents & FIDO2 keys, `ProxyJump`, HTTP/SOCKS5 proxies, seamless reconnect, `264px` sidebar & modals. |
| **SFTP File Transfer** | `pawsh.sftp` | `plugin-sftp` | Transport | Pipelined SFTP v3 dual-pane file manager & transfer queue (session-bound drawer, tab, or standalone window). |
| **Drag-and-Drop SCP** | `pawsh.scp` | `plugin-scp` | Transport | Drop local files/folders onto SSH terminal panes to upload via SCP with automatic SFTP fallback. |
| **SSH Tunnels** | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | Transport | Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) port-forward manager with live traffic counters & conflict hints. |
| **Split Panes** | `pawsh.split_panes` | `plugin-split-panes` | Layout | Recursive horizontal/vertical splits, drag-resizable dividers, pane headers, zoom, and safe tab promotion on disable. |
| **Command Palette** | `pawsh.command_palette` | `plugin-command-palette` | Navigation | Raycast-style `560px` Command Palette & Quick Connect omni-search modal. |
| **Command Broadcast** | `pawsh.broadcast` | `plugin-broadcast` | Utility | Multi-select panes across tabs and windows and broadcast input from a single bar. |
| **Command Blocks (OSC 133)** | `pawsh.command_blocks` | `plugin-command-blocks` | Utility | Semantic command block gutters, exit codes, duration, collapse/expand, copy actions & shell integration snippets. |
| **IntelliSense** | `pawsh.intellisense` | `plugin-intellisense` | Utility | Cursor-anchored completion popup for CLI commands/flags, shell history, and filesystem paths. |
| **Output Highlighting** | `pawsh.highlighter` | `plugin-highlighter` | Appearance | Dual Aho-Corasick + `RegexSet` keyword & regex highlighting with 4 curated presets and live hot-swap. |
| **System Info Telemetry** | `pawsh.telemetry` | `plugin-telemetry` | Utility | Real-time CPU, memory, network RX/TX, load & uptime bar for local and SSH sessions (Top/Bottom/Status Bar). |
| **Themes & Color Studio** | `pawsh.themes` | `plugin-themes` | Appearance | 10 curated Light/Dark themes, Follow System switching, `themes/*.toml`, Quick Switcher, and 32-slot WCAG color editor. |
| **Window Effects & Acrylic** | `pawsh.window_effects` | `plugin-window-effects` | Appearance | OS-native Acrylic/Vibrancy/Transparent/Opaque modes, live opacity sliders, padding, focus glow & dim unfocused panes. |
| **Environment Isolation** | `pawsh.env_isolation` | `plugin-env-isolation` | Appearance | Top-bar color washes, borders, watermarks & badges for Prod/Staging/Dev/custom host rules. |
| **Status Bar** | `pawsh.status_bar` | `plugin-status-bar` | Chrome | Quiet `26px` bottom workspace status bar hosting session status, grid dimensions, zoom chip & plugin segments. |
| **Smooth Motion** | `pawsh.motion` | `plugin-motion` | Appearance | Easing curves, panel/modal glides & 30fps breathing cursor (respects OS `reduce_motion`). |

---

## Performance Highlights (Apple M3 Pro — Before vs. After)

Measured via Criterion (`--baseline before`), gated `TrackingAlloc`, and release PTY stress tests (full 41-benchmark report in [`docs/benchmarks.md`](docs/benchmarks.md)):

| Workload | Before | After | Improvement |
| :--- | :---: | :---: | :---: |
| 4-Pane Snapshot Clone (`200×60`) | `153.70 µs` (`1.92 MB`) | **`15.81 ns` (`0 B`)** | **9,719× faster** |
| Idle Cursor Blink Prep (`200×60` / `4× 100×30`) | `169.2 µs` / `260.1 µs` | **`254.5 ns` / `541.1 ns`** | **665× / 481× faster · 0 allocs** |
| 120Hz Contended UI Snapshot (`p99`) | `707.4 µs` | **`1.08 µs`** | **655× lower tail latency** |
| 60Hz Contended Input Encode (`p99`) | `960.0 µs` | **`6.50 µs`** | **148× lower tail latency** |
| 1-Row Dirty Canvas Prep (`200×60`) | `169.67 µs` (`60` shapes) | **`1.28 µs` (`0` shapes)** | **132× faster · 270× less RAM** |
| 1-Line Scroll Canvas Prep (`200×60`) | `170.06 µs` (`60` shapes) | **`2.37 µs` (`0` shapes)** | **71.7× faster · 59/60 LRU hits** |
| 31.3 MiB Real PTY Flood (Throughput / Peak Queue) | `4.21 MiB/s` · `29.76 MiB` | **`47.92 MiB/s` · `0.15 MiB`** | **11.4× faster · 198× less RAM** |
| 50k-Line Scrollback Search (Case-Insensitive) | `27.15 ms` | **`5.54 ms`** | **4.90× faster (SIMD `memchr`)** |

---

## Workspace Architecture

Strict 5-layer acyclic Cargo workspace (`v0.4.0`, Rust edition `2024`):

| Layer | Crates | Role |
| :--- | :--- | :--- |
| **0 — Domain Core** | `crates/pawsh-core` | Zero-UI kernel: `CompactCell`, `TerminalRow`, `TerminalSnapshot`, `LayoutNode`, `ThemePalette`, `SurfaceStyle`, `SessionTarget`, `SessionTransport`, lock-free `I18nRegistry` (`en` / `zh-CN`), non-blocking rotating logging primitives, `EnvironmentVisualStyle`, and `RowHighlighter` contracts. |
| **1 — Runtime & Contracts** | `crates/pawsh-config`, `crates/pawsh-plugin-api`, `crates/pawsh-term`, `crates/pawsh-ssh` | Atomic TOML config + legacy v0 migration, logging & UI settings, `PawshPlugin`/`PluginHost` + typed service registry & `WorkspaceHub`, high-speed VTE + OSC 133 + `SessionWorkerHandle`, and pure-Rust SSH stack (`russh`, `ProxyJump`, proxies, Credential Vault, agents/FIDO2, reconnect, SFTP v3, SCP, tunnels, telemetry parser). |
| **2 — GPUI Primitives** | `crates/pawsh-ui` | `ResolvedTheme` (`[Hsla; 256]` LUT), `MotionPolicy`, `PawshAssets` (SVG icons incl. `IconName::Pawsh`), window chrome (`app_id: "pawsh"`), quiet widgets, `UiPlugin`, and `UiExtensionRegistry`. |
| **3 — Built-in Plugins** | `plugins/pawsh-plugin-*` (16 crates) | Self-contained, independently toggleable plugin crates for SSH, SFTP, SCP, SSH Tunnels, Split Panes, Command Palette, Broadcast, Command Blocks, IntelliSense, Output Highlighting, Telemetry, Themes, Window Effects, Environment Isolation, Status Bar, and Motion. |
| **4 — Application Shell** | `crates/pawsh-app` | Thin composition root (`main.rs` + feature-gated `bootstrap.rs`), multi-window `WorkspaceHub`, `TerminalPaneView`, Core Preferences (`Terminal` + `Plugins`), `LogRuntime`, `power_monitor`, and lean `PawshWorkbench`. |

Deep dives:
- [Architecture Overview (`docs/architecture.md`)](docs/architecture.md)
- [Universal Plugin API Guide (`docs/plugin-api.md`)](docs/plugin-api.md)
- [Performance Benchmarks & Stress Tests (`docs/benchmarks.md`)](docs/benchmarks.md)
- [Visual Design Spec (`docs/design-spec.md`)](docs/design-spec.md)

---

## Build, Test, Run & Packaging

### Prerequisites

- **Rust toolchain:** Rust `1.100.1+` (pinned via [`rust-toolchain.toml`](rust-toolchain.toml)).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio Build Tools with MSVC C++ workload (zero OpenSSL, libssh2, or CMake required).
- **Linux:** Wayland/X11 + Vulkan/fontconfig dev headers (`libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev`).

### Commands

```bash
# Full build with all 16 built-in plugins
cargo run -p pawsh-app --bin pawsh

# Release build
cargo build --release -p pawsh-app --bin pawsh

# Pure Core-Only runtime mode (all plugins disabled, re-enable anytime in Preferences -> Plugins)
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# Pure Core-Only compile-time build (zero SSH or plugin crates compiled)
cargo run -p pawsh-app --no-default-features --bin pawsh

# Custom compile-time plugin subset (e.g. only split panes, themes, and status bar)
cargo run -p pawsh-app --no-default-features --features "plugin-split-panes,plugin-themes,plugin-status-bar" --bin pawsh

# Run full workspace test suite & clippy lints
cargo test --workspace
cargo test -p pawsh-app --no-default-features
cargo lint        # alias: cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo lint-core   # alias: cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings

# Run Criterion benchmarks & release PTY stress tests (see docs/benchmarks.md)
cargo bench -p pawsh-term --bench engine_bench
cargo bench -p pawsh-app --bench render_prep_bench
cargo test --release -p pawsh-term --test stress_tests -- --nocapture --test-threads=1
```

### Packaging & Platform Icons

```bash
# macOS .app bundle (adaptive Light/Dark Assets.car + AppIcon.icns)
./scripts/bundle-macos.sh

# Linux Freedesktop hicolor icons & .desktop launcher
./scripts/install-linux-icons.sh
```

> On Windows, `crates/pawsh-app/build.rs` automatically embeds `assets/icons/windows/pawsh.ico` into `pawsh.exe`.

### Startup CLI Flags & Environment Variables

| Flag / Env | Owner | Description |
| :--- | :--- | :--- |
| `--cmd <command>` | Core | Run an initial command in the startup local shell. |
| `--no-plugins`, `--safe-mode` | Core | Launch with all plugins disabled (pure core terminal). |
| `--enable-plugin <id>` | Core | Enable a specific plugin for this session. |
| `--disable-plugin <id>` | Core | Disable a specific plugin for this session. |
| `--open-settings` | Core | Open the Preferences slide-over panel on launch. |
| `--settings-tab <slug>` | Core | Open Preferences directly to a tab (`terminal`, `plugins`, `themes`, `colors`, `acrylic`, `ssh`, `ssh_tunnels`, `telemetry`, `command_blocks`, `intellisense`, `highlighter`, `env_isolation`, `scp`). |
| `--theme <id>` | `pawsh.themes` | Override active theme (e.g. `pawsh-obsidian`, `pawsh-porcelain`, `tokyo-night`, `catppuccin-latte`, `dracula`, `nord`). |
| `--backdrop <mode>` | `pawsh.window_effects` | Override backdrop mode (`acrylic` \| `transparent` \| `opaque`). |
| `--opacity <f32>` | `pawsh.window_effects` | Override window opacity (`0.45..=1.0`). |
| `--open-sidebar` / `--no-sidebar` | `pawsh.ssh` | Force the SSH & Sessions sidebar visible or hidden on launch. |
| `--open-quick-connect` | `pawsh.command_palette` | Open the Command Palette / Quick Connect modal on startup. |
| `-h`, `--help` | Core + Plugins | Print Core and registered plugin CLI options and exit. |
| `PAWSH_LOCALE` | Core (Env) | Override system locale detection when `ui.locale` is set to Follow System (`en`, `zh-CN`). |

---

## Keyboard Shortcuts

On **macOS**, shortcuts use `Cmd` so `Ctrl+A..Z` pass uninterrupted to the shell. On **Windows & Linux**, workspace shortcuts use `Ctrl+Shift` / `Alt`. Plugin shortcuts are bound **only** while their owning plugin is active.

| Action | Owner | macOS | Windows / Linux |
| :--- | :--- | :--- | :--- |
| New Local Shell Tab | Core | `Cmd+T` | `Ctrl+Shift+T` |
| New Window | Core | `Cmd+N` | `Ctrl+Shift+N` |
| Close Tab | Core | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| Next / Previous Tab | Core | `Cmd+]` / `Cmd+[` (`Ctrl+Tab` / `Ctrl+Shift+Tab`) | `Ctrl+Tab` (`Ctrl+PgDn`) / `Ctrl+Shift+Tab` (`Ctrl+PgUp`) |
| Jump to Tab 1–9 | Core | `Cmd+1`..`Cmd+9` | `Alt+1`..`Alt+9` |
| Preferences | Core | `Cmd+,` | `Ctrl+,` |
| Font Zoom In / Out / Reset | Core | `Cmd+=` (`Cmd++`) / `Cmd+-` / `Cmd+0` | `Ctrl+=` (`Ctrl+Shift+=`) / `Ctrl+-` (`Ctrl+Shift+-`) / `Ctrl+0` |
| Copy / Paste | Core | `Cmd+C` / `Cmd+V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| Clear Scrollback | Core | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| Scroll Page Up / Down / Bottom | Core | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` |
| Quit | Core | `Cmd+Q` | `Ctrl+Shift+Q` |
| Split Right / Split Down | `pawsh.split_panes` | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E`¹ |
| Toggle Pane Zoom / Close Pane | `pawsh.split_panes` | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| Focus Next / Previous Pane | `pawsh.split_panes` | `Cmd+Alt+→` / `Cmd+Alt+←` | `Ctrl+Alt+→` / `Ctrl+Alt+←` |
| Command Palette & Quick Connect | `pawsh.command_palette` | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| Toggle SSH Sidebar / New Host / Reconnect | `pawsh.ssh` | `Cmd+B` / `Cmd+Shift+H` / `Cmd+Shift+R` | `Ctrl+Shift+B`² / `Ctrl+Shift+H` / `Ctrl+Shift+R` |
| Toggle SFTP Drawer (Bound) | `pawsh.sftp` | `Cmd+Shift+E` | `Ctrl+Shift+E`¹ |
| Toggle Broadcast Mode | `pawsh.broadcast` | `Cmd+Shift+B` | `Ctrl+Shift+B`² |
| Trigger IntelliSense Suggestions | `pawsh.intellisense` | `Ctrl+Space` | `Ctrl+Space` |
| Quick Theme Switcher | `pawsh.themes` | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Cycle Backdrop Mode | `pawsh.window_effects` | `Cmd+Alt+U` | `Ctrl+Alt+U` |

> <sub>¹ On Windows/Linux, `Ctrl+Shift+E` is currently registered as the default chord by both `pawsh.split_panes` (Split Down) and `pawsh.sftp` (Toggle SFTP Drawer). ² `Ctrl+Shift+B` is currently registered by both `pawsh.ssh` (Toggle SSH Sidebar) and `pawsh.broadcast` (Toggle Broadcast Mode). Every command can also be invoked directly from the Command Palette or toolbar.</sub>

---

## Configuration, Logs & Credentials

Human-readable TOML configuration, custom themes, and rotating logs live in your OS configuration directory (legacy v0 configs auto-migrate cleanly on first launch):

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

| Path | Contents |
| :--- | :--- |
| `config.toml` | Core `[terminal]`, `[ui]`, `[logging]`, `[plugins]`, and `[plugins.settings."pawsh.*"]`. |
| `themes/<theme-id>.toml` | Custom and duplicated color themes persisted by `pawsh.themes`. |
| `logs/` | Non-blocking rotating application logs (open directly from **Preferences → Terminal → Open Logs Folder**). |

**Credentials:** SSH passwords, key passphrases, and proxy credentials are stored exclusively in the OS-native encrypted vault (**Apple Keychain**, **Windows Hello & Credential Manager**, or **Linux Secret Service**)—never in `config.toml`.

---

## License

Licensed under the [MIT License](LICENSE).
