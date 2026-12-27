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
    <a href="https://github.com/laolarou726/Pawsh/releases"><img alt="Version 1.12.0" src="https://img.shields.io/badge/Version-1.12.0-3b82f6" /></a>
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="Built with Rust" src="https://img.shields.io/badge/Built%20with-Rust-orange?logo=rust" />
    <img alt="36 Modular Plugins" src="https://img.shields.io/badge/Plugins-36%20Built--in%20%2B%20WASM%2FLua-10b981" />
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

Most terminals make you choose between a bare-bones window and a heavy, cluttered app. **Pawsh** gives you a crisp, fast native GPU terminal at the core (**12 core crates**, **48 workspace crates** total), paired with **36 modular built-in plugins** you can switch on or off anytime — without restarting — and a 100% pure-Rust supply chain with zero OpenSSL, libssh2, or CMake dependencies.

- **Fast, Modern Terminal Engine** — Two-tier GPU text rendering, automatic zero-rc-edit shell integration (`zsh`, `bash`, `fish`, `pwsh`, `nushell`), OSC 133 prompt navigation, embedded `redb` command history with fish-style ghost text and `Ctrl+R` search, soft-wrapped search, optional encrypted scrollback persistence, embedded `pawsh` terminfo, SGR-Pixel mouse (`1016`), Kitty graphics (`t=f`/`t=t`/`t=s`, `U=1` placeholders, animations), WCAG minimum contrast, macOS Option-as-Alt & non-US layout support, visual bell, and opt-in Bidi/RTL reordering.
- **Modular, Never Bloated** — Need SSH, SFTP 2.0, RDP/VNC remote desktop, Runbooks, History side panel, split panes, smart autocomplete, snippets, or an optional AI assistant? Keep them on and dock any side panel to the **Left** or **Right**. Want a minimal core terminal? Flip off anything you don't use in **Preferences → Plugins** (or launch with `--no-plugins` / compile with `--no-default-features`).
- **All Your Connections in One Place** — Connect over **SSH** (FIDO2 CTAP2 HID, TOTP auto-fill, dynamic GSSAPI/Kerberos, complete OpenSSH config + legacy compatibility toggle), **SFTP 2.0**, **ZMODEM / `trzsz`**, **RDP** & **VNC** (with **Connect via SSH Host** ephemeral tunnels), **Port Tunnels & Quick DB Templates**, **Docker / Podman / Kubernetes**, **Mosh**, **Serial (X/YMODEM)**, **Telnet / Raw TCP**, and **`tmux`**, organized in one filterable sidebar with nested host folders.
- **Built for Everyday Safety** — Protects you from accidental mistakes with multi-line paste previews, **PROD / STAGING / DEV** visual isolation & dangerous-command guards, SHA-256-pinned `.pawsh/workspace.toml` Workspace Trust, VNC cleartext-auth confirmation, X11 forwarding cookie validation, shared `SecretRedactor`, OS keychain-only credentials, atomic `config.toml` recovery, and post-update health-check rollback.
- **Accessible, Extensible & Yours to Customize** — **14 built-in themes** (10 Light/Dark + 4 WCAG AAA High-Contrast), per-profile & per-host appearance overrides, a 32-slot live Color Studio, **AccessKit 0.24** + pure-Rust Linux AT-SPI2 / macOS VoiceOver / Windows UIA accessibility, sandboxed **`wasmi` 2.0 WASM & Lua external plugins** with explicit capability approval, **Cloud Sync 2.0** with Ed25519-signed Team Vaults, and data-driven **Fluent (`.ftl`)** localization.

---

## Visual Tour

### Split Panes, Shell Integration, History & Smart Autocomplete

Work side by side with flexible split panes (with clockwise/counter-clockwise **pane rotation**), drag-and-drop tabs across windows, and a color-coded scrollback minimap with prompt ticks. **Automatic zero-rc-edit shell integration** injects OSC 133 / OSC 7 / OSC 1337 hooks into `zsh`, `bash`, `fish`, `pwsh`, and `nushell` without modifying your dotfiles (plus opt-in SSH remote bootstrap), unlocking prompt-to-prompt jumping, last-output select/copy/guarded rerun, and a pure-Rust **`redb` command history** store with fish-style inline **ghost text** and a bilingual **`Ctrl+R`** search modal.

