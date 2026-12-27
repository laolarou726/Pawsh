<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh App Icon" src="assets/icons/pawsh-dark-1024.png" width="112" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>A fast, GPU-accelerated terminal and all-in-one remote workspace for macOS, Windows, and Linux.</strong>
  </p>

  <p>
    <a href="https://github.com/laolarou726/Pawsh/releases"><img alt="Version 1.11.0" src="https://img.shields.io/badge/Version-1.11.0-3b82f6" /></a>
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="Built with Rust" src="https://img.shields.io/badge/Built%20with-Rust-orange?logo=rust" />
    <img alt="31 Modular Plugins" src="https://img.shields.io/badge/Plugins-31%20Built--in%20%2B%20WASM%2FLua-10b981" />
    <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-blue" /></a>
    <br>
    <a href="https://origintech.live/products/pawsh" target="_blank" rel="noopener" style="display:block;max-width:340px;padding:16px;border:1px solid #e4e4e4;border-radius:16px;background:#fff;color:#111;text-decoration:none;font-family:system-ui,sans-serif"><img src="https://origintech.live/badge.svg" alt="Featured on Origin Tech" width="150" height="33" style="display:block;margin-top:12px"></a>
  </p>

  <p>
    <strong>English</strong> &nbsp;|&nbsp; <a href="README_CN.md">简体中文</a>
  </p>

  <p>
    <img src="assets/screenshots/hero-workspace.png" alt="Pawsh workspace in Pawsh Obsidian showing the unified multi-protocol sidebar, live system telemetry, log highlighting, CJK and TrueColor rendering, and scrollback minimap" width="100%" />
  </p>
</div>

---

## Why Pawsh?

Most terminals make you choose between a bare-bones window and a heavy, cluttered app. **Pawsh** gives you a crisp, fast native GPU terminal at the core, paired with **31 modular built-in features** you can switch on or off anytime — without restarting.

- **Fast & Smooth Everywhere** — GPU-accelerated rendering stays fluid even during massive build or log output, with crisp text, font ligatures, CJK & emoji alignment, clickable links, and inline terminal images.
- **Modular, Never Bloated** — Need SSH, SFTP, split panes, smart autocomplete, snippets, or session recording? Keep them on. Want a clean, distraction-free terminal? Flip off anything you don't use in **Preferences → Plugins** (or launch with `--no-plugins`).
- **All Your Connections in One Place** — Connect over **SSH**, **SFTP**, **Port Tunnels**, **Docker / Podman / Kubernetes**, **Mosh**, **Serial**, **Telnet / Raw TCP**, and **`tmux`**, organized in one filterable sidebar.
- **Built for Everyday Safety** — Protects you from accidental mistakes with multi-line paste previews, visual **PROD / STAGING / DEV** badges, dangerous-command warnings, and OS keychain credential storage.
- **Yours to Customize** — 10 handcrafted Light & Dark themes, a live Color Studio, community theme importers, acrylic/wallpaper effects, customizable shortcuts, encrypted cloud/team sync, third-party **WASM / Lua** plugins, and native **English / 简体中文** UI.

---

## Visual Tour

### Split Panes, Smart Autocomplete & Scrollback Minimap

Work side by side with flexible split panes, drag-and-drop tabs across windows (displayed in the top tab bar, left sidebar, or both), command blocks with exit codes and run times, and a color-coded scrollback minimap. Press `Ctrl+Space` for **IntelliSense** — context-aware suggestions for CLI subcommands, flags, local paths, and remote SSH history.

<p align="center">
  <img src="assets/screenshots/split-intellisense.png" alt="Spatial split panes in Tokyo Night with live IntelliSense autocomplete popup, colored scrollback minimap, and command block timing badges" width="100%" />
</p>

---

### Command Palette & Everyday Productivity

Press `Cmd+K` *(macOS)* or `Ctrl+Shift+K` *(Windows / Linux)* to jump anywhere instantly — connect to saved servers, run commands, or fire reusable snippets with variables. Pawsh also includes fast console search, multi-pane input broadcast, automated output triggers, session recording & playback (`.cast`, `.html`, `.txt`) with automatic secret redaction, desktop notifications for long-running commands, and an **optional AI assistant** (off by default, bring your own API key or local Ollama, and never auto-executes commands).

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Command Palette and Quick Connect modal in Tokyo Night showing fuzzy-searchable hosts and commands" width="100%" />
</p>

---

### Unified Remote Connections, SFTP & Keychain Security

