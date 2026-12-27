# Pawsh Architecture

Pawsh is a high-performance, cross-platform (macOS, Windows, Linux) GPU terminal emulator and multi-protocol workstation built in **Rust + GPUI Kit 1.1 (GPUI 0.3)** around three foundational invariants:

1. **Strict Microkernel Core + Universal Plugin Platform:** Every non-core capability (all **36 built-in Layer-3 plugins** plus the optional Layer-2 **`wasmi` 2.0 WASM / Lua external plugin runtime**) is cleanly decoupled behind explicit contracts and feature flags. Disabling all plugins—either live at runtime (`Preferences -> Plugins` / `--no-plugins`) or at compile time (`--no-default-features`)—reduces Pawsh to a minimal, opaque native GPU terminal with **zero** plugin overhead and **zero** compile-time coupling to non-core crates. Opt-in plugins (`pawsh.ai`, `enabled_by_default: false`) stay completely dormant with zero background tasks, observers, or network I/O until explicitly enabled.
2. **Zero-Stall Terminal & Desktop Hot Paths:** VTE parsing, PTY/SSH/multi-protocol I/O, inline graphics decoding, in-band ZMODEM/`trzsz` transfer framing, output observer fan-out, and bounded flow-control backpressure run strictly off the GPUI thread (`SessionWorkerHandle`), publishing incremental copy-on-write snapshots (`ArcSwap<TerminalSnapshot>`) to isolated per-pane GPUI entities (`Entity<TerminalPaneView>`). Graphical RDP/VNC sessions similarly isolate framebuffer updates inside `Entity<DesktopPaneView>` backed by packed `254×254` GPU tile atlases (`DesktopTileAtlasCache`), never notifying `PawshWorkbench` on frame updates.
3. **100% Pure-Rust Supply Chain:** Zero OpenSSL, libssh2, CMake, libudev, `libdbus`, FreeRDP, OpenH264, or native C VM (`wasmtime` / `mlua`) dependencies across the entire **48-crate workspace** (mechanically enforced via `deny.toml` / `cargo-deny`)—powered by `russh 0.66` + `ring`, `rustls` + `ring`, modular pure-Rust `ironrdp`, pure-Rust `wasmi` 2.0 & hardened Lua VM, pure-Rust `fluent-bundle` + `unic-langid`, pure-Rust `redb` history storage, pure-Rust Argon2id + HKDF-SHA256 + Ed25519 + AEAD vault cryptography, and direct pure-Rust OS accessibility/platform bridges (AccessKit 0.24, Linux AT-SPI2 D-Bus v1 wire protocol, macOS NSAccessibility/IOKit CTAP2 HID, Windows UIA/Tray/Taskbar/Jump List/Serial).

---

## 1. Strict 5-Layer Acyclic Workspace DAG (48 Crates)

The workspace contains **12 core crates** (`crates/*`, spanning Layers 0, 1, 2, and 4) plus **36 Layer-3 built-in plugin crates** (`plugins/pawsh-plugin-*`), totaling **48 workspace crates**:

