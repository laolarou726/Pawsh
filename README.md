# Pawsh

**Pawsh** is a cross-platform (macOS, Windows, Linux) GPU-accelerated terminal emulator and pure-Rust SSH client built with **Rust + GPUI 0.3**, featuring OS-native acrylic/vibrancy blur effects, recursive split panes, `~/.ssh/config` integration, and a live zero-latency Theme & Color customization studio.

---

## Features

- **GPU-Accelerated Terminal Canvas (`pawsh-term` + `pawsh-app`):**
  - Powered by `alacritty_terminal` + `vte` with full 16/256-color, 24-bit TrueColor RGB, bold/italic/dim/underline/double-underline/undercurl/strikethrough/inverse attributes, wide CJK & emoji alignment, alternate screen buffer, DEC modes, bracketed paste, SGR mouse reporting, OSC 0/2 titles, OSC 52 clipboard, and configurable scrollback (default 10,000 lines).
  - Custom batched `gpui::Element` canvas merging contiguous background quads and shaped monospace text runs at native display refresh rate, **ordered multi-font fallback chain** (e.g. Icon/Nerd Font → English Mono → Chinese/CJK → Emoji) with column-anchored wide/icon shaping, dynamic `cols × rows` resizing, smooth sine-breathing cursor, word/line/block mouse selection, and a thin overlay scrollbar.
  - Cross-platform local PTY spawning (`portable-pty`: `openpty` on macOS/Linux, ConPTY on Windows).
- **Pure-Rust Cross-Platform Async SSH Client (`pawsh-ssh`):**
  - Built on `russh 0.66` (`ring` crypto backend) + `ssh-key 0.7` + Tokio — zero OpenSSL, `libssh2`, or CMake build dependencies on macOS, Windows, or Linux.
  - Automatic `~/.ssh/config` import (supporting `Host`, wildcards, `HostName`, `User`, `Port`, `IdentityFile`, `ForwardAgent`, `ProxyJump`, `Include`).
  - Full `~/.ssh/known_hosts` SHA-256 fingerprint verification (including hashed `|1|...` hostnames) with Z5 security confirmation & MITM mismatch alert modals.
  - Supports SSH Agent (`SSH_AUTH_SOCK` / Windows OpenSSH agent / Pageant), encrypted private keys (interactive passphrase prompt), Password, and Keyboard-Interactive / 2FA authentication.
- **OS-Native Acrylic / Vibrancy Blur & Modern Glass UI:**
  - Layered Z0–Z5 acrylic compositing (`Acrylic`, `Transparent`, `Opaque`) via GPUI's `WindowBackgroundAppearance::Blurred` (macOS `NSVisualEffectView`, Windows DWM Acrylic/Mica, Linux Wayland/X11 compositor blur with clean translucent fallback).
  - Frameless `38px` unified titlebar + frosted glass tab bar with native window drag/move & 8-edge resize, embedded vector Lucide SVG icons (`PawshAssets`), and GPU-frame-paced animations (gliding sidebar/settings drawers, modal/popover enters, reduced-motion aware).
  - Collapsible `264px` SSH & Sessions sidebar with instant search, active sessions, favorites, groups, host CRUD modal, and Quick Connect & Command Palette (`Cmd+K` / `Ctrl+Shift+K`).
  - Recursive horizontal/vertical split panes with focus ring, zoom toggle, and conditional `24px` pane headers.
- **Live Theme & Color Customization Studio (`pawsh-config` + `settings/`):**
  - **8 Curated Built-in Themes:** `Pawsh Obsidian` (default dark acrylic), `Tokyo Night`, `Catppuccin Mocha`, `Catppuccin Latte` (light acrylic), `Dracula`, `Nord`, `Rosé Pine`, and `Gruvbox Dark`.
  - Right-docked `420px` frosted slide-over panel with **0ms real-time preview** across all 10 UI chrome tokens, terminal core tokens, and all 16 ANSI colors via Hex input, interactive RGB/HSL sliders, curated swatches, WCAG contrast badges, duplicate/reset, and TOML/JSON clipboard export & import.
  - Live-adjustable backdrop mode, window & chrome opacity (`45%–100%`), terminal padding, focus glow, **ordered multi-font fallback chain** (add/remove/reorder Icon, English, and CJK fonts with live multi-script preview), font size/line height, cursor shape (`Block` / `Beam` / `Underline`), breathing blink, and scrollback — persisted with 250ms debounced atomic TOML writes.

---

## Architecture

Pawsh is structured as a modular Cargo workspace:

| Crate | Purpose |
| :--- | :--- |
| `crates/pawsh-core` | Zero-UI domain types (`RgbColor`, `ColorSpec`, `TerminalSnapshot`, `LayoutNode`, `SshProfile`, `SessionEvent`, `SessionTransport` async trait). |
| `crates/pawsh-config` | `AppConfig`, all 8 curated built-in themes, `ThemeRegistry` (duplicate/reset/TOML & JSON import/export), WCAG contrast math, and atomic `ConfigStore`. |
| `crates/pawsh-term` | `TerminalEngine` (`alacritty_terminal` + `vte`) and cross-platform `LocalPtyTransport` (`portable-pty`). |
| `crates/pawsh-ssh` | `SshTransport` (`russh` + `tokio`), `SshConfigLoader` (`~/.ssh/config`), `KnownHostsStore`, and non-blocking `SshPromptBroker`. |
| `crates/pawsh-app` | GPUI 0.3 desktop binary (`pawsh`): `SessionManager`, `TerminalCanvas`, `window_effects`, `theme_runtime`, `assets`/`icons`, `motion`, `chrome/`, `ssh_ui/`, and `settings/`. |