Press `Ctrl+Space` for **IntelliSense** — context-aware suggestions combining built-in CLI specs, external **Fig/withfig JSON completion specs** (plus an opt-in SHA-256-verified Community Spec Pack), local paths, and remote SSH history. Pawsh also ships soft-wrapped scrollback search, optional keychain-encrypted scrollback persistence, an embedded `pawsh` terminfo, SGR-Pixel mouse (`1016`), WCAG minimum contrast, extended Kitty graphics (`t=f`/`t=t`/`t=s`, `U=1`, animations), and opt-in experimental Bidi reordering.

<p align="center">
  <img src="assets/screenshots/split-intellisense.png" alt="Spatial split panes in Tokyo Night with live IntelliSense autocomplete popup, colored scrollback minimap, and command block timing badges" width="100%" />
</p>

---

### Command Palette, Workflows, Automation & AI Assistant 2.0

Press `Cmd+K` *(macOS)* or `Ctrl+Shift+K` *(Windows / Linux)* to jump anywhere instantly — open saved hosts, launch **Named Launch Configs** (`pawsh cli launch`, Windows Jump Lists, macOS Dock, Linux `.desktop` quicklists, and SHA-256-pinned **`.pawsh/workspace.toml` Workspace Trust**), or run reusable templates:

- **Interactive Runbooks (`pawsh.runbooks`)** — Slide-out Markdown & Warp YAML runbooks (`Cmd+Opt+J` / `Ctrl+Alt+J`) with parameterized variables, safe non-executing Insert, and env-isolation-guarded step execution.
- **Snippets 2.0 & Triggers 2.0** — YAML/JSON snippet import/export, choice variables (`{{env|choice:dev,staging,prod}}`), guarded **SSH Host-Group execution**, confirmation-gated trigger scripts, keychain-backed webhooks, WCAG-AAA inline row highlighting, and an iTerm2-style **Captured Output** panel.
- **Notifications 2.0 & Session Recorder** — Per-session **Silence** and **Background Activity** alerts, keychain-backed remote push channels (**ntfy**, **Webhook**, **Slack**, **Telegram**), and `.cast` / `.html` / `.txt` session recording & replay scrubbed by Pawsh's shared `SecretRedactor`.
- **Optional BYOK AI Assistant 2.0 (`pawsh.ai`, off by default)** — Real-time pure-Rust SSE/NDJSON streaming across **OpenAI, Anthropic, Gemini, OpenAI-Compatible, and Ollama** with collapsible `<think>` blocks; Vault-encrypted multi-turn **Chat** with 5 redacted terminal context chips; configurable `max_tokens`/`temperature`, async Model Picker, `Retry-After` backoff, and token/USD cost tracking; plus an approval-gated **Agent mode**, pure-Rust stdio/Streamable HTTP **MCP client**, and opt-in **`pawsh mcp`** local IPC server (never auto-executes commands).

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Command Palette and Quick Connect modal in Tokyo Night showing fuzzy-searchable hosts and commands" width="100%" />
</p>

---

### Unified Remote Connections, SFTP 2.0, Transfers & Keychain Security

Manage SSH hosts in **nested folders** (`Prod/EU/DB`) with **live SSH latency badges**, alongside Mosh, **Docker / Podman / Kubernetes** (full Start/Stop/Restart/Remove lifecycle, searchable JSON Inspect, on-demand Live Stats, and managed `kubectl port-forward`), Serial ports, Telnet/TCP, and `tmux` — all in one filterable sidebar.