```text
Layer 0 (Zero-UI Domain Kernel & Compile-Time i18n Macro — 2 crates)
  ├── crates/pawsh-i18n-macros   [ZERO pawsh-* or UI deps; proc-macro]
  │     Compile-time Fluent (.ftl) catalog parser & validator (`define_catalog!`): verifies
  │     syntax, English key existence, and `$var` placeholder parity at build time, discovers
  │     `locales/<lang>/*.ftl` and optional `locale.toml` native names, embeds via `include_str!`
  └── crates/pawsh-core          ──► pawsh-i18n-macros
        IDs (SessionId, PaneId, TabId, WindowId, PluginId), RgbColor, ColorSpec, WCAG contrast,
        ThemePalette, SurfaceStyle, AppearanceOverrides, 16B Copy CompactCell, CellExtra,
        RowFlags, TerminalRow, TerminalSnapshot, LayoutNode (+ spatial focus/resize/swap/rotate/
        equalize/break ops), InlineImageFormat/InlineImageData/ImagePlacement/VisibleImagePlacement,
        DesktopFramebuffer / DesktopSession / DesktopInputEvent traits, SessionTarget,
        SessionControlEvent, TransportStreams, SessionTransport trait, shared SecretRedactor,
        parameterized template engine (pawsh_core::template), pure-Rust redb HistoryService,
        Fluent .ftl I18nRegistry & data-driven Locale, atomic file helpers, non-blocking
        rotating logging primitives, EnvironmentVisualStyle, RowHighlighter contracts

Layer 1 (Core Runtime, Config & Plugin Contracts — Zero UI — 4 crates)
  ├── crates/pawsh-config         ──► pawsh-core
  │     AppConfig ([terminal], [ui], [window], [workspace], [history], [logging], [update],
  │     [keybindings], [profile_appearances], [plugins]), SidePanelDock (ui.plugin_panel_docks),
  │     schemars Draft 2020-12 JSON Schema (assets/schema/config.schema.json + #:schema header),
  │     non-failing unknown-key detector, ordered config_version migrations (v0 -> v1 -> v2)
  │     with atomic pre-migration backups, atomic broken-config recovery (config.toml.broken-*),
  │     secret-scrubbed Export/Import/Reset settings bundle (.zip), LaunchConfigsFile
  │     (launch_configs.toml) + SHA-256 WorkspaceTrustRegistry (.pawsh/workspace.toml),
  │     WorkspaceStore (workspace.json + closed tabs), KeybindingsConfig + conflict detector,
  │     pure-std mtime+SHA-256 external config/theme hot-reload watcher
  ├── crates/pawsh-plugin-api     ──► pawsh-core, pawsh-config
  │     PawshPlugin trait, PluginManifest, PluginCapabilities, fault-isolated PluginHost,
  │     ActiveHookMask (AtomicU64), CommandRegistry, ServiceRegistry, WorkspaceHub,
  │     TransportProvider, QuickConnectProvider, SnippetProvider, SyncContributor,
  │     TerminalOutputObserver (+ dynamic ObserverInterest), TabOrganizationProvider,
  │     RemoteCommandRunner, SshJumpTunnelProvider, LaunchConfigService, RunbooksSyncProvider,
  │     PanelDockRegistry, InlineRowHighlighterService, LocalVaultKeyProvider,
  │     EnvironmentStylePolicy, ThemeCatalogProvider, ProfileAppearanceProvider,
  │     HostEvent, HostAction (incl. ExecuteGuardedCommand, SetPluginPanelDock)
  ├── crates/pawsh-term           ──► pawsh-core
  │     Modular TerminalEngine (Term::damage() incremental snapshots, soft-wrapped SIMD memchr
  │     search, strided minimap, OSC 8 + auto URL/file hyperlinks, Kitty Keyboard Protocol CSI u
  │     + modifyOtherKeys, VT queries, DEC Mode 2026, DECSET 1016 SGR-Pixel mouse, OSC 9;4/9/99/
  │     777, modular graphics/ for Kitty t=f/t/s + U=1 + animation / Sixel / iTerm2, Vi/Copy
  │     Mode, Quick Select Hints, modular osc133/ tracker & prompt navigation, opt-in UAX #9
  │     bidi), zero-rc-edit shell_integration/ (zsh/bash/fish/pwsh/nu + atomic legacy rc
  │     migration), embedded pawsh terminfo compiler/installer, in-band ZMODEM & trzsz
  │     (transfer/), LocalProfileCatalog, bounded LocalPtyTransport, SessionWorkerHandle,
  │     lock-free ObserverHub, transcript exporters (.txt/.ans/.html), Asciinema v2 (.cast)
  └── crates/pawsh-ssh            ──► pawsh-core   [NEVER depended on by Core!]
        russh 0.66 (ring) async SshTransport, full OpenSSH config sync (Include, ProxyJump,
        ProxyCommand, Match exec/localnetwork/tagged, StrictHostKeyChecking, UserKnownHostsFile,
        HostKeyAlias, ConnectTimeout, RemoteCommand+RequestTTY, +/-/^ algorithm overrides,
        legacy compatibility toggle), X11 cookie validation & ForwardX11Trusted/Timeout,
        ~/.ssh/known_hosts SHA-256 + @cert-authority/@revoked, OS Credential Vault, pure-Rust
        CTAP2 HID FIDO2 (macOS IOKit / Linux hidraw), keychain RFC 6238 TOTP auto-fill, dynamic
        runtime GSSAPI/Kerberos, opt-in SSH remote shell integration (InjectMemory/InstallRemote),
        Key Manager + ssh-copy-id, 6 competitor importers, lock-free multiplexed SFTP 2.0
        (parallel/ETA/resume, folder compare/sync, server-side ops), SCP, -L/-R/-D tunnels

Layer 2 (Reusable GPUI Libraries, UI Facade, External Runtime & Guest SDK — 5 crates)
  ├── Layer 2a: crates/pawsh-motion         ──► gpui-kit, serde   [ZERO pawsh-* deps]
  │     Pure easing curves & cubic-bezier solver, analytic velocity-preserving springs,
  │     MotionTokens, MotionSettings (Ultra/Balanced/LowEnd/Minimal/Off), global MotionPolicy,
  │     OS reduced-motion detection, PrepaintMotionElement, HoverMotionElement,
  │     MotionValueElement, PresenceController, PageTransitionController, sub-pixel smooth scroll
  ├── Layer 2b: crates/pawsh-components     ──► gpui-kit, pawsh-motion [ZERO pawsh-* domain deps]
  │     Standalone GPUI Kit 1.1 (`gpui-component`) component kit: buttons, switches, checkboxes,
  │     segmented controls, keyboard/ARIA sliders, TextEditState inputs, cards/badges/toasts,
  │     modals/popovers/drawers, linear-light dual-scale vibrant acrylic blur, and WCAG 2.1
  │     SC 1.4.11 (>= 3.0:1) / High-Contrast (>= 4.5:1) focus-ring resolver (a11y.rs)
  ├── Layer 2c: crates/pawsh-ui             ──► pawsh-core, pawsh-config, pawsh-plugin-api,
  │                                             pawsh-motion, pawsh-components, gpui-kit
  │     ResolvedTheme (O(1) [Hsla; 256] LUT + precomputed ComponentTheme), GlassTokens,
  │     PawshAssets + embedded SVG icons, window_chrome (app_id: "pawsh", frameless CSD),
  │     OS system accent & high-contrast watchers, shared appearance_editor/ live preview,
  │     UiPlugin & UiExtensionRegistry (w/ PanelDockRegistry Left/Right docking), HostActionSink,
  │     and pure-Rust Accessibility Stack (a11y/: A11yTree, FocusTrapManager, TerminalA11yAdapter,
  │     AccessKit 0.24 AccessKitBridge, Linux AT-SPI2 D-Bus v1, macOS NSAccessibility, Win UIA)
  ├── Layer 2d: crates/pawsh-plugin-runtime ──► pawsh-core, pawsh-plugin-api [ZERO UI deps]
  │     Pure-Rust sandboxed external third-party plugin runtime loading <config>/plugins/external/
  │     via wasmi 2.0.6 (full WebAssembly 2.0 spec, fuel metering, StoreLimits, WIT + linear-
  │     memory ABI v2) & modular hardened Lua VM, manifest api_version/min_pawsh_version checks,
  │     optional Ed25519 manifest-bound signatures, 13 explicit live-toggleable capabilities
  │     (incl. HTTPS SSRF-guarded NETWORK_IO, symlink-jailed FILESYSTEM_READ, env-isolation-safe
  │     TERMINAL_WRITE, declarative UI), hot-reload watcher, and Plugin Browser installer
  └── Layer 2e: crates/pawsh-plugin-sdk     ──► serde, serde_json   [ZERO pawsh-* or UI deps]
        #![no_std] Rust guest SDK + formal WIT contract (wit/pawsh-plugin.wit) for authoring
        wasm32-unknown-unknown Pawsh external plugins with native unit-test stubs

Layer 3 (Independently Toggleable Built-in Plugins — 36 crates, Zero Cross-Plugin Coupling)
  ├── Connections, Remote Desktop & File Transfer (11):
  │     pawsh-plugin-ssh, pawsh-plugin-sftp, pawsh-plugin-scp, pawsh-plugin-ssh-tunnels,
  │     pawsh-plugin-rdp, pawsh-plugin-vnc, pawsh-plugin-serial, pawsh-plugin-containers,
  │     pawsh-plugin-mosh, pawsh-plugin-telnet, pawsh-plugin-mux
  ├── Workspace, Layout & Navigation (5):
  │     pawsh-plugin-split-panes, pawsh-plugin-command-palette, pawsh-plugin-tabs,
  │     pawsh-plugin-shortcuts-hud, pawsh-plugin-quick-launch
  ├── Productivity, Automation, History & Sync (13):
  │     pawsh-plugin-snippets, pawsh-plugin-runbooks, pawsh-plugin-history,
  │     pawsh-plugin-triggers, pawsh-plugin-recorder, pawsh-plugin-search,
  │     pawsh-plugin-broadcast, pawsh-plugin-command-blocks, pawsh-plugin-intellisense,
  │     pawsh-plugin-telemetry, pawsh-plugin-notifications, pawsh-plugin-cloud-sync,
  │     pawsh-plugin-ai [enabled_by_default: false]
  └── Appearance, Safety & Polish (7):
        pawsh-plugin-themes, pawsh-plugin-window-effects, pawsh-plugin-env-isolation,
        pawsh-plugin-highlighter, pawsh-plugin-minimap, pawsh-plugin-motion,
        pawsh-plugin-status-bar

Layer 4 (Thin Composition Root & Core Application Shell — 1 crate)
  └── crates/pawsh-app            ──► pawsh-core, pawsh-config, pawsh-term, pawsh-plugin-api,
                                      pawsh-motion, pawsh-components, pawsh-ui
                                      [+ optional `external-plugins` -> pawsh-plugin-runtime
                                       + 36 optional feature-gated plugins in bootstrap.rs ONLY]
```

### Workspace Crate Summary (12 Core + 36 Plugins = 48 Crates)

| Layer | Crates (`Count`) | Compile-Time Invariant |
| :--- | :--- | :--- |
| **Layer 0** | `pawsh-i18n-macros`, `pawsh-core` (2) | Zero UI, zero GPUI, zero plugin or transport implementation deps (`pawsh-i18n-macros` has zero `pawsh-*` deps). |
| **Layer 1** | `pawsh-config`, `pawsh-plugin-api`, `pawsh-term`, `pawsh-ssh` (4) | Zero `gpui-kit` / `gpui` deps; `pawsh-ssh` is never depended on by Core. |
| **Layer 2** | `pawsh-motion`, `pawsh-components`, `pawsh-ui`, `pawsh-plugin-runtime`, `pawsh-plugin-sdk` (5) | `pawsh-motion` and `pawsh-plugin-sdk` have zero `pawsh-*` deps; `pawsh-components` depends only on `pawsh-motion`; `pawsh-plugin-runtime` has zero UI deps. |
| **Layer 3** | `plugins/pawsh-plugin-*` (36) | Zero cross-plugin dependencies; peer integration happens solely through `ServiceRegistry`, `HostEvent`, and `HostAction`. |
| **Layer 4** | `crates/pawsh-app` (1) | Thin composition root; `--no-default-features` excludes all 36 built-in plugins, `pawsh-ssh`, and `pawsh-plugin-runtime`. |

> **Compile-Time Isolation Proofs:**
> - `cargo tree -p pawsh-i18n-macros`, `cargo tree -p pawsh-motion`, and `cargo tree -p pawsh-plugin-sdk` have **zero** `pawsh-*` dependencies.
> - `cargo tree -p pawsh-components` depends only on `pawsh-motion` among workspace crates.
> - `cargo tree -p pawsh-config` and `cargo tree -p pawsh-plugin-runtime` have **zero** `gpui-kit` / `gpui` dependencies.
> - `cargo tree -p pawsh-app --no-default-features` contains **zero** references to `pawsh-ssh`, `russh`, `pawsh-plugin-runtime`, or any `pawsh-plugin-*` crate.

---

## 2. Core vs. Built-in Plugins & External Runtime Boundary

### Core Baseline (Active Even When 100% of Plugins Are Disabled)

When all plugins are disabled (`Preferences -> Plugins -> Disable All`, `--no-plugins` / `--safe-mode`, or `--no-default-features`), Pawsh behaves as a lean, high-speed native GPU terminal:

- **Local PTY Shell, Shell Integration & Modern Protocols:** `LocalPtyTransport` (`portable-pty`) with automatic zero-rc-edit shell integration (`zsh`, `bash`, `fish`, `pwsh`, `nushell`), embedded `pawsh` terminfo, VT100/xterm-256color/TrueColor, IME composition, macOS Option-as-Alt & non-US layout priority, alternate screen, bracketed paste, SGR & SGR-Pixel (`1016`) mouse reporting, OSC 8 + auto URL/file hyperlinks, Kitty Keyboard Protocol (`CSI u`) + `modifyOtherKeys`, VT queries, DEC Mode 2026 synchronized output, OSC 9;4 progress, OSC 9/99/777 notifications, Kitty (`t=f`/`t=t`/`t=s`, `U=1`, animations) / Sixel / iTerm2 inline graphics, in-band ZMODEM & `trzsz` file transfers, opt-in experimental Bidi, and configurable scrollback (with opt-in keychain-encrypted scrollback persistence).
- **Command History, Prompt Actions & Two-Tier GPU Rendering:** Pure-Rust `redb` command history (`HistoryService`) with fish-style inline ghost text and `Ctrl+R` search, OSC 133 prompt navigation & last-command/output actions, `Entity<TerminalPaneView>` + `TerminalCanvas` (Tier 1 ASCII direct atlas + Tier 2 shaped CJK/Emoji/Nerd Font/ligature runs + vector box-drawing glyphs + `RenderImage` graphics compositing), per-profile appearance overrides, WCAG minimum contrast, Visual Bell, Vi/Copy Mode, Quick Select Hints, multi-line paste guard, and font zoom.
- **Workspaces, IPC, Config Safety, Updater & Accessibility:** Minimal `38px` native frameless titlebar, core tab strip, opt-in `workspace.json` restore & Reopen Closed Tab, Named Launch Configs & SHA-256 `.pawsh/workspace.toml` Workspace Trust, cross-window live tab tear-off/merge, Quake visor / Always-on-Top / System Tray / Audio Bell, authenticated local IPC server (`pawsh cli` & opt-in `pawsh mcp`), `config.toml` atomic recovery + unknown-key banner + `v0→v1→v2` migrations + Export/Import/Reset settings, SHA-256 auto-updater with post-update health-check rollback, and AccessKit 0.24 + native OS accessibility bridges.
- **Core Preferences Modal:** Centered responsive Preferences modal hosting built-in **`Terminal`**, **`Keybindings`**, **`Workspace & Window`** (including **Panel Positions** Left/Right docking and **MCP Server**), **`Plugins`** (live toggles, Enable/Disable All, External Plugin Browser & Permission Approval), and **`About`** (version, Export/Import/Reset settings, release notes, auto-updater & package-manager guidance).

### Built-in Optional Plugins (`plugins/pawsh-plugin-*`, 36 Crates)

| Plugin Crate | Plugin ID | Cargo Feature | Default | Key Capabilities & Contracts |
| :--- | :--- | :--- | :---: | :--- |
| `pawsh-plugin-ssh` | `pawsh.ssh` | `plugin-ssh` | ON | Pure-Rust `russh` SSH transport, full OpenSSH config + `Match exec`/`localnetwork`/`tagged`, per-host Legacy toggle, X11 cookie validation, FIDO2 CTAP2 HID, keychain TOTP auto-fill, dynamic GSSAPI/Kerberos, SSH remote shell integration (`InjectMemory`/`InstallRemote`), live RTT latency badges, nested host folders, Key Manager, 6 importers, `RemoteCommandRunner`, `SshJumpTunnelProvider`. |
| `pawsh-plugin-sftp` | `pawsh.sftp` | `plugin-sftp` | ON | Lock-free multiplexed SFTP 2.0 dual-pane browser (drawer/tab/window), parallel transfers (`1–8`) with speed/ETA & auto-resume, Folder Compare & 1-way/2-way Sync with Dry-Run Preview, server-side `tar.gz`/`zip`/symlink/`chown`/`copy-data`, Follow CWD, remote edit, semantic icons, and Transfer History. |
| `pawsh-plugin-scp` | `pawsh.scp` | `plugin-scp` | ON | Drag-and-drop recursive file/folder uploads onto SSH panes backed by pipelined SFTP. |
| `pawsh-plugin-ssh-tunnels` | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | ON | Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) port-forwarding manager plus Quick DB Port Forward templates (PostgreSQL, MySQL, Redis, MongoDB, Custom) via `SshJumpTunnelProvider`. |
| `pawsh-plugin-rdp` | `pawsh.rdp` | `plugin-rdp` | ON | Pure-Rust IronRDP remote desktop (`rdp://`) rendered in `DesktopPaneView`, `rdpdr` fd-pinned sandboxed drive redirection, `rdpsnd` local PCM audio + mute, pure-Rust `rustls` RD Gateway, dynamic multi-monitor (`MS-RDPEDISP`), clipboard sync, and Connect via SSH Host. |
| `pawsh-plugin-vnc` | `pawsh.vnc` | `plugin-vnc` | ON | Pure-Rust RFB remote desktop (`vnc://`) rendered in `DesktopPaneView`, TLS VeNCrypt priority, timed cleartext-auth confirmation guard, Apple ARD (type 30), UltraVNC MS-Logon II (type 113), and Connect via SSH Host. |
| `pawsh-plugin-serial` | `pawsh.serial` | `plugin-serial` | ON | Pure-Rust `COM` / `/dev/tty*` serial transport (`serial://`), port discovery, baud/parity/flow, live DTR/RTS, Hex+ASCII view, and pure-Rust XMODEM / XMODEM-1K / YMODEM send/receive transfers. |
| `pawsh-plugin-containers` | `pawsh.containers` | `plugin-containers` | ON | Docker (`docker://`), Podman (`podman://`), nerdctl, and Kubernetes (`k8s://`) local & remote SSH discovery, interactive `exec`, streaming `logs`, Start/Stop/Restart/Remove lifecycle, searchable JSON Inspect, on-demand Live Stats, and managed `kubectl port-forward`. |
| `pawsh-plugin-mosh` | `pawsh.mosh` | `plugin-mosh` | ON | Mosh (`mosh://`) UDP roaming transport wrapper, Windows WSL fallback & local predictive echo engine. |
| `pawsh-plugin-telnet` | `pawsh.telnet` | `plugin-telnet` | ON | Pure-Rust RFC 854 Telnet (`telnet://`, IAC/NAWS/TTYPE) & Raw TCP (`tcp://`) transports, Local Echo & Hex view. |
| `pawsh-plugin-mux` | `pawsh.mux` | `plugin-mux` | ON | Streaming `tmux -CC` control-mode layout adapter (`tmux-cc://`) & headless persistent `pawsh-mux-server` client/server engine (`mux://`). |
| `pawsh-plugin-split-panes` | `pawsh.split_panes` | `plugin-split-panes` | ON | Recursive binary splits, drag dividers, directional focus/resize/swap, clockwise/counter-clockwise pane rotation, equalize, break-to-tab, zoom & `PromoteSplitsToTabs` on disable. |
| `pawsh-plugin-command-palette` | `pawsh.command_palette` | `plugin-command-palette` | ON | `560px` fuzzy Command Palette searching active commands, Named Launch Configs (`LaunchConfigService`), all `QuickConnectProvider`s & `SnippetProvider`. |
| `pawsh-plugin-tabs` | `pawsh.tabs` | `plugin-tabs` | ON | Colored collapsible tab groups, pinned tabs, FLIP spring drag-and-drop, context menus, watermarks, unread hints, dockable tab-tree sidebar & `TabOrganizationProvider`. |
| `pawsh-plugin-shortcuts-hud` | `pawsh.shortcuts_hud` | `plugin-shortcuts-hud` | ON | Modifier-hold / toggleable frosted Shortcuts Cheat Sheet overlay reflecting active bindings and `[keybindings]` overrides. |
| `pawsh-plugin-quick-launch` | `pawsh.quick_launch` | `plugin-quick-launch` | ON | Cross-platform OS taskbar & dock right-click quick-launch history & Named Launch Configs (Windows `ICustomDestinationList` Jump Lists, macOS Dock Menu, Linux XDG `.desktop` quicklists) & `--open-history`. |
| `pawsh-plugin-snippets` | `pawsh.snippets` | `plugin-snippets` | ON | Snippets 2.0: YAML/JSON import/export, `pawsh_core::template` choice/prompt variables, Insert/Execute/Broadcast, guarded SSH Host-Group execution + Summary Panel, `SnippetProvider` & `SyncContributor`. |
| `pawsh-plugin-runbooks` | `pawsh.runbooks` | `plugin-runbooks` | ON | Interactive Workflows & Runbooks drawer (`⌘⌥J`/`Ctrl+Alt+J`) with lossless Markdown (`.md`) & Warp YAML import/export, live parameterized previews, safe Insert, guarded `ExecuteGuardedCommand` step execution, and `RunbooksSyncProvider`. |
| `pawsh-plugin-history` | `pawsh.history` | `plugin-history` | ON | Local & Remote History side panel (`⌘⌥H`/`Ctrl+Alt+H`) backed by `HistoryService`: Local/Remote/Host/CWD/Failed & date filters, fuzzy search, safe Insert, guarded Run, Left/Right docking, and bounded redacted SSH history import. |
| `pawsh-plugin-triggers` | `pawsh.triggers` | `plugin-triggers` | ON | Triggers 2.0: lock-free Aho-Corasick + `RegexSet` `TerminalOutputObserver`, confirmation-gated direct-argv scripts, keychain webhooks, WCAG-AAA inline row highlighting (`InlineRowHighlighterService`), Captured Output drawer, and `SyncContributor`. |
| `pawsh-plugin-recorder` | `pawsh.recorder` | `plugin-recorder` | ON | `.txt`/`.ans`/`.html` transcript export, per-host streaming auto-log with `SecretRedactor` scrubbing, Asciinema v2 `.cast` recording/replay, `SessionExporter` & `TerminalOutputObserver`. |
| `pawsh-plugin-search` | `pawsh.search` | `plugin-search` | ON | Soft-wrapped incremental SIMD scrollback search overlay with multi-row viewport match highlights, regex & whole-word matching. |
| `pawsh-plugin-broadcast` | `pawsh.broadcast` | `plugin-broadcast` | ON | Cross-tab, cross-window multi-pane command broadcast input bar via `WorkspaceHub`. |
| `pawsh-plugin-command-blocks` | `pawsh.command_blocks` | `plugin-command-blocks` | ON | OSC 133 command block gutters, exit codes, duration, collapse/expand, guarded Rerun button & optional AI Explain & Fix hook. |
| `pawsh-plugin-intellisense` | `pawsh.intellisense` | `plugin-intellisense` | ON | Async completion worker combining native Rust specs, bounded external Fig/withfig JSON specs + SHA-256 Community Spec Pack, `HistoryService`, local CWD, and remote SSH paths via `RemoteCommandRunner`. |
| `pawsh-plugin-telemetry` | `pawsh.telemetry` | `plugin-telemetry` | ON | Local & SSH real-time CPU, memory, network RX/TX, load & uptime bar (Top/Bottom/Status Bar). |
| `pawsh-plugin-notifications` | `pawsh.notifications` | `plugin-notifications` | ON | Notifications 2.0: long-command completion, OSC 9/99/777 alerts, zero-idle-wakeup Silence & Background Activity alerts, and keychain-backed ntfy/Webhook/Slack/Telegram remote push channels. |
| `pawsh-plugin-cloud-sync` | `pawsh.cloud_sync` | `plugin-cloud-sync` | ON | Cloud Sync 2.0: Argon2id+HKDF+AEAD Vault v2 (Gist, WebDAV, S3, folder), 5 toggleable encrypted scopes, opt-in debounced auto-sync, `LocalVaultKeyProvider`, and Ed25519-signed Team Vaults with role enforcement, revocation & Audit Trail. |
| `pawsh-plugin-ai` | `pawsh.ai` | `plugin-ai` | **OFF** | Opt-in BYOK AI Assistant 2.0: 5-provider SSE streaming + `<think>`, Vault-encrypted multi-turn Chat + 5 redacted context chips, limits/Model Picker/`Retry-After`/cost tracking, approval-gated Agent mode, pure-Rust stdio/HTTP MCP client, never auto-executes. |
| `pawsh-plugin-themes` | `pawsh.themes` | `plugin-themes` | ON | 14 curated built-in themes (10 Light/Dark + 4 WCAG AAA High-Contrast with OS HC auto-follow), 5 community importers, live `themes/*.toml`, Quick Switcher, 32-slot Color Studio & `ThemeCatalogProvider`. |
| `pawsh-plugin-window-effects` | `pawsh.window_effects` | `plugin-window-effects` | ON | Acrylic/Vibrancy/Transparent/Opaque backdrop modes, custom wallpapers, GPU shader presets (`Subtle CRT`, `Soft Bloom`, `Cursor Trail`) & `VisualEffectsProvider`. |
| `pawsh-plugin-env-isolation` | `pawsh.env_isolation` | `plugin-env-isolation` | ON | Titlebar washes, borders, watermarks, badges, auto-theme & subtle tint, `EnvironmentStylePolicy` & `ON_COMMAND_INTERCEPT` dangerous-command guard for `PROD`/`STAGING`/`DEV`/`TESTING`/`SANDBOX`. |
| `pawsh-plugin-highlighter` | `pawsh.highlighter` | `plugin-highlighter` | ON | Dual Aho-Corasick + `RegexSet` output highlighting with 4 curated presets and lock-free hot-swap (`RowHighlighter`). |
| `pawsh-plugin-minimap` | `pawsh.minimap` | `plugin-minimap` | ON | GPU-painted strided scrollback minimap with live search match & OSC 133 prompt tick markers. |
| `pawsh-plugin-motion` | `pawsh.motion` | `plugin-motion` | ON | Motion preferences (`Ultra`/`Balanced`/`Low-End PC`/`Minimal`/`Off`), OS `reduce_motion`, smooth scroll toggle, `--reduce-motion` & `--motion-preset` flags. |
| `pawsh-plugin-status-bar` | `pawsh.status_bar` | `plugin-status-bar` | ON | Quiet `26px` bottom workspace status bar hosting session status, OSC 9;4 progress bar, SSH latency & notification badges, grid dimensions, zoom chip & plugin segments. |

---

## 3. High-Performance Terminal, Remote Desktop, Observer & Accessibility Pipeline

```text
Terminal Transports (LocalPty / Ssh / Serial / Containers / Mosh / Telnet / Mux)
  │  64 KiB BytesMut slab reader -> bounded mpsc::channel<Bytes>(64) (<= 4 MiB backpressure)
  ▼
Background Tokio Worker (`SessionWorkerHandle`, pawsh-term/src/worker.rs)
  ├── Independent FIFO writer/resize pump + in-band ZMODEM/trzsz detector (`transfer/`)
  ├── Adaptive burst coalescing (<= 256 KiB / 1.5 ms; 0 µs on single-keystroke echoes)
  ├── `TerminalEngine`: Term::damage() -> 16B CompactCell + Arc<TerminalRow> reuse,
  │     OSC 133 / OSC 7 / OSC 8 / OSC 9;4 / Kitty graphics / soft-wrapped SIMD search / Bidi
  ├── Off-UI `ObserverHub` -> `TerminalOutputObserverRegistry` (dynamic `ObserverInterest` mask)
  ├── Lock-free `ArcSwap<TerminalSnapshot>` + `AtomicU32` mode mirrors (0-lock input encode)
  └── Visibility-gated `dirty_gate` -> wakes ONLY target `Entity<TerminalPaneView>`

Graphical Transports (RDP via pure-Rust IronRDP / VNC via pure-Rust RFB)
  │  Off-UI protocol worker -> `DesktopFramebuffer` dirty rects
  └── Visibility-gated wakeup -> ONLY target `Entity<DesktopPaneView>` (`254×254` tile atlas)

UI & Accessibility Layer (`pawsh-app` + `pawsh-ui`)
  ├── Isolated `Entity<TerminalPaneView>` (Tier 1 ASCII + Vector + Tier 2 Shaped + `RenderImage`)
  ├── Isolated `Entity<DesktopPaneView>` (packed `DesktopTileAtlasCache` + cursor cache + toolbar)
  └── Accessibility (`pawsh_ui::a11y`):
        GPUI live AccessKit 0.24 tree (`Role::Terminal` + synthetic `Role::TextRun`)
        + `A11yController` (`FocusTrapManager`, `TerminalA11yAdapter`, `AccessKitBridge`)
        + `PlatformA11yBridge` (Linux AT-SPI2 D-Bus v1 / macOS NSAccessibility / Windows UIA)

Authenticated Local IPC (`crates/pawsh-app/src/ipc/`)
  `pawsh cli <subcommand>` / `pawsh mcp` ──(0600 Unix socket / Named Pipe + 256-bit token)──► `IpcServer`
```

---

## 4. Key 2.0 Subsystems

### Configurable Left/Right Side-Panel Docking (`PanelDockRegistry`)

All collapsible sidebars and drawers (`pawsh.ssh`, `pawsh.containers`, `pawsh.tabs`, `pawsh.history`, `pawsh.runbooks`, `pawsh.snippets`, `pawsh.sftp`, `pawsh.ai`, and future side-panel plugins) participate in unified horizontal docking without cross-plugin dependencies:

- `PanelDockRegistry` (`pawsh-plugin-api`) stores lock-free (`ArcSwap`) per-plugin `SidePanelDock` (`Left` / `Right`) overrides synced with `ui.plugin_panel_docks` in `config.toml`.
- `UiExtensionRegistry::render_docked_side_panels` resolves each active plugin's default or overridden edge, while `side_panel_frame.rs` wraps panels with edge-aware borders, header Left/Right toggle buttons (`HostAction::TogglePluginPanelDock`), and accurate acrylic blur/drag-hit exclusion regions.
- Users can toggle any panel's dock position directly from its header, via Command Palette actions, or in **Preferences → Workspace & Window → Panel Positions**.

### External Plugin Runtime (`wasmi` 2.0 + Hardened Lua VM + `pawsh-plugin-sdk`)

Compiled optionally behind `pawsh-app`'s `external-plugins` feature (excluded under `--no-default-features`):

- **WASM Engine (`crates/pawsh-plugin-runtime/src/wasm_vm/`):** Pure-Rust **`wasmi` 2.0.6** with `Config::consume_fuel(true)`, `CompilationMode::Eager`, and `StoreLimitsBuilder` (memory page caps up to 4 MiB, table caps, call-depth caps), supporting full WebAssembly 2.0 compiled from Rust (`pawsh-plugin-sdk`), TinyGo, Zig, or C/Clang against the stable linear-memory & WIT ABI v2 (`crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit`).
- **Lua Engine (`crates/pawsh-plugin-runtime/src/lua_vm/`):** Modular 100% safe pure-Rust Lua interpreter (`lexer`, `parser`, `eval`, `builtins`, `mod`) with exact instruction fuel metering, table/string caps, and zero `os`/`io`/`package`/`debug` escape hatches.
- **Capabilities, Signing & Browser:** Enforces `api_version = 2`, `min_pawsh_version`, optional Ed25519 manifest-bound signatures, and 13 explicit user-approved live-toggleable capabilities (8 primary: `TERMINAL_READ`, env-isolation-safe `TERMINAL_WRITE`, `SESSION_EVENTS`, native GPUI `DECLARATIVE_UI`, `STATUS_BAR`, `COMMAND_PALETTE`, HTTPS SSRF-guarded `NETWORK_IO`, symlink-jailed `FILESYSTEM_READ`, plus 5 UI/extension capabilities: `KEYBINDINGS`, `ROW_HIGHLIGHTER`, `QUICK_CONNECT`, `SETTINGS_UI`, `OVERLAY_UI`), managed via the in-app **Plugin Browser** and **Permission Approval Modal**. See [`docs/plugin-dev-guide.md`](plugin-dev-guide.md).

### Fluent (`.ftl`) Internationalization & Data-Driven `Locale`

Pawsh uses Project Fluent (`.ftl`) translation bundles powered by pure-Rust `fluent-bundle` + `unic-langid` paired with a 2-byte `Copy` data-driven BCP-47 `Locale` identifier and lock-free `I18nRegistry` in `pawsh-core`:

- `crates/pawsh-i18n-macros` (`define_catalog!`) validates `.ftl` syntax, English key existence, and `$variable` placeholder parity at compile time, embeds discovered `locales/<lang>/*.ftl` and optional `locale.toml` native endonyms, and registers them cleanly via `pawsh_core::concat_bundles!`.
- Runtime locale packs (`I18nRegistry::load_locales_from_dir`) enforce bounded reads and symlink rejection, resolve dynamic BCP-47 fallback chains (`zh-HK → zh → en`), and apply switches live across all open windows, modals, menus, accessibility labels, and plugin drawers without restart. See [`docs/translating.md`](translating.md).

### `PawshWorkbench` Substate Architecture & `< 1,500`-Line Modularity

Across both core crates (`pawsh-term`, `pawsh-ssh`, `pawsh-app`) and large built-in plugins (`pawsh.sftp`, `pawsh.cloud_sync`, `pawsh.ssh`, `pawsh.intellisense`), monolithic modules have been decomposed into focused submodules strictly under **1,500 lines**, and `PawshWorkbench`'s runtime state is split into `CoreState` plus 5 cohesive substates (`crates/pawsh-app/src/workbench/substates.rs`):

- **`SessionsState`**: Live terminal/desktop pane views, `SessionManager`, worker maps, prompt/command-line tracking, file transfers, row highlighters, and output observers.
- **`LayoutState`**: Window focus/IME state, window geometry, tab/split drag state, and `PanelDockRegistry` side-panel layout coordination.
- **`ChromeState`**: Resolved theme, motion policy, OS appearance signals, cached i18n, Quake visor & system tray controllers, banners, toasts, and cached render summaries.
- **`OverlayState`**: Active modals, popovers, editors, motion presence controllers, `SearchOverlayStore`, and `A11yController`.
- **`ServicesState`**: `PluginHost`, `UiExtensionRegistry`, `HistoryService`, launch-config/updater/logging services, cross-window sync cursors, and background tasks/watchers.

Key `crates/pawsh-app` modules:

- `crates/pawsh-app/src/main.rs`: Thin GPUI bootstrap, headless `pawsh cli` / `pawsh mcp` dispatch, single-instance IPC forwarding, and window launch.
- `crates/pawsh-app/src/bootstrap.rs`: Feature-gated composition root wiring all **36** optional built-in plugins (`plugin-*`), the optional `ExternalPluginHost` (`external-plugins`), and local IPC server startup.
- `crates/pawsh-app/src/terminal_pane/`: Isolated `TerminalPaneView` (`mod.rs`, `canvas.rs`, `prep.rs`, `font_plan.rs`, `input.rs`, `mouse.rs`, `scroll.rs`, `hyperlinks.rs`, `modes.rs`, `modal_input.rs`, `paste_guard.rs`, `prompt_ticks.rs`, `visual_bell.rs`, `vector_glyphs.rs`, `effects.rs`, `graphics.rs`).
- `crates/pawsh-app/src/desktop_pane/`: Isolated `DesktopPaneView` (`mod.rs`, `tiles.rs`, `input.rs`, `toolbar.rs`) for GPU-rendered RDP/VNC sessions.
- `crates/pawsh-app/src/core_settings/`: Centered floating Preferences modal (`mod.rs`, `terminal_tab/`, `search/`, `keybindings_tab.rs`, `workspace_tab.rs`, `plugins_tab.rs`, `about_tab.rs`, `plugin_browser.rs`, `plugin_permission_modal.rs`, `panel_positions_section.rs`, `settings_bundle_ui.rs`, `shell_integration_section.rs`, `terminal_emulation_section.rs`, `history_section.rs`, `profile_editor.rs`).
- `crates/pawsh-app/src/workbench/`: Lean `PawshWorkbench` (`mod.rs`, `substates.rs`, `state.rs`, `appearance.rs`, `window_ops.rs`) decomposed across session/tab/window management (`sessions.rs`, `session_events.rs`, `tab_transfer.rs`, `workspace_persistence.rs`, `scrollback_persistence.rs`, `workspace_folders.rs`, `pane_appearance.rs`, `window_modes/`, `quake_hotkey.rs`, `backdrop_blur.rs`, `window_drag.rs`), chrome/docking/a11y (`render.rs`, `titlebar.rs`, `side_panel_frame.rs`, `plugin_window.rs`, `local_profiles_popover.rs`, `a11y.rs`), safety modals & banners (`close_confirm.rs`, `command_guard.rs`, `mcp_approval.rs`, `transfer_modal.rs`, `config_recovery_banner.rs`, `unknown_keys_banner.rs`, `update_rollback_banner.rs`, `settings_bundle.rs`), and controllers (`actions/`, `input.rs`, `ipc_handler.rs`, `observer_bridge.rs`, `history_controller.rs`, `history_overlay.rs`, `launch_configs.rs`, `launch_configs_modal.rs`, `launch_configs_service.rs`, `external_plugins.rs`, `external_ui.rs`, `config_sync.rs`, `services.rs`).
- `crates/pawsh-app/src/updater/`: GitHub Releases SHA-256 updater (`github.rs`, `health.rs` post-update rollback state machine, `linux.rs` AppImage/`tar.gz` atomic swap & package-manager guidance, `platform.rs`).

### Verification, Supply-Chain & CI Architecture

Every pull request is verified across 6 platform targets (`linux`/`macos`/`windows` × `x86_64`/`arm64`) plus dedicated governance checks:

- **Formatting & Lints:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings` (workspace `unwrap_used = "deny"` and `undocumented_unsafe_blocks = "deny"`).
- **Tests, Properties & Coverage:** `cargo nextest run` (full + `--no-default-features`), `cargo test --doc`, dev-only `proptest` suites, and `cargo-llvm-cov` workspace coverage floor (`35.0%`).
- **Supply Chain & Fuzzing:** `cargo-deny` (`deny.toml` banning OpenSSL/libssh2/libdbus/OpenH264/wildcards/non-crates.io sources), weekly `.github/dependabot.yml`, and standalone `fuzz/` workspace with 8 nightly libFuzzer targets + stable corpus replay smoke tests.
- **Performance, i18n & Docs Consistency:** Criterion hot-path benchmark regression guard (`scripts/check-bench-regression.py`, `>10%` threshold), Fluent `.ftl` key/placeholder verifier (`scripts/check-i18n-keys.py`), and `scripts/check-docs-counts.py` verifying crate/plugin counts and plugin coverage across `README.md`, `README_CN.md`, and `docs/architecture.md`.

For plugin authoring see [`docs/plugin-api.md`](plugin-api.md) (built-in) and [`docs/plugin-dev-guide.md`](plugin-dev-guide.md) (external WASM/Lua). For upgrading from 1.x see [`docs/migration-2.0.md`](migration-2.0.md). For benchmark numbers see [`docs/benchmarks.md`](benchmarks.md).
