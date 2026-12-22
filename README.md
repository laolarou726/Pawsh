<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/pawsh-dark-1024.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/pawsh-light-1024.png" />
    <img alt="Pawsh App Icon" src="assets/icons/pawsh-dark-1024.png" width="120" />
  </picture>

  <h1>Pawsh</h1>

  <p>
    <strong>A high-performance, modular, cross-platform GPU terminal emulator &amp; pure-Rust multi-protocol SSH workstation built with Rust + GPUI Kit 1.1 (GPUI 0.3).</strong>
  </p>

  <p>
    <img alt="Rust 1.100.1+" src="https://img.shields.io/badge/Rust-1.100.1%2B%20(Edition%202024)-orange?logo=rust" />
    <img alt="GPUI Kit 1.1 (GPUI 0.3)" src="https://img.shields.io/badge/UI-GPUI%20Kit%201.1%20(GPUI%200.3)-3b82f6" />
    <img alt="Platforms" src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-64748b" />
    <img alt="31 Built-in Plugins + WASM/Lua" src="https://img.shields.io/badge/Plugins-31%20Built--in%20%2B%20WASM%2FLua-10b981" />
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

Most modern terminals force a choice between a bare-bones emulator and a bloated monolith. **Pawsh** combines a **zero-stall GPU terminal microkernel** with **31 independently toggleable built-in plugins** and a **pure-Rust sandboxed WASM / Lua external plugin runtime** in a strict 5-layer, 41-crate Rust workspace:

- **Zero-Overhead Microkernel:** Every non-core capability—SSH, SFTP, SCP, port-forwarding tunnels, Serial, Containers/Kubernetes, Mosh, Telnet/Raw TCP, `tmux -CC` / headless Mux, split panes, tab groups, command palette, snippets, triggers, session recorder, search, minimap, broadcast, OSC 133 command blocks, IntelliSense, output highlighting, telemetry, notifications, cloud vault sync, shortcuts HUD, themes, acrylic/wallpapers/shaders, environment isolation, status bar, smooth motion, and opt-in AI—is an optional plugin. Disable them all live (**Preferences → Plugins**), at launch (`--no-plugins`), or at compile time (`--no-default-features`) to run a lean, opaque native GPU terminal with zero plugin overhead.
- **Modern Protocols & Low Tail Latency:** Off-thread VTE parsing and bounded PTY I/O (`<= 4 MiB` flow control) publish incremental copy-on-write snapshots (`16B Copy CompactCell` + `ArcSwap`) to isolated per-pane GPUI entities painted by a two-tier GPU renderer—complete with **Kitty / Sixel / iTerm2 inline graphics**, exact **vector Box Drawing / Braille / Powerline geometry**, **font ligatures & OpenType features**, **Kitty Keyboard Protocol (`CSI u`) + `modifyOtherKeys`**, **DEC Mode 2026 synchronized output**, **OSC 8 clickable hyperlinks**, and native **platform accessibility trees** (Windows UIA, macOS NSAccessibility, Linux AT-SPI).
- **100% Pure-Rust Multi-Protocol Enterprise Stack:** Zero OpenSSL, libssh2, CMake, or C VM dependencies—powered by `russh 0.66` (`ring`) with OS Credential Vault integration, SSH Agent & FIDO2/YubiKey touch prompts, multi-hop `ProxyJump`, `ProxyCommand`, conditional `Match`, OpenSSH certificates + `@cert-authority`/`@revoked`, X11 forwarding, `SetEnv`/`SendEnv`, built-in SSH Key Manager + `ssh-copy-id`, 6 competitor host importers, pipelined resumable SFTP v3, drag-and-drop SFTP, `-L`/`-R`/`-D` tunnels, plus native **Serial**, **Docker / Podman / Kubernetes**, **Mosh**, **Telnet / Raw TCP**, and **`tmux -CC` + headless Mux** transports.
- **Scriptable, Safe & Native Bilingual UI (`en` / `zh-CN`):** Authenticated single-instance IPC remote control (`pawsh cli`), conflict-free user-customizable `[keybindings]`, Vi/Copy Mode & Quick Select Hints, multi-line paste safety & `PROD`/`STAGING` dangerous-command guard, zero-knowledge Argon2id+HKDF+AEAD encrypted Credential & Team Vault sync, and lock-free `ArcSwap` bilingual localization across Core and all 31 built-in plugins.

---

## Features & Screenshots

### Core GPU Terminal Engine, Modern Protocols & Accessibility

Always available—even when all 31 built-in plugins are disabled:

- **Off-Thread VTE & Modern Terminal Protocols (`pawsh-term`):** Built on `alacritty_terminal` + `vte` with 16/256-color & 24-bit TrueColor RGB, bold/italic/dim/underline/double-underline/undercurl/strikethrough/inverse, wide CJK & ZWJ emoji alignment, native IME composition (`EntityInputHandler`), alternate screen, bracketed paste, SGR mouse reporting, **OSC 8 explicit + auto-detected URL and `file:line:col` clickable hyperlinks** (`Cmd`/`Ctrl`+Click with URI allowlist & direct-argv dispatch), **Kitty Keyboard Protocol (`CSI u`) + xterm `modifyOtherKeys`**, **VT queries** (OSC 10/11/12 palette queries, CSI 14t/16t/18t geometry queries, policy-gated **OSC 52 clipboard read** `Disabled` / `Prompt` / `Allow`), **DEC Mode 2026 synchronized output**, **OSC 9;4 progress bar** (with Windows taskbar `ITaskbarList3` progress), **OSC 9 / 99 / 777 desktop notifications**, OSC 0/2/7 titles & CWD, OSC 133 semantic markers, and configurable scrollback (default 10,000 lines).
- **Inline Terminal Graphics & Exact Vector Geometry:** Pure-Rust decoders for **Kitty Graphics Protocol (`APC G`)**, **Sixel (`DCS q`)**, and **iTerm2 Inline Images (`OSC 1337;File=...`)**—including a self-contained pure-Rust PNG decoder with decompression-bomb bounds and per-session bounded LRU eviction—composited cleanly onto `TerminalCanvas` with `z_index` layering and scrollback viewport clipping. Exact cell-aligned vector geometry paints Unicode Box Drawing (`U+2500..=U+257F`), Block Elements (`U+2580..=U+259F`), Shades, Braille (`U+2800..=U+28FF`), and Powerline glyphs (`U+E0B0..=U+E0B7`) with zero font gaps.
- **Zero-Stall Concurrency & Two-Tier GPU Canvas (`SessionWorkerHandle` + `TerminalPaneView`):**
  - Dedicated background Tokio worker with 64 KiB slab PTY reader, bounded channel backpressure (`<= 4 MiB`), adaptive burst coalescing, 32 KiB cooperative UI yields, incremental `Term::damage()` copy-on-write snapshots (`16B Copy CompactCell` + `Arc::ptr_eq` immutable row identity checks), SIMD `memchr` scrollback search, and lock-free `ArcSwap` snapshot & input encoding.
  - Per-pane `Entity<TerminalPaneView>` isolation ensures output bursts, cursor blink, selection drags, and scrolling never re-render workbench chrome or sibling panes.
  - **Tier 1 (`AsciiDirect`):** Zero-shaping direct glyph painting (`window.paint_glyph`) backed by a pre-populated 4×95 printable ASCII atlas aligned to GPUI `ShapedLine` with 0px baseline delta.
  - **Tier 2 (`Shaped`):** Coalesced `RunStyleKey` batching, contiguous 2-column CJK shaping, **programming font ligatures & configurable OpenType features** (`calt`, `liga`, `ss01`, `zero`, etc.), scroll-resilient content-hash LRU row cache (512 entries), PUA/icon/ZWJ grapheme cache (1,024 entries), and sub-pixel smooth scrolling.