- **Complete OpenSSH & Modern Auth** — Full OpenSSH config directives (`StrictHostKeyChecking`, `UserKnownHostsFile`, `HostKeyAlias`, `ConnectTimeout`, `RemoteCommand`, `+`/`-`/`^` algorithm overrides, `Match exec`/`localnetwork`/`tagged`), X11 cookie validation (`ForwardX11Trusted`/`ForwardX11Timeout`), per-host **Legacy compatibility** toggle for older network gear, pure-Rust **FIDO2 CTAP2 HID** hardware keys, keychain-backed **RFC 6238 TOTP** auto-fill, dynamic runtime **GSSAPI/Kerberos**, Key Manager (`ssh-copy-id`), and 6 competitor host importers (**Termius, Tabby, MobaXterm, Xshell, PuTTY, FinalShell**).
- **SFTP 2.0 & In-Band Transfers** — Lock-free async SFTP multiplexing with configurable timeouts, parallel transfers (`1–8`) with rolling speed/ETA and verified-offset auto-resume, 1-way/2-way **Folder Compare & Sync** with Dry-Run Preview, server-side `tar.gz`/`zip`/symlink/`chown`/`copy-data`, file-type icons, and Transfer History — plus pure-Rust in-band **ZMODEM (`rz`/`sz`)**, **`trzsz` (`trz`/`tsz`)**, and Serial **XMODEM / XMODEM-1K / YMODEM**.
- **Quick DB Port Forward Templates & OS Vault** — One-click ephemeral `-L` forwards for **PostgreSQL, MySQL, Redis, MongoDB**, or custom ports. All passwords, passphrases, TOTP seeds, and tokens stay strictly in **Apple Keychain**, **Windows Hello & Credential Manager**, or **Linux Secret Service**.

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="Unified Connections sidebar and SSH Preferences in Rosé Pine showing Windows Hello credential storage and OpenSSH two-way sync" width="100%" />
</p>

---

### Remote Desktop (RDP & VNC) & Connect via SSH Host

Open graphical **RDP** and **VNC** sessions directly in Pawsh tabs alongside your terminals via the isolated GPU-rendered **`DesktopPaneView`** — backed by a packed `254×254` tile atlas with zero background CPU wakeups when a tab is hidden, and 100% pure Rust (no FreeRDP, OpenSSL, or OpenH264).

| Protocol | Plugin ID | Capabilities & Security |
| :--- | :--- | :--- |
| **RDP (IronRDP)** | `pawsh.rdp` | Pure-Rust IronRDP with **`rdpdr` sandboxed drive redirection** (`O_NOFOLLOW` fd-pinned path jail + optional read-only), **`rdpsnd` local PCM audio** + live mute, pure-Rust `rustls` **RD Gateway** tunneling with keychain credentials, dynamic **multi-monitor** layouts (`MS-RDPEDISP`), clipboard sync, and live scaling/FPS controls. |
| **VNC (RFB)** | `pawsh.vnc` | Prefers **TLS VeNCrypt** encryption, guards cleartext `VncAuth`/`Plain` behind a timed confirmation modal and per-profile opt-in, and supports **Apple ARD (type 30)** and **UltraVNC MS-Logon II (type 113)** authentication with zeroized credentials. |
| **Connect via SSH Host** | `pawsh.ssh` + `pawsh.rdp` / `pawsh.vnc` | Select any saved SSH bastion in the RDP or VNC profile to automatically open a loopback-only (`127.0.0.1:<ephemeral>`) `-L` tunnel (reusing live SSH sessions or dialing `ProxyJump` chains), preserving logical remote hostnames for TLS/TOFU verification and tearing down cleanly on disconnect. |

---

### Themes, Per-Pane Appearance, Accessibility & Window Effects

Switch between **14 curated built-in themes** (10 Light/Dark + **4 WCAG AAA High-Contrast** themes with automatic OS High-Contrast detection), follow your OS appearance and system accent color, or import schemes from **iTerm2, Alacritty, Kitty, Base16, and Windows Terminal**. Customize **per-profile and per-host appearance overrides** (theme, font, cursor, opacity, background image) with an embedded real-time mini preview, fine-tune all 32 slots in the **Color Studio**, or enable **Visual Bell**, **macOS Option-as-Alt** (`none`/`left`/`right`/`both`), non-US keyboard layout priority, and acrylic/wallpaper/shader effects.

Pawsh integrates **AccessKit 0.24** plus pure-Rust **Linux AT-SPI2 D-Bus**, **macOS VoiceOver**, and **Windows UIA** bridges, deterministic modal focus trapping, WCAG-verified keyboard focus rings across all 14 themes, UI scaling (`0.75x–2.0x`), and OS Reduced Motion compliance. See [`docs/accessibility.md`](docs/accessibility.md).

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/themes-light.png" alt="Themes Preferences in Pawsh Porcelain light mode showing Follow System Appearance, OS accent color, and curated themes" />
      <p align="center"><sub><strong>Themes Gallery (Light &amp; High-Contrast)</strong> — <em>Pawsh Porcelain</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/color-studio.png" alt="32-slot live Color Studio in Catppuccin Mocha with live terminal preview, RGB/HSL sliders, contrast badge, and ANSI palette" />
      <p align="center"><sub><strong>Live Color Studio</strong> — <em>Catppuccin Mocha</em></sub></p>
    </td>
  </tr>