Workspace metadata: `v0.1.0`, Rust edition `2024` ([`Cargo.toml`](Cargo.toml)). See [`docs/architecture.md`](docs/architecture.md) and [`docs/design-spec.md`](docs/design-spec.md) for deep technical and visual specifications.

---

## Build & Run

### Prerequisites

- **Rust toolchain:** Rust `1.100.1+` (pinned via [`rust-toolchain.toml`](rust-toolchain.toml)) with `cargo`, `clippy`, and `rustfmt`.
- **macOS:** Xcode Command Line Tools (`xcode-select --install`). GPUI's `runtime_shaders` feature compiles Metal shaders at runtime, so no separate Metal Toolchain download is required.
- **Windows:** Visual Studio Build Tools with MSVC C++ workload (no OpenSSL, libssh2, or CMake required).
- **Linux:** Wayland/X11 + Vulkan/fontconfig development headers (`libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev`).

### Commands

```bash
# Ensure cargo is on PATH
export PATH="$HOME/.cargo/bin:$PATH"

# Run all workspace unit & integration tests
cargo test --workspace

# Run clippy across all targets
cargo clippy --workspace --all-targets

# Build & launch Pawsh
cargo run -p pawsh-app --bin pawsh
```

### Startup CLI Flags

| Flag | Description |
| :--- | :--- |
| `--theme <id>` | Override active theme (`pawsh-obsidian`, `tokyo-night`, `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `nord`, `rose-pine`, `gruvbox-dark`). |
| `--backdrop <mode>` | Override backdrop mode (`acrylic` / `blur` / `blurred`, `transparent` / `glass`, `opaque` / `solid`). |
| `--opacity <0.45..1.0>` | Override window opacity. |
| `--open-settings` | Open the Live Theme & Color Settings panel on launch. |
| `--settings-tab <tab>` | Open Settings directly to a tab (`themes`, `colors`, `acrylic` / `appearance`, `terminal` / `typography`). |
| `--open-sidebar` / `--no-sidebar` | Force the SSH & Sessions sidebar visible or hidden on launch. |
| `--open-quick-connect` | Open Quick Connect & Command Palette on launch. |
| `--cmd <command>` | Run an initial command in the startup local shell. |
| `-h`, `--help` | Print CLI usage and exit. |

```bash
pawsh --help
pawsh --theme catppuccin-latte --open-settings
pawsh --theme tokyo-night --settings-tab colors --open-sidebar
pawsh --backdrop acrylic --opacity 0.80 --cmd "ls -la"
pawsh --open-quick-connect --no-sidebar
```

---

## Keyboard Shortcuts

On **macOS**, shortcuts use `Cmd` so `Ctrl+A..Z` pass uninterrupted to the shell. On **Windows & Linux**, workspace shortcuts use `Ctrl+Shift` / `Alt` so raw `Ctrl+C`, `Ctrl+D`, `Ctrl+K`, `Ctrl+L`, `Ctrl+R`, `Ctrl+W`, and `Ctrl+Z` reach the shell unmodified.

| Action | macOS | Windows / Linux |
| :--- | :--- | :--- |
| New Local Shell Tab | `Cmd+T` | `Ctrl+Shift+T` |
| Close Active Pane / Tab | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| Next / Previous Tab | `Cmd+]` / `Cmd+[` (`Ctrl+Tab` / `Ctrl+Shift+Tab`) | `Ctrl+Tab` / `Ctrl+Shift+Tab` (`Ctrl+PgDn` / `Ctrl+PgUp`) |
| Jump to Tab 1–9 | `Cmd+1`..`Cmd+9` | `Alt+1`..`Alt+9` |
| Split Right / Split Down | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Zoom / Restore Pane | `Cmd+Shift+Enter` | `Ctrl+Shift+Enter` |
| Quick Connect & Command Palette | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| Toggle SSH & Sessions Sidebar | `Cmd+B` | `Ctrl+Shift+B` |
| New SSH Host Modal | `Cmd+Shift+H` | `Ctrl+Shift+H` |
| Reconnect Active SSH Session | `Cmd+Shift+R` | `Ctrl+Shift+R` |
| Live Theme & Color Settings | `Cmd+,` | `Ctrl+,` |
| Quick Theme Switcher Popover | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Cycle Backdrop (`Acrylic`/`Transparent`/`Opaque`) | `Cmd+Alt+U` | `Ctrl+Alt+U` |
| Font Zoom In / Out / Reset | `Cmd+=` (`Cmd++`) / `Cmd+-` / `Cmd+0` | `Ctrl+=` (`Ctrl+Shift+=`) / `Ctrl+-` (`Ctrl+Shift+-`) / `Ctrl+0` |
| Copy / Paste | `Cmd+C` / `Cmd+V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| Clear Scrollback | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| Scroll Page Up / Down / Bottom | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` |
| Quit | `Cmd+Q` | `Ctrl+Shift+Q` |

---

## Configuration Location

Pawsh stores human-readable TOML settings and custom themes in your OS configuration directory:

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

Files: `config.toml` and `themes/<theme-id>.toml`.

---

## License

Dual-licensed under `MIT OR Apache-2.0` (see [`Cargo.toml`](Cargo.toml)).