- **Ergonomics, Safety & Window Modes:**
  - **Vi / Copy Mode** (`Cmd+Shift+Space` / `Ctrl+Shift+Space`: `hjkl`/word/line motions, char/line/block visual selection, `/` & `?` search, `y` yank) and **Quick Select / Hints Mode** (`Cmd+Shift+O` / `Ctrl+Shift+O`: type label to copy, `Shift+label` to open URLs, paths, Git SHAs, IPs, or UUIDs).
  - **Paste Safety & Dangerous-Command Guard:** Multi-line paste confirmation modal (inline payload editing, "Paste Single Line" normalization, bracketed-paste awareness) plus `PROD` / `STAGING` dangerous-command interception modal before Enter reaches the shell.
  - **Workspace & Window Ergonomics:** Ordered **Icon/Nerd Font → English Mono → Chinese/CJK → Emoji** fallback chain, 4 cursor blink modes (**Solid**, **Blink**, **Fade**, **Pulse**), interactive **Preferences → Keybindings** editor (`[keybindings]` overrides with live conflict detection), opt-in **Workspace / Session Restoration** (`workspace.json`), **Reopen Closed Tab**, **cross-window live tab tear-off & merge**, **Quake drop-down visor** (``Ctrl+` ``), **Always on Top**, **System Tray**, **Audio Bell** (`Off` / `System` / `Custom`), external `config.toml` & `themes/*.toml` live hot-reload, `--cwd` / positional directory launch, and single-instance **`pawsh cli`** IPC remote control.
- **Native Platform Accessibility Tree:** Semantic `A11yTree`, deterministic `FocusTrapManager` & roving keyboard focus traversal across toolbars/drawers/modals, `TerminalA11yAdapter` (viewport UTF-16/char offset mapping + throttled live announcements), and pure-Rust OS accessibility bridges for **Windows UIA**, **macOS NSAccessibility**, and **Linux AT-SPI**.
- **Minimal Native Chrome & Diagnostics:** Frameless `38px` titlebar (`IconName::Pawsh` brand mark on Windows/Linux, macOS traffic-light spacer), core tab strip, `+` New Local Tab, centered floating **Preferences** modal (`Terminal`, `Keybindings`, `Workspace`, `Plugins`, `About` + dynamic plugin tabs), OOBE first-run setup wizard, built-in GitHub Releases auto-updater (macOS & Windows with mandatory SHA-256 verification), and non-blocking rotating file logs.

---

### Pure-Rust Enterprise SSH, SFTP & Multi-Protocol Workbench

- **Enterprise SSH Client (`pawsh.ssh`):** Pure-Rust `russh 0.66` (`ring`, zero OpenSSL/libssh2/CMake) transport with live-synced `~/.ssh/config` (`Include`, multi-hop `ProxyJump`, **`ProxyCommand`**, conditional **`Match`**, **`CertificateFile`**, **`ForwardX11`**, **`SetEnv` / `SendEnv`**), `~/.ssh/known_hosts` SHA-256 + OpenSSH **`@cert-authority` / `@revoked`** verification, HTTP CONNECT/SOCKS5 proxies, collapsible `264px` sidebar (active sessions, favorites, groups, tags, color badges, environment pills), Host Editor & auth/host-key modals, and Quick Connect provider.
- **Hardware-Backed Credentials, Key Manager & Competitor Importers:** Native **Apple Keychain**, **Windows Hello & Credential Manager**, and **Linux Secret Service** integration—plaintext passwords and passphrases are never written to TOML. Unified SSH Agent discovery (Windows OpenSSH named pipe, 1Password, PuTTY Pageant, Unix `$SSH_AUTH_SOCK`), FIDO2/YubiKey touch prompts, sleep/wake/network-change auto-reconnect, built-in **SSH Key Manager** (generate/inspect Ed25519/RSA/ECDSA keys + one-click **`ssh-copy-id`**), and **6 competitor host importers**: **Termius** (JSON/CSV), **Tabby** (`config.yaml`), **MobaXterm** (`.mxtsessions`), **Xshell** (`.xsh`), **PuTTY** (`.reg` & native Windows Registry), and **FinalShell** (JSON).
- **SFTP File Transfer (`pawsh.sftp`), Drag-and-Drop SFTP (`pawsh.scp`) & Tunnels (`pawsh.ssh_tunnels`):**
  - Pipelined SFTP v3 dual-pane file manager & transfer queue (session-bound right drawer `Cmd+Shift+E` / `Ctrl+Alt+E`, workspace tab, or standalone OS window) featuring **Follow Terminal CWD**, remote text/image preview & external-editor **Remote Edit with auto-upload**, **resumable transfers**, interactive **Conflict Resolution modal**, **drag-out** download, recursive **remote filename/content search**, and per-host **bookmarks**.
  - Drag local files and folders directly onto SSH panes to upload recursively via pipelined SFTP (`pawsh.scp`).
  - Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) port-forwarding tunnels (`pawsh.ssh_tunnels`) with live RX/TX traffic counters, port conflict hints, and `~/.ssh/config` import.
- **Multi-Protocol Transports (`pawsh.serial`, `pawsh.containers`, `pawsh.mosh`, `pawsh.telnet`, `pawsh.mux`):**
  - **Serial Port (`pawsh.serial`):** Pure-Rust cross-platform `COM` / `/dev/tty*` discovery, baud/data/parity/stop/flow control, live DTR/RTS toggles, and canonical Hex+ASCII view.
  - **Containers & Kubernetes (`pawsh.containers`):** Background auto-discovery for **Docker**, **Podman**, and **Kubernetes (`kubectl`)** contexts & pods with interactive `exec`, streaming `logs`, sidebar (`Cmd+Alt+D` / `Ctrl+Alt+D`), and Quick Connect (`docker://`, `podman://`, `k8s://`).
  - **Mosh (`pawsh.mosh`):** Mobile Shell UDP roaming wrapper with Windows WSL fallback, profile manager (`Cmd+Alt+M` / `Ctrl+Alt+M`), and built-in **Local Predictive Echo Engine**.
  - **Telnet & Raw TCP (`pawsh.telnet`):** Pure-Rust RFC 854 IAC / NAWS / TTYPE / SGA / ECHO / BINARY negotiation, Raw TCP socket transport (`telnet://`, `tcp://`), Local Echo toggle, and Hex view.
  - **Terminal Multiplexer (`pawsh.mux`):** iTerm2-style **`tmux -CC`** control-mode integration (mapping tmux layouts natively onto Pawsh panes) plus a pure-Rust headless persistent **`pawsh-mux-server`** client/server multiplexer (`Cmd+Alt+X` / `Ctrl+Alt+X`, `tmux-cc://`, `mux://`).

<p align="center">
  <img src="assets/screenshots/ssh-security.png" alt="SSH sidebar and SSH Security Preferences showing Windows Hello & Credential Manager, credential policy toggles, and SSH agent discovery in Rosé Pine" width="100%" />
</p>

---

### Developer Productivity, Automation & Optional AI Suite

- **Command Palette & Quick Connect (`pawsh.command_palette`):** Raycast-style `560px` omni-search modal (`Cmd+K` / `Ctrl+Shift+K`) fuzzy-searching every active Core/plugin command, Quick Connect targets across all enabled transports, and Command Snippets.
- **Spatial Split Panes (`pawsh.split_panes`) & Tab Groups (`pawsh.tabs`):**
  - Recursive horizontal/vertical binary splits with drag-resizable dividers, directional focus (`Ctrl+Shift+Arrows`), keyboard resize (`Alt+Shift+Arrows`), equalize (`Cmd/Ctrl+Alt+=`), directional & cyclic pane swap, **Break Pane to Tab** (`Cmd/Ctrl+Alt+Shift+T`), pane zoom, and safe tab promotion on disable.
  - Chrome-like collapsible colored tab groups, pinned tabs, spring drag-and-drop reordering, right-click menus, per-session watermarks, unread output badges, and a left **Tabs Tree Sidebar** (`Cmd+Alt+B` / `Alt+Shift+B`).
- **Command Snippets (`pawsh.snippets`), Output Triggers (`pawsh.triggers`) & Session Recorder (`pawsh.recorder`):**
  - **Snippets (`pawsh.snippets`):** Folder-organized command templates with built-in variables (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`), interactive parameter prompts (`{{var|prompt|default}}`), and **Insert / Execute / Broadcast** modes (`Cmd/Ctrl+Shift+S`, `Cmd/Ctrl+Alt+K`).
  - **Output Triggers (`pawsh.triggers`):** Microsecond lock-free Aho-Corasick + `RegexSet` matcher supporting expect-style `SendText` (with cooldown, rate-limit, consecutive-send, and one-shot anti-loop guardrails), `Notify`, `HighlightBadge`, `OverrideEnvPreset`, and `ToggleSessionLogging` (`Cmd/Ctrl+Alt+G`).
  - **Session Recorder & Redacted Logging (`pawsh.recorder`):** One-click `.txt`, `.ans`, and styled `.html` transcript export; per-host streaming auto-logging with built-in + custom regex **secret redaction** (AWS keys, Bearer/JWT tokens, PATs, key/value secrets, multi-line PEM blocks) before disk write; and **Asciinema v2 (`.cast`)** recording (`Cmd/Ctrl+Alt+R`) with a built-in GPU **Replay Viewer** (`Cmd/Ctrl+Alt+Shift+R`, seek bar, `0.5×–4×` speed, markers).
- **Search (`pawsh.search`), Minimap (`pawsh.minimap`), Command Blocks (`pawsh.command_blocks`), Local & Remote IntelliSense (`pawsh.intellisense`), Output Highlighting (`pawsh.highlighter`), Broadcast (`pawsh.broadcast`), Telemetry (`pawsh.telemetry`), Notifications (`pawsh.notifications`) & Shortcuts HUD (`pawsh.shortcuts_hud`):**
  - Incremental SIMD console search (`Cmd+F` / `Ctrl+Shift+F`) paired with a GPU-painted scrollback minimap (`pawsh.minimap`).
  - Semantic OSC 133 command block gutters with exit codes, duration, collapse/expand, copy actions, managed shell auto-config, and an optional **Explain & Fix** pill on failed commands when `pawsh.ai` is enabled.
  - Async non-blocking **Terminal IntelliSense** (`Ctrl+Space`) with CLI specs, multi-shell history, prompt-derived local CWD paths, and **remote SSH directory & shell history completions** over active SSH sessions.
  - Dual Aho-Corasick + `RegexSet` output highlighting, multi-window command broadcast (`Cmd+Shift+B` / `Ctrl+Alt+B`), local & SSH live telemetry bar, native OS command-completion & OSC 9/99/777 notifications, and modifier-hold **Shortcuts Cheat Sheet HUD** (`Cmd+/` / `Ctrl+Alt+/`).
- **Optional BYOK AI Assistant (`pawsh.ai` — Disabled by Default):** Ships **inactive by default** (`enabled_by_default: false`) with zero network, observers, or runtime overhead until explicitly enabled. Pure-Rust client supporting **OpenAI**, **Anthropic**, **Google Gemini**, **OpenAI-Compatible custom endpoints**, and **Local Ollama**. API keys are stored exclusively in the OS Credential Store (`Zeroizing<String>`), and **AI never auto-executes**: every generated command or failed-command fix renders in a preview card with **Insert** (CR/LF stripped, never presses Enter), **Copy**, or two-step explicitly confirmed **Run** (with elevated mandatory confirmation banners in `PROD`/`STAGING`).

<p align="center">
  <img src="assets/screenshots/command-palette.png" alt="Command Palette & Quick Connect modal in Tokyo Night showing fuzzy-searchable SSH hosts and Core commands" width="100%" />
</p>

---

### Themes, Color Studio, Acrylic, Wallpapers, Shaders & Environment Isolation

- **Themes, 5 Community Importers & 32-Slot Color Studio (`pawsh.themes`):** 10 curated built-in Light & Dark themes (**Pawsh Obsidian**, **Pawsh Porcelain**, **Tokyo Night**, **Tokyo Night Day**, **Catppuccin Mocha**, **Catppuccin Latte**, **Dracula**, **Nord**, **Rosé Pine**, **Gruvbox Dark**), **5 pure-Rust community theme importers** (**iTerm2 `.itermcolors`**, **Alacritty TOML**, **Kitty `.conf`**, **Base16 YAML**, **Windows Terminal JSON**) with automatic WCAG 2.1 AA chrome derivation, **Follow System Appearance** Light/Dark switching, live-reloaded `themes/*.toml` persistence, Quick Theme Switcher (`Cmd+Alt+T` / `Ctrl+Alt+T`), and a 32-slot Hex/RGB/HSL live color editor with real-time WCAG contrast badges.
- **Window Effects, Custom Wallpapers & Visual Shaders (`pawsh.window_effects`):** OS-native **Acrylic / Vibrancy** (linear-light dual-scale vibrant blur), **Transparent**, and **Opaque** backdrop modes (`Cmd+Alt+U` / `Ctrl+Alt+U`), live window & chrome opacity sliders, terminal padding, focus glow, dim unfocused panes, **custom background wallpapers** (`Cover` / `Contain` / `Fill` / `Tile` / `Center`, opacity, blur, color tint), and optional GPU **visual shader presets** (`Subtle CRT`, `Soft Bloom`, `Cursor Trail`). Disabling restores solid opaque surfaces with zero overhead.
- **Visual Environment Isolation & Command Guard (`pawsh.env_isolation`):** Custom titlebar color washes, highlighted borders, subtle background watermarks, per-pane badges, and **dangerous-command interception guardrails** for **PROD**, **STAGING**, **DEV**, **TESTING**, **SANDBOX**, and custom glob/host rules.
- **Status Bar (`pawsh.status_bar`) & Smooth Motion (`pawsh.motion`):** Quiet `26px` bottom status bar hosting session status, OSC 9;4 progress bar, grid dimensions, zoom chip, and plugin segments; analytic spring/easing motion engine with 5 performance presets (`Ultra`, `Balanced`, `Low-End PC`, `Minimal`, `Off`), hover micro-interactions, sub-pixel smooth scrolling, and OS `reduce_motion` support.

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

### Universal Plugin Platform, Sandboxed External Plugins, Encrypted Vault Sync & Bilingual UI

- **Live Plugin Lifecycle (`Preferences → Plugins`):** Toggle any of the **31 built-in plugins** ON or OFF live without restarting (`pawsh.ai` ships disabled by default), or switch to **Disable All (Core Only)** in one click. The fault-isolated `PluginHost` automatically purges disabled plugins' hooks, observers, commands, services, translations, and keybindings with zero dangling state.
- **Sandboxed WASM & Lua External Plugin Ecosystem (`crates/pawsh-plugin-runtime`):** Drop third-party plugins into `<config_dir>/plugins/external/<plugin>/` with a `plugin.toml` manifest alongside either a **WebAssembly (`.wasm`)** binary or a **Lua (`.lua`)** script. Executed inside Pawsh's 100% pure-Rust fuel-metered VMs (zero C / wasmtime / mlua deps) with strict `PluginCapabilities` checks, memory/call-depth caps, fault isolation, and automatic mtime+SHA-256 live hot-reload.
- **Zero-Knowledge Encrypted Credential & Team Vault Sync (`pawsh.cloud_sync`):** Client-side **Argon2id + domain-separated HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305** Vault v2 encryption syncing settings, custom themes, opt-in SSH credentials & key pairs, snippets, and triggers over **GitHub Gist**, **WebDAV**, **S3-Compatible storage**, or a **Local / Cloud-Synced Folder**—complete with **field-level conflict diff & merge UI**, bounded **encrypted revision history & rollback**, and **Shared Team Vaults** (`ReadOnly` / `ReadWrite`).
- **Native Bilingual Localization (`en` / `zh-CN`):** Lock-free `ArcSwap<I18nSnapshot>` registry covering Core and all 31 built-in plugins with instant hot-swap between **Follow System**, **English**, and **简体中文** (plus `PAWSH_LOCALE` override).

<table>
  <tr>
    <td width="50%">
      <img src="assets/screenshots/plugins-manager.png" alt="Preferences Plugins manager showing live per-plugin toggles and Enable All / Disable All controls in Dracula" />
      <p align="center"><sub><strong>Plugin Manager (Live Per-Plugin Toggles)</strong> — <em>Dracula</em></sub></p>
    </td>
    <td width="50%">
      <img src="assets/screenshots/i18n-zh-cn.png" alt="Simplified Chinese localized Pawsh interface showing the Multi-Font Fallback Chain editor and SSH sidebar in Nord" />
      <p align="center"><sub><strong>Simplified Chinese UI &amp; Multi-Font Chain</strong> — <em>Nord</em></sub></p>
    </td>
  </tr>
</table>

---

## Built-in Toggleable Plugins (31)

Every built-in plugin can be toggled live in **Preferences → Plugins** or excluded at compile time via its Cargo feature flag in `crates/pawsh-app/Cargo.toml` (all are enabled by default at runtime **except `pawsh.ai`**, which is opt-in):

| Plugin | ID | Cargo Feature | Category | Description |
| :--- | :--- | :--- | :--- | :--- |
| **SSH Client** | `pawsh.ssh` | `plugin-ssh` | Transport | Pure-Rust `russh 0.66` transport, live `~/.ssh/config` (`ProxyJump`, `ProxyCommand`, `Match`, OpenSSH certs, X11, `SetEnv`/`SendEnv`), `known_hosts` + `@cert-authority`/`@revoked`, OS Credential Vault, SSH agents & FIDO2, Key Manager + `ssh-copy-id`, 6 competitor importers, seamless reconnect & `264px` sidebar. |
| **SFTP File Transfer** | `pawsh.sftp` | `plugin-sftp` | Transport | Pipelined SFTP v3 dual-pane file manager & transfer queue (drawer, tab, or standalone window) with Follow Terminal CWD, remote preview/edit auto-upload, resumable transfers, conflict modal, drag-out, remote search & bookmarks. |
| **Drag-and-Drop SFTP** | `pawsh.scp` | `plugin-scp` | Transport | Drop local files and folders onto SSH terminal panes to upload recursively via pipelined SFTP. |
| **SSH Tunnels** | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | Transport | Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) port-forward manager with live RX/TX traffic counters & conflict hints. |
| **Serial Port** | `pawsh.serial` | `plugin-serial` | Transport | Pure-Rust cross-platform `COM` / `/dev/tty*` serial transport with port discovery, baud/parity/flow control, live DTR/RTS toggles & Hex+ASCII view. |
| **Containers & Kubernetes** | `pawsh.containers` | `plugin-containers` | Transport | Auto-discovery and interactive `exec` / streaming `logs` transports for Docker (`docker://`), Podman (`podman://`), and Kubernetes pods (`k8s://`). |
| **Mosh** | `pawsh.mosh` | `plugin-mosh` | Transport | Mobile Shell (`mosh://`) UDP roaming transport wrapper with Windows WSL fallback, profile manager & local predictive echo engine. |
| **Telnet & Raw TCP** | `pawsh.telnet` | `plugin-telnet` | Transport | Pure-Rust RFC 854 Telnet (`telnet://`) with IAC/NAWS/TTYPE negotiation and Raw TCP (`tcp://`) transport with Local Echo & Hex view. |
| **Terminal Multiplexer** | `pawsh.mux` | `plugin-mux` | Transport | Native iTerm2-style `tmux -CC` control-mode pane mapping (`tmux-cc://`) and pure-Rust headless persistent `pawsh-mux-server` client/server engine (`mux://`). |
| **Split Panes** | `pawsh.split_panes` | `plugin-split-panes` | Layout | Recursive splits, drag-resizable dividers, directional focus/resize/swap, equalize, break-to-tab, pane zoom & safe tab promotion on disable. |
| **Command Palette** | `pawsh.command_palette` | `plugin-command-palette` | Navigation | Raycast-style `560px` omni-search modal fuzzy-searching active commands, Quick Connect targets across all transports & Command Snippets. |
| **Tab Groups & Tree** | `pawsh.tabs` | `plugin-tabs` | Navigation | Collapsible colored tab groups, pinned tabs, spring drag-and-drop reordering, context menus, per-session watermarks, unread hints & left tab-tree sidebar. |
| **Shortcuts Cheat Sheet HUD** | `pawsh.shortcuts_hud` | `plugin-shortcuts-hud` | Navigation | Modifier-hold / toggleable frosted overlay previewing active Core and plugin keyboard shortcuts (reflecting user overrides). |
| **Command Snippets** | `pawsh.snippets` | `plugin-snippets` | Utility | Folder-organized command snippets library with context/interactive `{{var}}` templates, fuzzy search & Insert/Execute/Broadcast modes (cloud-syncable). |
| **Output Triggers** | `pawsh.triggers` | `plugin-triggers` | Utility | Microsecond Aho-Corasick + `RegexSet` expect-style output automation (`SendText` with anti-loop guardrails, `Notify`, `HighlightBadge`, `OverrideEnvPreset`, `ToggleSessionLogging`). |
| **Session Recorder** | `pawsh.recorder` | `plugin-recorder` | Utility | One-click `.txt`/`.ans`/`.html` transcript export, per-host streaming auto-logging with pre-write secret redaction, and Asciinema v2 (`.cast`) recording & GPU replay viewer. |
| **Console Search** | `pawsh.search` | `plugin-search` | Utility | Incremental SIMD scrollback search with viewport highlights, regex, whole-word matching & next/previous match navigation. |
| **Command Broadcast** | `pawsh.broadcast` | `plugin-broadcast` | Utility | Multi-select panes across tabs and windows and broadcast input simultaneously from a single bar. |
| **Command Blocks (OSC 133)** | `pawsh.command_blocks` | `plugin-command-blocks` | Utility | Semantic command block gutters, exit codes, duration, collapse/expand, copy actions, managed shell auto-config & optional AI Explain & Fix button. |
| **IntelliSense** | `pawsh.intellisense` | `plugin-intellisense` | Utility | Async cursor-anchored completion popup for CLI specs, multi-shell history, prompt-derived local CWD paths & remote SSH directory/history completions. |
| **System Info Telemetry** | `pawsh.telemetry` | `plugin-telemetry` | Utility | Real-time CPU, memory, network RX/TX, load & uptime bar for local and SSH sessions (Top Bar, Bottom Bar, or Status Bar). |
| **Command Notifications** | `pawsh.notifications` | `plugin-notifications` | Utility | Native OS desktop notifications for long-running command completion and OSC 9/99/777 terminal alerts with click-to-focus. |
| **Encrypted Cloud & Team Sync** | `pawsh.cloud_sync` | `plugin-cloud-sync` | Utility | Zero-knowledge Argon2id+HKDF+AEAD Vault v2 sync (GitHub Gist, WebDAV, S3, local folder) for settings, credentials, SSH keys, snippets & triggers with field-level conflict diff, revision rollback & Team Vaults. |
| **AI Assistant *(Opt-In)*** | `pawsh.ai` | `plugin-ai` | Utility | **Disabled by default.** Zero-overhead BYOK AI assistant (OpenAI, Anthropic, Gemini, OpenAI-compatible, Ollama) with OS Credential Store keys and strict never-auto-execute preview & `PROD`/`STAGING` confirmation guardrails. |
| **Themes & Color Studio** | `pawsh.themes` | `plugin-themes` | Appearance | 10 curated Light/Dark themes, 5 community importers (`.itermcolors`, Alacritty, Kitty, Base16, Windows Terminal), Follow System switching, live `themes/*.toml`, Quick Switcher & 32-slot WCAG editor. |
| **Window Effects & Shaders** | `pawsh.window_effects` | `plugin-window-effects` | Appearance | OS-native Acrylic/Vibrancy/Transparent/Opaque backdrop modes, custom wallpapers, GPU shader presets (`Subtle CRT`, `Soft Bloom`, `Cursor Trail`), opacity, padding, focus glow & dim unfocused panes. |
| **Environment Isolation** | `pawsh.env_isolation` | `plugin-env-isolation` | Appearance | Visual top-bar washes, borders, watermarks, badges & dangerous-command interception guardrails for `PROD`/`STAGING`/`DEV`/`TESTING`/`SANDBOX` & custom host rules. |
| **Output Highlighting** | `pawsh.highlighter` | `plugin-highlighter` | Appearance | Dual Aho-Corasick + `RegexSet` keyword & regex highlighting with 4 curated presets and live hot-swap. |
| **Scrollbar & Minimap** | `pawsh.minimap` | `plugin-minimap` | Appearance | GPU-painted strided scrollback minimap with viewport indicator and live search match markers. |
| **Smooth Motion** | `pawsh.motion` | `plugin-motion` | Appearance | Analytic springs, easing curves, 5 performance presets (`Ultra`–`Off`), hover micro-interactions, sub-pixel smooth scrolling & 30fps breathing cursor (respects OS `reduce_motion`). |
| **Status Bar** | `pawsh.status_bar` | `plugin-status-bar` | Chrome | Quiet `26px` bottom workspace status bar hosting session status, OSC 9;4 progress bar, grid dimensions, zoom chip & plugin segments. |

> **External WASM / Lua Plugins (`external-plugins` Cargo feature):** In addition to the 31 built-in plugins, `crates/pawsh-plugin-runtime` dynamically loads and hot-reloads sandboxed third-party WebAssembly (`.wasm`) and Lua (`.lua`) plugins from `<config_dir>/plugins/external/` with zero overhead when empty and zero compile-time inclusion under `--no-default-features`.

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

Strict 5-layer acyclic Cargo workspace (**41 crates total**: 10 `crates/*` core/foundation/app crates + 31 Layer-3 built-in plugin crates, Rust edition `2024`, 100% pure-Rust supply chain):

| Layer | Crates | Role |
| :--- | :--- | :--- |
| **0 — Domain Core** | `crates/pawsh-core` | Zero-UI kernel: `CompactCell` (16B `Copy`), `TerminalRow`, `TerminalSnapshot`, `LayoutNode` (incl. spatial ops), `InlineImageData` / `VisibleImagePlacement`, `ThemePalette`, `SurfaceStyle`, `SessionTarget`, `SessionTransport`, lock-free `I18nRegistry` (`en` / `zh-CN`), non-blocking rotating logging primitives, `EnvironmentVisualStyle`, and `RowHighlighter` contracts. |
| **1 — Runtime & Contracts** | `crates/pawsh-config`, `crates/pawsh-plugin-api`, `crates/pawsh-term`, `crates/pawsh-ssh` | Atomic TOML config + `[keybindings]` + `[window]` + `[workspace]` + external hot-reload watcher + legacy v0 migration; fault-isolated `PluginHost` + typed `ServiceRegistry` + `WorkspaceHub` + observer/sync/snippet/command-guard contracts; high-speed VTE + modern protocols + inline graphics parsers + Vi/Hints + `ObserverHub` + transcript/Asciinema export + `SessionWorkerHandle`; pure-Rust SSH stack (`russh`, `ProxyJump`/`ProxyCommand`/`Match`/certs/X11, OS Credential Vault, agents/FIDO2, Key Manager, 6 importers, resumable SFTP v3, SCP, tunnels, remote IntelliSense & telemetry). |
| **2 — GPUI Libraries, UI Facade & External Runtime** | `crates/pawsh-motion`, `crates/pawsh-components`, `crates/pawsh-ui`, `crates/pawsh-plugin-runtime` | Analytic spring/easing motion & smooth scroll engine (`pawsh-motion`); standalone GPUI Kit 1.1 (`gpui-component`) component kit with acrylic blur & additive accessibility props (`pawsh-components`); `ResolvedTheme` (`[Hsla; 256]` LUT), 41 embedded SVG icons, window chrome, system accent tracking, `UiPlugin`/`UiExtensionRegistry` & native Windows UIA / macOS NSAccessibility / Linux AT-SPI accessibility tree (`pawsh-ui`); pure-Rust sandboxed WASM + Lua external plugin runtime (`pawsh-plugin-runtime`, zero UI deps). |
| **3 — Built-in Plugins** | `plugins/pawsh-plugin-*` (**31 crates**) | Self-contained, independently toggleable plugin crates covering transports (SSH, SFTP, SCP, Tunnels, Serial, Containers, Mosh, Telnet, Mux), layout/navigation (Split Panes, Command Palette, Tabs, Shortcuts HUD), productivity/automation (Snippets, Triggers, Recorder, Search, Broadcast, Command Blocks, IntelliSense, Telemetry, Notifications, Cloud Sync, opt-in AI), appearance (Themes, Window Effects, Env Isolation, Highlighter, Minimap, Motion), and chrome (Status Bar). |
| **4 — Application Shell** | `crates/pawsh-app` | Thin composition root (`main.rs` + feature-gated `bootstrap.rs`), authenticated single-instance IPC server/client (`ipc/`) & `pawsh cli`, `ExternalPluginHost` bridge, `SessionObserverBridge`, multi-window `WorkspaceHub`, `TerminalPaneView` (two-tier canvas + vector glyphs + inline graphics compositing + wallpaper/shaders + hyperlinks + Vi/Hints + paste guard), `CommandGuard`, window modes (Quake/Always-on-Top/Tray/Audio Bell), Core Preferences modal (`Terminal`, `Keybindings`, `Workspace`, `Plugins`, `About`), OOBE, auto-updater, and lean `PawshWorkbench`. |

Deep dives:
- [Architecture Overview (`docs/architecture.md`)](docs/architecture.md)
- [Universal Plugin API Guide (`docs/plugin-api.md`)](docs/plugin-api.md)
- [Performance Benchmarks & Stress Tests (`docs/benchmarks.md`)](docs/benchmarks.md)
- [Visual Design Spec (`docs/design-spec.md`)](docs/design-spec.md)

---

## Installation, OS Integration & Building

### Package Managers & Prebuilt Releases

Prebuilt signed/checksummed installers and archives (`.dmg`, `.exe`, `.zip`, `.AppImage`, `.deb`, `.rpm`, `.tar.gz`, `SHA256SUMS.txt`) are published on GitHub Releases alongside automated package manager manifests under [`packaging/`](packaging/):

| Platform | Distribution Channel | Manifest / Identifier |
| :--- | :--- | :--- |
| **macOS** | Homebrew Cask | [`packaging/homebrew/pawsh.rb`](packaging/homebrew/pawsh.rb) (`cask "pawsh"`) |
| **Windows** | Winget | [`packaging/winget/Pawsh.Pawsh.yaml`](packaging/winget/Pawsh.Pawsh.yaml) (`Pawsh.Pawsh`) |
| **Windows** | Scoop | [`packaging/scoop/pawsh.json`](packaging/scoop/pawsh.json) (`pawsh`) |
| **Linux (Arch)** | AUR | [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) (`pawsh-bin`) |
| **Linux (Universal)** | Flatpak | [`packaging/flatpak/io.github.pawsh.Pawsh.yml`](packaging/flatpak/io.github.pawsh.Pawsh.yml) (`io.github.pawsh.Pawsh`) |

### OS File-Manager Context Menus ("Open Pawsh Here")

- **Windows Explorer:** Included as an optional bilingual task in the Inno Setup installer ([`packaging/windows/pawsh.iss`](packaging/windows/pawsh.iss), launching `pawsh --cwd "%V"`).
- **macOS Finder Quick Action ("New Pawsh Tab at Folder"):**
  ```bash
  ./packaging/macos/install-finder-service.sh
  ```
- **Linux Desktop, GNOME Nautilus, KDE Dolphin & Xfce Thunar:**
  ```bash
  ./packaging/linux/install-context-menu.sh --all
  ```

### Build, Test & Packaging from Source

#### Prerequisites

- **Rust toolchain:** Rust `1.100.1+` (pinned via [`rust-toolchain.toml`](rust-toolchain.toml)).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio Build Tools with MSVC C++ workload (zero OpenSSL, libssh2, or CMake required).
- **Linux:** Wayland/X11 + Vulkan/fontconfig dev headers (`libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev`).

#### Commands

```bash
# Full build with all 31 built-in plugins + WASM/Lua external plugin runtime
cargo run -p pawsh-app --bin pawsh

# Release build
cargo build --release -p pawsh-app --bin pawsh

# Pure Core-Only runtime mode (all plugins disabled, re-enable anytime in Preferences -> Plugins)
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# Pure Core-Only compile-time build (zero SSH, runtime, or plugin crates compiled)
cargo run -p pawsh-app --no-default-features --bin pawsh

# Custom compile-time plugin subset (e.g. only split panes, themes, and status bar)
cargo run -p pawsh-app --no-default-features --features "plugin-split-panes,plugin-themes,plugin-status-bar" --bin pawsh

# Run full 41-crate workspace test suite (requires `cargo-nextest`: `cargo install cargo-nextest --locked` or prebuilt binary), doctests & clippy lints
cargo nextest run --workspace                  # alias: cargo test-all
cargo nextest run -p pawsh-app --no-default-features  # alias: cargo test-core
cargo test --doc --workspace
cargo lint        # alias: cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo lint-core   # alias: cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings

# Run Criterion benchmarks & release PTY stress tests (see docs/benchmarks.md)
cargo bench -p pawsh-term --bench engine_bench
cargo bench -p pawsh-app --bench render_prep_bench
cargo nextest run --release -p pawsh-term --test stress_tests --no-capture --test-threads=1
```

#### Packaging & Platform Icons

```bash
# macOS .app bundle (adaptive Light/Dark Assets.car + AppIcon.icns)
./scripts/bundle-macos.sh

# Linux Freedesktop hicolor icons & .desktop launcher
./scripts/install-linux-icons.sh
```

> On Windows, `crates/pawsh-app/build.rs` automatically embeds `assets/icons/windows/pawsh.ico` into `pawsh.exe`.

---

### Remote Control CLI (`pawsh cli`) & Single-Instance IPC

Every running Pawsh GUI instance serves an authenticated local IPC endpoint (`0600` Unix domain socket + 256-bit auth token on macOS/Linux; user-scoped Windows Named Pipe / authenticated local endpoint on Windows) so scripts, editors, and file managers can control sessions without spawning extra GUI processes:

```bash
# Open a new window or tab in the running Pawsh instance
pawsh cli new-window --cwd /srv/project
pawsh cli new-tab --cwd /srv/project --profile "PowerShell" --cmd "git status"

# Split panes and drive terminal sessions programmatically
pawsh cli split-pane --direction right --cwd /srv/project --session <id>
pawsh cli send-text --session <id> "cargo test"
pawsh cli send-text --session <id> --no-newline "ls -la"
pawsh cli get-text --session <id> --scrollback --lines 200

# Inspect sessions, focus a pane, or switch themes live
pawsh cli list-sessions --json
pawsh cli focus-session <id>
pawsh cli set-theme tokyo-night
```

### Startup CLI Flags & Environment Variables

| Flag / Env | Owner | Description |
| :--- | :--- | :--- |
| `[DIR]`, `--cwd <dir>`, `--working-directory <dir>` | Core | Start the initial local shell in `<dir>` (explicit `--cwd` takes precedence over positional `[DIR]`). |
| `--cmd <command>` | Core | Run an initial command in the startup local shell. |
| `--reuse-instance` / `--new-instance` | Core | Forward launch (`new-tab` / `new-window`) to an already running Pawsh instance over local IPC, or force a new standalone instance. |
| `--no-plugins`, `--safe-mode` | Core | Launch with all plugins disabled (pure core terminal). |
| `--enable-plugin <id>` | Core | Enable a specific plugin for this session. |
| `--disable-plugin <id>` | Core | Disable a specific plugin for this session. |
| `--open-settings` | Core | Open the Preferences modal on launch. |
| `--settings-tab <slug>` | Core | Open Preferences directly to a tab (`terminal`, `keybindings`, `workspace`, `plugins`, `about`, `themes`, `colors`, `acrylic`, `motion`, `minimap`, `highlighter`, `intellisense`, `command_blocks`, `telemetry`, `tabs`, `search`, `notifications`, `cloud_sync`, `shortcuts_hud`, `triggers`, `recorder`, `ai`, `ssh`, `env_isolation`, `ssh_tunnels`, `scp`, `sftp`, `serial`, `telnet`, `containers`, `mosh`, `mux`). |
| `--oobe` / `--skip-oobe` | Core | Force-open or skip the First-Run Setup (OOBE) wizard on launch. |
| `--no-update-check` | Core | Disable automatic background GitHub Release update checks for this session (macOS / Windows). |
| `--theme <id>` | `pawsh.themes` | Override active theme (e.g. `pawsh-obsidian`, `pawsh-porcelain`, `tokyo-night`, `catppuccin-latte`, `dracula`, `nord`). |
| `--backdrop <mode>` | `pawsh.window_effects` | Override backdrop mode (`acrylic` \| `transparent` \| `opaque`). |
| `--opacity <f32>` | `pawsh.window_effects` | Override window opacity (`0.45..=1.0`). |
| `--reduce-motion` | `pawsh.motion` | Force reduced motion (instant 0ms transitions) for this session. |
| `--motion-preset <preset>` | `pawsh.motion` | Override animation preset (`ultra` \| `balanced` \| `low_end` \| `minimal` \| `off`). |
| `--open-sidebar` / `--no-sidebar` | `pawsh.ssh` | Force the SSH & Sessions sidebar visible or hidden on launch. |
| `--open-quick-connect` | `pawsh.command_palette` | Open the Command Palette / Quick Connect modal on startup. |
| `-V`, `--version` / `-h`, `--help` | Core + Plugins | Print version or Core + registered plugin CLI options and exit. |
| `PAWSH_LOCALE` | Core (Env) | Override system locale detection when `ui.locale` is set to Follow System (`en`, `zh-CN`). |
| `PAWSH_LOG_FORMAT` | Core (Env) | Structured log encoding (`text` \| `json`; defaults to `text`). JSON includes current span and span list metadata. |
| `PAWSH_LOG_STDERR` | Core (Env) | Override mirroring logs to `stderr` (`1`/`true`/`yes`/`on` or `0`/`false`/`no`/`off`; defaults to `true` in debug builds, `false` in release). |

---

## Keyboard Shortcuts

On **macOS**, shortcuts use `Cmd` so `Ctrl+A..Z` pass uninterrupted to the shell. On **Windows & Linux**, workspace shortcuts use `Ctrl+Shift` / `Ctrl+Alt` / `Alt`. All default shortcuts across Core and **all 31 built-in plugins** are verified **zero-conflict** on both platforms, plugin shortcuts bind **only** while their owning plugin is active, and every action can be remapped or unbound in **Preferences → Keybindings** (or `[keybindings]` in `config.toml`).

| Action | Owner | macOS | Windows / Linux |
| :--- | :--- | :--- | :--- |
| New Local Shell Tab / Reopen Closed Tab | Core | `Cmd+T` / `Cmd+Shift+T` | `Ctrl+Shift+T` / `Alt+Shift+T` |
| New Window | Core | `Cmd+N` | `Ctrl+Shift+N` |
| Close Tab *(yields `Cmd+W`/`Ctrl+Shift+W` to Split Panes when active)* | Core | `Cmd+Shift+W` (`Cmd+W` in Core-only) | `Ctrl+Alt+W` (`Ctrl+Shift+W` in Core-only) |
| Next / Previous Tab | Core | `Cmd+]` / `Cmd+[` (`Ctrl+Tab` / `Ctrl+Shift+Tab`) | `Ctrl+Tab` (`Ctrl+PgDn`) / `Ctrl+Shift+Tab` (`Ctrl+PgUp`) |
| Jump to Tab 1–9 / Open Profile 1–9 | Core | `Cmd+1`..`9` / `Cmd+Alt+1`..`9` | `Alt+1`..`9` / `Ctrl+Shift+1`..`9` |
| Preferences | Core | `Cmd+,` | `Ctrl+,` |
| Toggle Always on Top / Quake Visor | Core | `Cmd+Alt+P` / ``Ctrl+` `` | `Ctrl+Alt+P` / ``Ctrl+` `` |
| Font Zoom In / Out / Reset | Core | `Cmd+=` (`Cmd++`) / `Cmd+-` / `Cmd+0` | `Ctrl+=` (`Ctrl+Shift+=`) / `Ctrl+-` (`Ctrl+Shift+-`) / `Ctrl+0` |
| Copy / Paste / Select All | Core | `Cmd+C` / `Cmd+V` / `Cmd+Shift+A` | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Ctrl+Shift+A` |
| Clear Scrollback | Core | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| Scroll Page Up / Down / Bottom | Core | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` | `Shift+PgUp` / `Shift+PgDn` / `Shift+End` |
| Toggle Vi (Copy) Mode / Quick Select Hints | Core | `Cmd+Shift+Space` / `Cmd+Shift+O` | `Ctrl+Shift+Space` / `Ctrl+Shift+O` |
| Quit | Core | `Cmd+Q` | `Ctrl+Shift+Q` |
| Split Right / Split Down | `pawsh.split_panes` | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Toggle Pane Zoom / Close Pane | `pawsh.split_panes` | `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| Focus Next / Prev / Directional Pane | `pawsh.split_panes` | `Cmd+Alt+→/←` / `Ctrl+Shift+Arrows` | `Ctrl+Alt+→/←` / `Ctrl+Shift+Arrows` |
| Resize Pane / Equalize Splits | `pawsh.split_panes` | `Alt+Shift+Arrows` / `Cmd+Alt+=` | `Alt+Shift+Arrows` / `Ctrl+Alt+=` |
| Swap Pane (Next / Directional) / Break to Tab | `pawsh.split_panes` | `Cmd+Alt+S` / `Cmd+Alt+Shift+Arrows` / `Cmd+Alt+Shift+T` | `Ctrl+Alt+S` / `Ctrl+Alt+Shift+Arrows` / `Ctrl+Alt+Shift+T` |
| Command Palette & Quick Connect | `pawsh.command_palette` | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| Toggle Tabs Tree Sidebar / Pin Tab | `pawsh.tabs` | `Cmd+Alt+B` / `Alt+Shift+P` | `Alt+Shift+B` / `Alt+Shift+P` |
| Search Console / Next / Previous Match | `pawsh.search` | `Cmd+F` / `Cmd+G` / `Cmd+Shift+G` | `Ctrl+Shift+F` / `F3` / `Shift+F3` |
| Toggle Shortcuts Cheat Sheet HUD | `pawsh.shortcuts_hud` | `Cmd+/` | `Ctrl+Alt+/` |
| Toggle SSH Sidebar / New Host / Reconnect | `pawsh.ssh` | `Cmd+B` / `Cmd+Shift+H` / `Cmd+Shift+R` | `Ctrl+Shift+B` / `Ctrl+Shift+H` / `Ctrl+Shift+R` |
| Toggle SFTP Drawer (Bound) | `pawsh.sftp` | `Cmd+Shift+E` | `Ctrl+Alt+E` |
| Toggle Broadcast Mode | `pawsh.broadcast` | `Cmd+Shift+B` | `Ctrl+Alt+B` |
| Trigger IntelliSense Suggestions | `pawsh.intellisense` | `Ctrl+Space` | `Ctrl+Space` |
| Toggle Snippets Drawer / Quick Run Snippet | `pawsh.snippets` | `Cmd+Shift+S` / `Cmd+Alt+K` | `Ctrl+Shift+S` / `Ctrl+Alt+K` |
| Open Output Triggers Manager | `pawsh.triggers` | `Cmd+Alt+G` | `Ctrl+Alt+G` |
| Record Asciinema / Open Replay Viewer | `pawsh.recorder` | `Cmd+Alt+R` / `Cmd+Alt+Shift+R` | `Ctrl+Alt+R` / `Ctrl+Alt+Shift+R` |
| Toggle Containers & Kubernetes Sidebar | `pawsh.containers` | `Cmd+Alt+D` | `Ctrl+Alt+D` |
| Open Mosh Quick Connect | `pawsh.mosh` | `Cmd+Alt+M` | `Ctrl+Alt+M` |
| Open Multiplexer Control Panel (`tmux -CC` / Mux) | `pawsh.mux` | `Cmd+Alt+X` | `Ctrl+Alt+X` |
| AI Generate Command / Explain Failed *(opt-in)* | `pawsh.ai` | `Cmd+Alt+I` / `Cmd+Alt+Shift+I` | `Ctrl+Alt+I` / `Ctrl+Alt+Shift+I` |
| Quick Theme Switcher | `pawsh.themes` | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Cycle Backdrop Mode | `pawsh.window_effects` | `Cmd+Alt+U` | `Ctrl+Alt+U` |

---

## Configuration, Logs & Credentials

Human-readable TOML configuration, custom themes, external plugins, and rotating logs live in your OS configuration directory (legacy v0 configs auto-migrate cleanly on first launch, and external edits to `config.toml` and `themes/*.toml` hot-reload live):

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

| Path | Contents |
| :--- | :--- |
| `config.toml` | Core `[terminal]`, `[ui]`, `[window]`, `[workspace]`, `[logging]`, `[update]`, `[keybindings]`, `[plugins]`, and `[plugins.settings."pawsh.*"]`. |
| `workspace.json` | Opt-in multi-window/tab/split-pane session restoration snapshot (never persists passwords or secrets). |
| `themes/<theme-id>.toml` | Custom, duplicated, and imported color themes persisted by `pawsh.themes`. |
| `plugins/external/<plugin>/` | Third-party sandboxed WebAssembly (`.wasm`) or Lua (`.lua`) plugins with `plugin.toml` manifests (hot-reloaded automatically). |
| `logs/` | Non-blocking rotating application logs (open directly from **Preferences → Terminal → Open Logs Folder**). |

**Credentials & Vault Security:** SSH passwords, key passphrases, proxy credentials, and optional AI provider API keys are stored exclusively in the OS-native encrypted vault (**Apple Keychain**, **Windows Hello & Credential Manager**, or **Linux Secret Service**)—never in `config.toml`. When cloud or team sync is enabled via `pawsh.cloud_sync`, vault bundles are encrypted client-side with zero-knowledge **Argon2id + HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305** before leaving your machine.

---

## License

Licensed under the [MIT License](LICENSE).