</table>

---

### Modular Plugins, Left/Right Docking, Cloud Sync 2.0 & Fluent Localization

Every extra capability in Pawsh is an independent built-in plugin you can toggle live in **Preferences → Plugins** — or turn all **36 built-in plugins** off with one click to run a pure core terminal. Dock any sidebar or drawer (**SSH Hosts, Containers, Tabs, History, Runbooks, Snippets, SFTP, AI Assistant**) to the **Left** or **Right** edge of your workspace.

- **External Plugin Platform (`wasmi` 2.0 & Lua)** — Install sandboxed third-party WebAssembly (`.wasm`) or Lua (`.lua`) plugins via the in-app **Plugin Browser** with 13 explicit user-approved capabilities (8 primary + 5 UI/extension capabilities), optional Ed25519 manifest-bound signatures, live permission toggles, and [`pawsh-plugin-sdk`](docs/plugin-dev-guide.md).
- **Cloud Sync 2.0 & Signed Team Vaults** — Sync 5 individually toggleable end-to-end encrypted personal scopes (`hosts`, `keybindings`, `launch_configs`, `runbooks`, `history`), enable opt-in debounced auto-sync in onboarding or Settings, and collaborate via **Ed25519-signed Team Vaults** with cryptographic role enforcement, key revocation, and a tamper-evident Team Audit Trail.
- **Fluent (`.ftl`) Internationalization** — Data-driven `Locale` powered by Mozilla Fluent `.ftl` bundles with native **English** and **简体中文** support and community translation workflow documented in [`docs/translating.md`](docs/translating.md).

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Preferences Plugins manager in Dracula showing live per-plugin toggles and Enable All / Disable All controls" />
      <p align="center"><sub><strong>Live Plugin Manager (36 Built-in Plugins + Plugin Browser)</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Simplified Chinese Pawsh interface in Nord showing localized sidebar, language switcher, shell profiles, and font fallback editor" />
      <p align="center"><sub><strong>Native Fluent Localization &amp; Font Chain</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## Included Built-in Plugins

All **36 built-in plugins** can be turned on or off live in **Preferences → Plugins** (the AI Assistant `pawsh.ai` is **off by default**). You can also install sandboxed third-party **WebAssembly (`.wasm`)** or **Lua (`.lua`)** plugins via the in-app Plugin Browser.

<details>
<summary><strong>Browse all 36 built-in plugins</strong></summary>

- **Connections, Remote Desktop & File Transfer (11):**
  SSH Client (`pawsh.ssh`), SFTP 2.0 File Manager (`pawsh.sftp`), Drag-and-Drop SFTP Upload (`pawsh.scp`), SSH Port-Forwarding Tunnels & Quick DB Templates (`pawsh.ssh_tunnels`), RDP Remote Desktop (`pawsh.rdp`), VNC Remote Desktop (`pawsh.vnc`), Serial Port with X/YMODEM (`pawsh.serial`), Docker / Podman / Kubernetes Containers (`pawsh.containers`), Mosh Roaming Transport (`pawsh.mosh`), Telnet & Raw TCP (`pawsh.telnet`), Terminal Multiplexer (`pawsh.mux`).
- **Workspace, Layout & Navigation (5):**
  Split Panes (`pawsh.split_panes`), Command Palette & Quick Connect (`pawsh.command_palette`), Tab Groups & Sidebar Sessions (`pawsh.tabs`), Shortcuts Cheat Sheet HUD (`pawsh.shortcuts_hud`), Taskbar & Dock Quick Launch (`pawsh.quick_launch`).