Manage SSH hosts, Mosh profiles, containers, serial ports, and multiplexers from a single sidebar with protocol filter chips. Pawsh stays in sync with `~/.ssh/config`, includes a built-in **SSH Key Manager** (`ssh-copy-id`), and imports hosts from **Termius, Tabby, MobaXterm, Xshell, PuTTY, and FinalShell**.

Passwords and key passphrases are stored exclusively in your OS vault (**Apple Keychain**, **Windows Hello & Credential Manager**, or **Linux Secret Service**) — never in plain text. Built-in **SFTP** lets you browse remote files side by side, follow your terminal's current folder, drag and drop to upload or download, edit remote files in your favorite editor, and manage visual port-forwarding tunnels.

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Unified Connections sidebar and SSH Preferences in Rosé Pine showing Windows Hello credential storage and OpenSSH two-way sync" width="100%" />
</p>

---

### Themes, Live Color Studio & Window Effects

Switch between **10 built-in Light and Dark themes**, follow your OS light/dark appearance and system accent color automatically, or import color schemes from **iTerm2, Alacritty, Kitty, Base16, and Windows Terminal**. Fine-tune every color in the live 32-slot **Color Studio** with real-time readability contrast badges, or personalize your window with acrylic translucency, custom wallpapers, and subtle visual effects.

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Themes Preferences in Pawsh Porcelain light mode showing Follow System Appearance, OS accent color, and 10 curated themes" />
      <p align="center"><sub><strong>Themes Gallery (Light Mode)</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="32-slot live Color Studio in Catppuccin Mocha with live terminal preview, RGB/HSL sliders, contrast badge, and ANSI palette" />
      <p align="center"><sub><strong>Live Color Studio</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### Modular Plugins & Bilingual Interface

Every extra capability in Pawsh is an independent plugin you can toggle live in **Preferences → Plugins** — or turn all of them off with one click to run a pure core terminal. Switch the entire interface instantly between **English** and **简体中文**, arrange your preferred font fallback chain (icons, monospace, CJK, and emoji), and optionally sync your settings, snippets, and encrypted credentials across devices or teams via GitHub Gist, WebDAV, S3, or a synced folder.

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Preferences Plugins manager in Dracula showing live per-plugin toggles and Enable All / Disable All controls" />
      <p align="center"><sub><strong>Live Plugin Manager (31 Built-in Plugins)</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Simplified Chinese Pawsh interface in Nord showing localized sidebar, language switcher, shell profiles, and font fallback editor" />
      <p align="center"><sub><strong>Native Simplified Chinese UI &amp; Font Chain</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## Included Built-in Plugins

All **31 built-in plugins** can be turned on or off live in **Preferences → Plugins** (the AI Assistant is **off by default**). You can also add third-party **WebAssembly (`.wasm`)** or **Lua (`.lua`)** plugins.

<details>
<summary><strong>Browse all 31 built-in plugins</strong></summary>

- **Connections & Remote (9):** SSH Client, SFTP File Manager, Drag-and-Drop Upload, Port-Forwarding Tunnels, Serial Port, Docker / Podman / Kubernetes, Mosh, Telnet & Raw TCP, Terminal Multiplexer (`tmux -CC` & Pawsh Mux).
- **Workspace & Navigation (4):** Split Panes, Command Palette & Quick Connect, Tab Groups & Sidebar Sessions, Shortcuts Cheat Sheet HUD.
- **Productivity, Automation & Sync (11):** Command Snippets, Output Triggers, Session Recorder & Replay, Console Search, Command Broadcast, Command Blocks, Local & Remote IntelliSense, System Telemetry Bar, Desktop Notifications, Encrypted Cloud & Team Sync, Optional BYOK AI Assistant *(off by default)*.
- **Appearance & Polish (7):** Themes & Color Studio, Window Effects & Wallpapers, Environment Isolation & Command Guard, Output Highlighting, Scrollbar & Minimap, Smooth Motion, Status Bar.

</details>

---

## Download & Install

### Package Managers

#### macOS (Homebrew)

```bash
brew install --cask laolarou726/tap/pawsh
```

Upgrade later with:

```bash
brew upgrade --cask laolarou726/tap/pawsh
```

> **Note (macOS Gatekeeper):** Prebuilt macOS releases are currently ad-hoc signed rather than Apple-notarized. If macOS blocks the first launch, allow Pawsh in **System Settings → Privacy & Security**, or run:
>
> ```bash
> xattr -dr com.apple.quarantine /Applications/Pawsh.app
> ```

#### Windows (Winget)

```powershell
winget install --id Pawsh.Pawsh --exact
```

Upgrade later with:

```powershell
winget upgrade --id Pawsh.Pawsh --exact
```

### Prebuilt Releases