- **Productivity, Automation, History & Sync (13):**
  Command Snippets 2.0 (`pawsh.snippets`), Interactive Workflows & Runbooks (`pawsh.runbooks`), Local & Remote History Side Panel (`pawsh.history`), Output Triggers 2.0 & Captured Output (`pawsh.triggers`), Session Recorder & Replay (`pawsh.recorder`), Console Search (`pawsh.search`), Command Broadcast (`pawsh.broadcast`), OSC 133 Command Blocks (`pawsh.command_blocks`), Local / Remote / Fig IntelliSense (`pawsh.intellisense`), System Telemetry Bar (`pawsh.telemetry`), Notifications 2.0 (`pawsh.notifications`), Encrypted Cloud & Team Sync 2.0 (`pawsh.cloud_sync`), Optional BYOK AI Assistant 2.0 (`pawsh.ai`, *off by default*).
- **Appearance, Safety & Polish (7):**
  Themes & Color Studio (`pawsh.themes`), Window Effects, Wallpapers & Shaders (`pawsh.window_effects`), Environment Isolation & Command Guard (`pawsh.env_isolation`), Output Highlighting (`pawsh.highlighter`), Scrollbar & Minimap (`pawsh.minimap`), Smooth Motion (`pawsh.motion`), Workspace Status Bar (`pawsh.status_bar`).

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

> **Note (Release Signing & Gatekeeper):** Prebuilt releases are currently **unsigned / ad-hoc builds** (macOS Developer ID notarization, Windows Authenticode, and minisign release signing are not yet active). Every official release is verified over HTTPS using **SHA-256 checksums** (`release-manifest.json` / `SHA256SUMS.txt`), and in-app updates are protected by automatic **post-update health-check rollback**. On macOS, allow Pawsh in **System Settings → Privacy & Security**, or run:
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

#### Nix Flake (Linux & macOS)

```bash
nix run github:laolarou726/Pawsh
# or install into your profile:
nix profile install github:laolarou726/Pawsh
```

### Prebuilt Releases & Auto-Update

Download prebuilt installers and SHA-256-checksummed packages for **macOS** (`.dmg`), **Windows** (`.exe`, `.zip`), and **Linux** (`.AppImage`, `.deb`, `.rpm`, `.tar.gz`) from [GitHub Releases](https://github.com/laolarou726/Pawsh/releases).

- **In-App Auto-Update with Rollback:** Active on Windows, macOS, Linux **AppImage**, and user-writable Linux **`.tar.gz`** installs — verifying SHA-256 checksums, keeping a pre-swap backup, and automatically rolling back if a new version fails startup health checks. Package-managed installs (Flatpak, APT, DNF, AUR, Nix) display copyable upgrade commands instead of self-overwriting.
- **Hardened Flatpak Sandbox:** Uses XDG Desktop Portals, scoped `xdg-{config,data,cache}/pawsh`, and read-only `~/.ssh:ro` (no broad `--filesystem=home`). See [`docs/packaging.md`](docs/packaging.md) for the full update matrix and Flatpak override tips.

| Platform | Package Manager | Install / Manifest |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | `brew install --cask laolarou726/tap/pawsh` · [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb) |
| **Windows** | Winget / Scoop | `winget install --id Pawsh.Pawsh --exact` · [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml) · [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json) |
| **Linux** | AUR / Flatpak / Nix | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) · [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml) · [`flake.nix`](flake.nix) |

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
| Jump Previous / Next Prompt (OSC 133) | `Cmd+Up` / `Cmd+Down` | `Ctrl+Alt+Up` / `Ctrl+Alt+Down` |
| Fuzzy Command History | `Ctrl+R` | `Ctrl+R` |
| Toggle History Side Panel | `Cmd+Opt+H` | `Ctrl+Alt+H` |
| Toggle Runbooks Drawer | `Cmd+Opt+J` | `Ctrl+Alt+J` |
| Toggle Connections Sidebar | `Cmd+B` | `Ctrl+Shift+B` |
| Toggle SFTP File Browser | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| Search Scrollback | `Cmd+F` | `Ctrl+Shift+F` |
| IntelliSense Autocomplete | `Ctrl+Space` | `Ctrl+Space` |
| Snippets Drawer | `Cmd+Shift+S` | `Ctrl+Shift+S` |
| Quick Theme Switcher | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Vi Copy Mode / Quick Select Hints | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| Preferences | `Cmd+,` | `Ctrl+,` |

---

## Configuration, Schema & Privacy

Pawsh stores clean, human-readable settings (`config.toml`), named launch configs (`launch_configs.toml`), custom themes (`themes/`), completion specs (`completions/`), external plugins (`plugins/external/`), and logs (`logs/`) in your OS config folder — and automatically reloads external edits live:

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

- **Schema Validation & Safe Migrations:** Saved configs include a `#:schema` header pointing to [`assets/schema/config.schema.json`](assets/schema/config.schema.json) for Taplo / Even Better TOML autocomplete. Typos trigger a non-blocking unknown-key warning banner without breaking startup; corrupt files enter read-only recovery with atomic `config.toml.broken-*` backups; version upgrades (`v0 → v1 → v2`) create automatic pre-migration backups; and **Preferences → About** supports secret-scrubbed **Export**, validated preview-diff **Import**, and **Reset All Settings**.
- **Security & Supply Chain:** Passwords, SSH passphrases, TOTP seeds, webhook tokens, and AI API keys live exclusively in your OS keychain (zeroized in memory). Pawsh's CI runs `cargo-deny`, Dependabot, 8 nightly `cargo-fuzz` targets, `proptest` suites, coverage floors, and benchmark regression guards. See [`SECURITY.md`](SECURITY.md).

---

## Building from Source & Technical Docs

```bash
# Run Pawsh with all 36 built-in plugins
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
pawsh cli launch my-workspace
pawsh cli list-sessions --json
pawsh cli set-theme tokyo-night
```

Run `pawsh --help` or `pawsh cli --help` to see all available flags and subcommands.

#### Build & Test Prerequisites

- **Rust:** Toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (100% pure Rust — no OpenSSL, libssh2, or CMake required).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio Build Tools with MSVC C++ workload.
- **Linux:** `libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev` (or run `nix develop`).

```bash
# Minimal core-only compile (excludes all 36 plugin crates & external runtime)
cargo build --release -p pawsh-app --no-default-features --bin pawsh

# Tests, lints, i18n & docs verification
cargo nextest run --workspace
cargo lint
python3 scripts/check-i18n-keys.py
python3 scripts/check-docs-counts.py
```

</details>

### Deep-Dive Documentation & Community

- [Upgrading to Pawsh 2.0 (`docs/migration-2.0.md`)](docs/migration-2.0.md) — Config migrations, external plugin ABI v2, Flatpak & team sync upgrade notes
- [Architecture Overview (`docs/architecture.md`)](docs/architecture.md) — 5-layer Rust workspace (12 core crates + 36 built-in plugins = 48 crates)
- [Shell Integration Guide (`docs/shell-integration.md`)](docs/shell-integration.md) — Automatic zero-rc-edit injection, OSC 133/7/1337, SSH bootstrap & troubleshooting
- [Built-in Plugin API (`docs/plugin-api.md`)](docs/plugin-api.md) — `PawshPlugin`, `UiPlugin`, `ServiceRegistry`, and `HostAction` contracts
- [External Plugin Developer Guide (`docs/plugin-dev-guide.md`)](docs/plugin-dev-guide.md) — Sandboxed `wasmi` 2.0 WASM & Lua plugins, WIT ABI v2, and `pawsh-plugin-sdk` ([中文版](docs/plugin-dev-guide_CN.md))
- [Accessibility Guide (`docs/accessibility.md`)](docs/accessibility.md) — AccessKit 0.24, Linux AT-SPI2, VoiceOver, UIA, keyboard navigation & High Contrast
- [Packaging & Auto-Update Guide (`docs/packaging.md`)](docs/packaging.md) — Update channels, health-check rollback, Flatpak portals & Nix flake
- [Translating Pawsh (`docs/translating.md`)](docs/translating.md) — Contributing Fluent (`.ftl`) community localizations
- [Performance Benchmarks (`docs/benchmarks.md`)](docs/benchmarks.md) — Criterion benchmarks & PTY stress tests
- [Visual Design Spec (`docs/design-spec.md`)](docs/design-spec.md) — UI tokens, spacing, and interaction details
- [Contributing (`CONTRIBUTING.md`)](CONTRIBUTING.md) · [Security Policy (`SECURITY.md`)](SECURITY.md) · [Code of Conduct (`CODE_OF_CONDUCT.md`)](CODE_OF_CONDUCT.md) · [Changelog (`CHANGELOG.md`)](CHANGELOG.md)

---

## License

Licensed under the [MIT License](LICENSE).