Download prebuilt installers and checksummed packages for **macOS** (`.dmg`), **Windows** (`.exe`, `.zip`), and **Linux** (`.AppImage`, `.deb`, `.rpm`, `.tar.gz`) from [GitHub Releases](https://github.com/laolarou726/Pawsh/releases).

Package manager manifests are maintained in [`packaging/`](packaging/) and published automatically on release:

| Platform | Package Manager | Install / Manifest |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | `brew install --cask laolarou726/tap/pawsh` · [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb) |
| **Windows** | Winget / Scoop | `winget install --id Pawsh.Pawsh --exact` · [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml) · [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json) |
| **Linux** | AUR / Flatpak | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) · [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml) |

### "Open Pawsh Here" Context Menus

- **Windows Explorer:** Included as an optional step in the Windows installer.
- **macOS Finder Quick Action:** Run `./packaging/macos/install-finder-service.sh`
- **Linux (Nautilus, Dolphin, Thunar):** Run `./packaging/linux/install-context-menu.sh --all`

---

## Essential Shortcuts

Press **`Cmd+/`** *(macOS)* or **`Ctrl+Alt+/`** *(Windows / Linux)* anytime inside Pawsh to view all active shortcuts, or customize any binding in **Preferences → Keybindings**.

| Action | macOS | Windows / Linux |
| :--- | :--- | :--- |
| Command Palette & Quick Connect | `Cmd+K` | `Ctrl+Shift+K` |
| New Tab / New Window | `Cmd+T` / `Cmd+N` | `Ctrl+Shift+T` / `Ctrl+Shift+N` |
| Split Right / Split Down | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Zoom Pane / Close Pane | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| Toggle Connections Sidebar | `Cmd+B` | `Ctrl+Shift+B` |
| Toggle SFTP File Browser | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| Search Scrollback | `Cmd+F` | `Ctrl+Shift+F` |
| IntelliSense Autocomplete | `Ctrl+Space` | `Ctrl+Space` |
| Snippets Drawer | `Cmd+Shift+S` | `Ctrl+Shift+S` |
| Quick Theme Switcher | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Vi Copy Mode / Quick Select Hints | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| Preferences | `Cmd+,` | `Ctrl+,` |

---

## Configuration & Privacy

Pawsh stores clean, human-readable settings (`config.toml`), custom themes (`themes/`), external plugins (`plugins/external/`), and logs (`logs/`) in your OS config folder — and automatically reloads edits live:

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

**Security first:** Passwords, SSH passphrases, proxy credentials, and optional AI API keys are kept in your system's native encrypted keychain — never written to `config.toml`. Optional cloud and team sync encrypts data locally before upload.

---

## Building from Source & Technical Docs

Want to build Pawsh yourself, script it from the command line, or explore the internals?

```bash
# Run Pawsh with all built-in plugins
cargo run --release -p pawsh-app --bin pawsh

# Run in minimal core-only mode (no plugins)
cargo run -p pawsh-app --bin pawsh -- --no-plugins
```

<details>
<summary><strong>CLI remote control, startup flags &amp; developer commands</strong></summary>

#### Remote Control (`pawsh cli`)

Control a running Pawsh window from scripts, editors, or launchers:

```bash
pawsh cli new-tab --cwd /path/to/project --cmd "git status"
pawsh cli split-pane --direction right
pawsh cli list-sessions --json
pawsh cli set-theme tokyo-night
```

Run `pawsh --help` or `pawsh cli --help` to see all available flags and subcommands.

#### Build & Test Prerequisites

- **Rust:** Toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (no OpenSSL, libssh2, or CMake required).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio Build Tools with MSVC C++ workload.
- **Linux:** `libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev`.

```bash
# Minimal core-only compile (excludes all plugin crates)
cargo build --release -p pawsh-app --no-default-features --bin pawsh

# Tests & lints
cargo nextest run --workspace
cargo lint
```

</details>

### Deep-Dive Documentation

- [Architecture Overview (`docs/architecture.md`)](docs/architecture.md) — 5-layer Rust workspace design & crate layout
- [Plugin API Guide (`docs/plugin-api.md`)](docs/plugin-api.md) — Built-in & sandboxed WASM/Lua plugin development
- [Performance Benchmarks (`docs/benchmarks.md`)](docs/benchmarks.md) — Criterion benchmarks & PTY stress tests
- [Visual Design Spec (`docs/design-spec.md`)](docs/design-spec.md) — UI tokens, spacing, and interaction details
- [Changelog (`CHANGELOG.md`)](CHANGELOG.md) — Full version history

---

## License

Licensed under the [MIT License](LICENSE).
