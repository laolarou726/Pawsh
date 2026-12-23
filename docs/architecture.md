# Pawsh Architecture

Pawsh is a high-performance, cross-platform (macOS, Windows, Linux) GPU terminal emulator and multi-protocol workstation built in **Rust + GPUI Kit 1.1 (GPUI 0.3)** around three foundational invariants:

1. **Strict Microkernel Core + Universal Plugin Platform:** Every non-core capability (all **32 built-in Layer-3 plugins** plus the optional Layer-2 **WASM / Lua external plugin runtime**) is cleanly decoupled behind explicit contracts and feature flags. Disabling all plugins—either live at runtime (`Preferences -> Plugins` / `--no-plugins`) or at compile time (`--no-default-features`)—reduces Pawsh to a minimal, opaque native GPU terminal with **zero** plugin overhead and **zero** compile-time coupling to non-core crates. Opt-in plugins (`pawsh.ai`, `enabled_by_default: false`) stay completely dormant with zero background tasks, observers, or network I/O until explicitly enabled.
2. **Zero-Stall Terminal Hot Path:** VTE parsing, PTY/SSH/multi-protocol I/O, inline graphics decoding, output observer fan-out, and bounded flow-control backpressure run strictly off the GPUI thread (`SessionWorkerHandle`), publishing incremental copy-on-write snapshots (`ArcSwap<TerminalSnapshot>`) to isolated per-pane GPUI entities (`Entity<TerminalPaneView>`) painted via a two-tier GPU renderer (zero-shaping Tier 1 ASCII direct glyph atlas + cached Tier 2 CJK/emoji/icon/ligature shaper + cell-aligned vector geometry + bounded `RenderImage` inline graphics compositing).
3. **100% Pure-Rust Supply Chain:** Zero OpenSSL, libssh2, CMake, libudev, or native C VM (`wasmtime` / `mlua`) dependencies across the entire **42-crate workspace**—powered by `russh 0.66` + `ring`, `rustls` + `ring`, self-contained pure-Rust PNG/Sixel/Kitty/iTerm2 decoders, pure-Rust fuel-metered WASM 1.0 MVP & Lua VMs, pure-Rust Argon2id + HKDF-SHA256 + AEAD vault cryptography, and direct pure-Rust OS FFI bridges (Win32 UIA/Tray/Taskbar/Jump List/Serial, macOS NSAccessibility/Dock, Linux AT-SPI/XDG).

---

## 1. Strict 5-Layer Acyclic Workspace DAG (42 Crates)

The workspace contains **10 `crates/*` crates** (Layers 0, 1, 2, and 4) plus **32 Layer-3 built-in plugin crates** (`plugins/pawsh-plugin-*`):

```text
Layer 0 (Zero-UI Domain Kernel — 1 crate)
  └── crates/pawsh-core
        IDs (SessionId, PaneId, TabId, WindowId, PluginId), RgbColor, ColorSpec, WCAG contrast,
        ThemePalette, SurfaceStyle, 16B Copy CompactCell, CellExtra, RowFlags,
        TerminalRow, TerminalSnapshot, LayoutNode (+ spatial focus/resize/swap/equalize/break ops),
        InlineImageFormat/InlineImageData/ImagePlacement/VisibleImagePlacement (graphics model),
        SessionTarget, SessionControlEvent, TransportStreams, SessionTransport trait,
        lock-free I18nRegistry (en / zh-CN), non-blocking rotating logging primitives,
        EnvironmentVisualStyle, RowHighlighter contracts

Layer 1 (Core Runtime, Config & Plugin Contracts — Zero UI — 4 crates)
  ├── crates/pawsh-config         ──► pawsh-core
  │     AppConfig ([terminal], [ui], [window], [workspace], [logging], [update], [keybindings],
  │     [plugins]), multi-font & OpenType/ligature settings, paste safety & OSC 52 read policy,
  │     Quake/Always-on-Top/Tray/Audio Bell settings, WorkspaceStore (workspace.json + closed tabs),
  │     KeybindingsConfig + conflict detector, legacy v0 migration, atomic ConfigStore &
  │     pure-std mtime+SHA-256 external config/theme hot-reload watcher
  ├── crates/pawsh-plugin-api     ──► pawsh-core, pawsh-config
  │     PawshPlugin trait, PluginManifest, PluginCapabilities, fault-isolated PluginHost,
  │     ActiveHookMask (AtomicU64), CommandRegistry (w/ [keybindings] override & conflict checks),
  │     ServiceRegistry, WorkspaceHub, TransportProvider, QuickConnectProvider, SnippetProvider,
  │     SyncContributor, TerminalOutputObserver, TabOrganizationProvider, RemoteCommandRunner,
  │     HostEvent, HostAction, ON_COMMAND_INTERCEPT / ON_LINE_OUTPUT / ON_COMMAND_FINISHED hooks
  ├── crates/pawsh-term           ──► pawsh-core
  │     Decomposed TerminalEngine (Term::damage() incremental snapshots, SIMD memchr search,
  │     strided minimap, OSC 8 + auto URL/file hyperlinks, Kitty Keyboard Protocol CSI u +
  │     modifyOtherKeys, VT queries OSC 10/11/12 & CSI 14t/16t/18t & OSC 52, DEC Mode 2026
  │     synchronized output, OSC 9;4 progress, OSC 9/99/777 notifications, Kitty/Sixel/iTerm2
  │     inline graphics parsers + pure-Rust PNG decoder + bounded LRU store, Vi/Copy Mode,
  │     Quick Select Hints, OSC 133 PromptSnapshot), LocalProfileCatalog, bounded LocalPtyTransport
  │     (64 KiB slab reader, FIFO writer), GPUI-free SessionWorkerHandle, lock-free ObserverHub,
  │     transcript exporters (.txt/.ans/.html), Asciinema v2 (.cast) encoder/decoder
  └── crates/pawsh-ssh            ──► pawsh-core   [NEVER depended on by Core!]
        russh 0.66 (ring) async SshTransport, live ~/.ssh/config loader/sync (Include, ProxyJump,
        ProxyCommand, conditional Match, CertificateFile, ForwardX11, SetEnv/SendEnv),
        ~/.ssh/known_hosts SHA-256 + @cert-authority/@revoked verification, OS Credential Vault,
        SshPromptBroker, SSH Agent discovery + FIDO2/YubiKey prompts, seamless auto-reconnect,
        SSH Key Manager + ssh-copy-id, 6 competitor host importers (Termius, Tabby, MobaXterm,
        Xshell, PuTTY, FinalShell), pipelined resumable SFTP v3 + remote search/edit/conflict,
        SCP, -L/-R/-D tunnels, remote SSH IntelliSense helpers, remote telemetry parser

Layer 2 (Reusable GPUI Kit 1.1 / GPUI 0.3 Libraries, UI Facade & External Plugin Runtime — 4 crates)
  ├── Layer 2a: crates/pawsh-motion      ──► gpui-kit, serde   [ZERO pawsh-* deps]
  │     Pure easing curves & cubic-bezier solver, analytic velocity-preserving springs,
  │     MotionTokens, MotionSettings (Ultra/Balanced/LowEnd/Minimal/Off), global MotionPolicy,
  │     OS reduced-motion detection, PrepaintMotionElement, HoverMotionElement,
  │     MotionValueElement, PresenceController, PageTransitionController, sub-pixel smooth scroll
  ├── Layer 2b: crates/pawsh-components  ──► gpui-kit, pawsh-motion   [ZERO pawsh-* domain/plugin deps]
  │     Standalone GPUI Kit 1.1 (`gpui-component`) component kit driven by ComponentTheme & MotionPolicy: buttons,
  │     switches, segmented controls, sliders, TextEditState inputs, cards/badges/toasts,
  │     modals/popovers/drawers, linear-light dual-scale vibrant acrylic blur, and additive
  │     accessibility props (a11y.rs: A11yProps, FocusableControl, high-contrast focus rings)
  ├── Layer 2c: crates/pawsh-ui          ──► pawsh-core, pawsh-config, pawsh-plugin-api,
  │                                          pawsh-motion, pawsh-components, gpui-kit
  │     ResolvedTheme (O(1) [Hsla; 256] LUT + precomputed ComponentTheme), GlassTokens,
  │     PawshAssets + 41 embedded SVG icons (IconName -> IconSource), window_chrome (app_id:
  │     "pawsh", frameless CSD), authoritative system accent tracking (WinRT / XDG / macOS),
  │     UiPlugin & UiExtensionRegistry, HostActionSink, and semantic Platform Accessibility
  │     Stack (a11y/: A11yTree, FocusTrapManager, TerminalA11yAdapter, pure-Rust Windows UIA /
  │     macOS NSAccessibility / Linux AT-SPI bridges)
  └── Layer 2d: crates/pawsh-plugin-runtime ──► pawsh-core, pawsh-plugin-api   [ZERO UI deps]
        Pure-Rust sandboxed external third-party plugin runtime loading <config_dir>/plugins/external/
        (plugin.toml + .wasm 1.0 MVP stack-machine VM or .lua AST interpreter) with fuel/memory/
        call-depth caps, PluginCapabilities enforcement, fault isolation, pure-std mtime+SHA-256
        hot-reload watcher, and PluginHost / RowHighlighter / QuickConnectProvider bridges

Layer 3 (Independently Toggleable Built-in Plugins — 32 crates, Zero Cross-Plugin Coupling)
  ├── Transports (9):
  │     pawsh-plugin-ssh, pawsh-plugin-sftp, pawsh-plugin-scp, pawsh-plugin-ssh-tunnels,
  │     pawsh-plugin-serial, pawsh-plugin-containers, pawsh-plugin-mosh, pawsh-plugin-telnet,
  │     pawsh-plugin-mux
  ├── Layout & Navigation (5):
  │     pawsh-plugin-split-panes, pawsh-plugin-command-palette, pawsh-plugin-tabs,
  │     pawsh-plugin-shortcuts-hud, pawsh-plugin-quick-launch
  ├── Productivity, Automation & Security (11):
  │     pawsh-plugin-snippets, pawsh-plugin-triggers, pawsh-plugin-recorder,
  │     pawsh-plugin-search, pawsh-plugin-broadcast, pawsh-plugin-command-blocks,
  │     pawsh-plugin-intellisense, pawsh-plugin-telemetry, pawsh-plugin-notifications,
  │     pawsh-plugin-cloud-sync, pawsh-plugin-ai [enabled_by_default: false]
  └── Appearance & Chrome (7):
        pawsh-plugin-themes, pawsh-plugin-window-effects, pawsh-plugin-env-isolation,
        pawsh-plugin-highlighter, pawsh-plugin-minimap, pawsh-plugin-motion,
        pawsh-plugin-status-bar

Layer 4 (Thin Composition Root & Core Application Shell — 1 crate)
  └── crates/pawsh-app            ──► pawsh-core, pawsh-config, pawsh-term, pawsh-plugin-api,
                                      pawsh-motion, pawsh-components, pawsh-ui
                                      [+ optional `external-plugins` -> pawsh-plugin-runtime
                                       + 32 optional feature-gated plugins in bootstrap.rs ONLY]
```

### Workspace Crate Summary

| Layer | Crates (`Count`) | Compile-Time Invariant |
| :--- | :--- | :--- |
| **Layer 0** | `pawsh-core` (1) | Zero UI, zero async runtime, zero plugin or transport implementation deps. |
| **Layer 1** | `pawsh-config`, `pawsh-plugin-api`, `pawsh-term`, `pawsh-ssh` (4) | Zero `gpui-kit` / `gpui` deps; `pawsh-ssh` is never depended on by Core. |
| **Layer 2** | `pawsh-motion`, `pawsh-components`, `pawsh-ui`, `pawsh-plugin-runtime` (4) | `pawsh-motion` has zero `pawsh-*` deps; `pawsh-components` depends only on `pawsh-motion`; `pawsh-plugin-runtime` has zero UI deps. |
| **Layer 3** | `plugins/pawsh-plugin-*` (32) | Zero cross-plugin dependencies; peer integration happens solely through `ServiceRegistry`, `HostEvent`, and `HostAction`. |
| **Layer 4** | `crates/pawsh-app` (1) | Thin composition root; `--no-default-features` excludes all 32 plugins, `pawsh-ssh`, and `pawsh-plugin-runtime`. |

> **Compile-Time Isolation Proofs:**
> - `cargo tree -p pawsh-motion` has **zero** `pawsh-*` dependencies.
> - `cargo tree -p pawsh-components` depends only on `pawsh-motion` among workspace crates.
> - `cargo tree -p pawsh-config` and `cargo tree -p pawsh-plugin-runtime` have **zero** `gpui-kit` / `gpui` dependencies.
> - `cargo tree -p pawsh-app --no-default-features` contains **zero** references to `pawsh-ssh`, `russh`, `pawsh-plugin-runtime`, or any `pawsh-plugin-*` crate.

---

## 2. Core vs. Built-in Plugins & External Runtime Boundary

### Core Baseline (Active Even When 100% of Plugins Are Disabled)

When all plugins are disabled (`Preferences -> Plugins -> Disable All`, `--no-plugins` / `--safe-mode`, or `--no-default-features`), Pawsh behaves as a lean, high-speed native GPU terminal:

- **Local PTY Shell & Modern Protocols:** `LocalPtyTransport` (`portable-pty`) with VT100/xterm-256color/TrueColor emulation, IME composition, alternate screen, bracketed paste, SGR mouse reporting, OSC 8 + auto URL/file-path clickable hyperlinks, Kitty Keyboard Protocol (`CSI u`) + `modifyOtherKeys`, VT queries (OSC 10/11/12, CSI 14t/16t/18t, policy-gated OSC 52 read), DEC Mode 2026 synchronized output, OSC 9;4 progress, OSC 9/99/777 notifications, Kitty/Sixel/iTerm2 inline graphics, and configurable scrollback.
- **High-Speed Two-Tier GPU Rendering & Modes:** `Entity<TerminalPaneView>` + `TerminalCanvas` with multi-font fallback chain, font ligatures & OpenType features, exact cell-aligned vector geometry glyphs, inline graphics `RenderImage` compositing, Vi/Copy Mode, Quick Select Hints, multi-line paste safety confirmation, word/line/block mouse selection, sub-pixel scrolling, overlay scrollbar, and font zoom.
- **Windows, Tabs, IPC & Accessibility:** Minimal `38px` native frameless titlebar, core tab strip, opt-in `workspace.json` session restoration & Reopen Closed Tab, cross-window live tab tear-off & merge, Quake drop-down visor / Always-on-Top / System Tray / Audio Bell, authenticated local IPC server & `pawsh cli` remote control, external `config.toml` hot-reload, and native platform accessibility tree (Windows UIA, macOS NSAccessibility, Linux AT-SPI).
- **Opaque Static Theme & Zero-Animation Motion:** `ResolvedTheme::core_default()` (`WindowBackgroundAppearance::Opaque`, 100% solid surfaces) and `MotionPolicy::instant()` (0ms transitions, 530ms low-power binary cursor blink).
- **Core Preferences Modal:** Centered responsive Preferences modal hosting built-in **`Terminal`**, **`Keybindings`** (`[keybindings]` overrides + conflict checks), **`Workspace`**, **`Plugins`** (live per-plugin switches, Enable All / Disable All, fault diagnostics), and **`About`** (version, embedded bilingual release notes, GitHub Releases auto-updater) tabs.

### Built-in Optional Plugins (`plugins/pawsh-plugin-*`, 32 Crates)

| Plugin Crate | Plugin ID | Cargo Feature | Default | Key Capabilities & Contracts |
| :--- | :--- | :--- | :---: | :--- |
| `pawsh-plugin-ssh` | `pawsh.ssh` | `plugin-ssh` | ON | Pure-Rust `russh` SSH transport, live `~/.ssh/config` (`ProxyJump`, `ProxyCommand`, `Match`, certs, X11, `SetEnv`/`SendEnv`), `known_hosts` + `@cert-authority`/`@revoked`, OS Credential Vault, agents/FIDO2, Key Manager + `ssh-copy-id`, 6 competitor importers, `264px` sidebar & `RemoteCommandRunner`. |
| `pawsh-plugin-sftp` | `pawsh.sftp` | `plugin-sftp` | ON | Pipelined SFTP v3 dual-pane file browser & transfer queue (drawer, tab, or window), Follow CWD, remote preview/edit auto-upload, resumable transfers, conflict modal, drag-out, remote search & bookmarks. |
| `pawsh-plugin-scp` | `pawsh.scp` | `plugin-scp` | ON | Drag-and-drop recursive file/folder uploads onto SSH panes backed by pipelined SFTP. |
| `pawsh-plugin-ssh-tunnels` | `pawsh.ssh_tunnels` | `plugin-ssh-tunnels` | ON | Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) port-forwarding manager with live RX/TX traffic stats & conflict hints. |
| `pawsh-plugin-serial` | `pawsh.serial` | `plugin-serial` | ON | Pure-Rust `COM` / `/dev/tty*` serial transport (`serial://`), port discovery, baud/parity/flow, live DTR/RTS & Hex+ASCII view. |
| `pawsh-plugin-containers` | `pawsh.containers` | `plugin-containers` | ON | Docker (`docker://`), Podman (`podman://`), and Kubernetes (`k8s://`) auto-discovery, interactive `exec`, streaming `logs` & sidebar. |
| `pawsh-plugin-mosh` | `pawsh.mosh` | `plugin-mosh` | ON | Mosh (`mosh://`) UDP roaming transport wrapper, Windows WSL fallback & local predictive echo engine. |
| `pawsh-plugin-telnet` | `pawsh.telnet` | `plugin-telnet` | ON | Pure-Rust RFC 854 Telnet (`telnet://`, IAC/NAWS/TTYPE) & Raw TCP (`tcp://`) transports, Local Echo & Hex view. |
| `pawsh-plugin-mux` | `pawsh.mux` | `plugin-mux` | ON | Streaming `tmux -CC` control-mode layout adapter (`tmux-cc://`) & headless persistent `pawsh-mux-server` client/server engine (`mux://`). |
| `pawsh-plugin-split-panes` | `pawsh.split_panes` | `plugin-split-panes` | ON | Recursive binary splits, drag dividers, directional focus/resize/swap, equalize, break-to-tab, zoom & `PromoteSplitsToTabs` on disable. |
| `pawsh-plugin-command-palette` | `pawsh.command_palette` | `plugin-command-palette` | ON | `560px` fuzzy Command Palette searching active commands, all `QuickConnectProvider`s & `SnippetProvider`. |
| `pawsh-plugin-tabs` | `pawsh.tabs` | `plugin-tabs` | ON | Colored collapsible tab groups, pinned tabs, FLIP spring drag-and-drop, context menus, watermarks, unread hints, left tab-tree sidebar & `TabOrganizationProvider`. |
| `pawsh-plugin-shortcuts-hud` | `pawsh.shortcuts_hud` | `plugin-shortcuts-hud` | ON | Modifier-hold / toggleable frosted Shortcuts Cheat Sheet overlay reflecting active bindings and `[keybindings]` overrides. |
| `pawsh-plugin-quick-launch` | `pawsh.quick_launch` | `plugin-quick-launch` | ON | Cross-platform OS taskbar & dock right-click quick-launch history (Windows `ICustomDestinationList` Jump Lists, macOS Dock Menu & Recent Documents, Linux XDG `.desktop` quicklists), `--open-history` CLI flag & Settings tab. |
| `pawsh-plugin-snippets` | `pawsh.snippets` | `plugin-snippets` | ON | Folder-organized command templates (`{{var}}`), Insert/Execute/Broadcast, `SnippetProvider` & `SyncContributor("snippets")`. |
| `pawsh-plugin-triggers` | `pawsh.triggers` | `plugin-triggers` | ON | Lock-free Aho-Corasick + `RegexSet` output triggers (`TerminalOutputObserver` + `ON_LINE_OUTPUT`), anti-loop guardrails & `SyncContributor("triggers")`. |
| `pawsh-plugin-recorder` | `pawsh.recorder` | `plugin-recorder` | ON | `.txt`/`.ans`/`.html` transcript export, per-host streaming auto-log with pre-write secret redaction, Asciinema v2 `.cast` recording/replay, `RecorderService` & `TerminalOutputObserver`. |
| `pawsh-plugin-search` | `pawsh.search` | `plugin-search` | ON | Incremental SIMD scrollback search overlay with viewport match highlights, regex & whole-word matching. |
| `pawsh-plugin-broadcast` | `pawsh.broadcast` | `plugin-broadcast` | ON | Cross-tab, cross-window multi-pane command broadcast input bar via `WorkspaceHub`. |
| `pawsh-plugin-command-blocks` | `pawsh.command_blocks` | `plugin-command-blocks` | ON | OSC 133 command block gutters, exit codes, duration, collapse/expand, managed shell auto-config & optional AI Explain & Fix button. |
| `pawsh-plugin-intellisense` | `pawsh.intellisense` | `plugin-intellisense` | ON | Async completion worker (`PromptSnapshot` local CWD + CLI specs + history + remote SSH dir/history via `RemoteCommandRunner`). |
| `pawsh-plugin-telemetry` | `pawsh.telemetry` | `plugin-telemetry` | ON | Local & SSH real-time CPU, memory, network RX/TX, load & uptime bar (Top/Bottom/Status Bar). |
| `pawsh-plugin-notifications` | `pawsh.notifications` | `plugin-notifications` | ON | Native desktop notifications for long-running command completion & OSC 9/99/777 terminal alerts with click-to-focus. |
| `pawsh-plugin-cloud-sync` | `pawsh.cloud_sync` | `plugin-cloud-sync` | ON | Zero-knowledge Argon2id+HKDF+AEAD Vault v2 sync (Gist, WebDAV, S3, folder), SSH credentials/keys, field-level conflict diff, revision rollback & Team Vaults. |
| `pawsh-plugin-ai` | `pawsh.ai` | `plugin-ai` | **OFF** | Opt-in BYOK AI assistant (OpenAI, Anthropic, Gemini, custom, Ollama), OS Credential Store keys, `AiAssistantService`, strict never-auto-execute & `PROD`/`STAGING` confirmation guardrails. |
| `pawsh-plugin-themes` | `pawsh.themes` | `plugin-themes` | ON | 10 curated built-in Light/Dark themes, 5 community importers (`.itermcolors`, Alacritty, Kitty, Base16, Windows Terminal), live `themes/*.toml`, Quick Switcher & 32-slot WCAG Color Studio. |
| `pawsh-plugin-window-effects` | `pawsh.window_effects` | `plugin-window-effects` | ON | Acrylic/Vibrancy/Transparent/Opaque backdrop modes, custom wallpapers, GPU shader presets (`Subtle CRT`, `Soft Bloom`, `Cursor Trail`) & `WindowEffectsDescriptorHandle`. |
| `pawsh-plugin-env-isolation` | `pawsh.env_isolation` | `plugin-env-isolation` | ON | Titlebar washes, borders, watermarks, badges & `ON_COMMAND_INTERCEPT` dangerous-command rules for `PROD`/`STAGING`/`DEV`/`TESTING`/`SANDBOX`. |
| `pawsh-plugin-highlighter` | `pawsh.highlighter` | `plugin-highlighter` | ON | Dual Aho-Corasick + `RegexSet` output highlighting with 4 curated presets and lock-free hot-swap (`RowHighlighter`). |
| `pawsh-plugin-minimap` | `pawsh.minimap` | `plugin-minimap` | ON | GPU-painted strided scrollback minimap with live search match markers. |
| `pawsh-plugin-motion` | `pawsh.motion` | `plugin-motion` | ON | Motion preferences (`Ultra`/`Balanced`/`Low-End PC`/`Minimal`/`Off`), OS `reduce_motion`, smooth scroll toggle, `--reduce-motion` & `--motion-preset` flags. |
| `pawsh-plugin-status-bar` | `pawsh.status_bar` | `plugin-status-bar` | ON | Quiet `26px` bottom workspace status bar hosting session status, OSC 9;4 progress bar, grid dimensions, zoom chip & plugin segments. |

### Sandboxed External WASM / Lua Plugin Runtime (`crates/pawsh-plugin-runtime`)

Compiled optionally behind `pawsh-app`'s `external-plugins` Cargo feature (included in `default`, omitted in `--no-default-features`):

- **Discovery & Hot-Reload:** Scans `<config_dir>/plugins/external/<plugin>/` for `plugin.toml` manifests paired with either `.wasm` or `.lua` entrypoints. A pure-std mtime + SHA-256 watcher hot-reloads additions, edits, and removals live without restarting Pawsh. When the directory is absent or empty, runtime overhead is zero.
- **Pure-Rust Sandboxed Execution:** Executes WebAssembly 1.0 MVP binaries in `wasm_vm` (stack-machine interpreter) and Lua scripts in `lua_vm` (AST interpreter)—both metered by fuel budgets, linear memory / table limits, and call-depth limits with zero C dependencies.
- **Capability & Fault Isolation:** Every host API call (`register_command`, `register_keybinding`, `set_status_segment`, `add_highlight_rule`, `register_quick_connect`, `emit_toast`, etc.) checks declared `PluginCapabilities` in `plugin.toml`. Traps, fuel exhaustion, or runtime errors quarantine only the offending external plugin without impacting Core or built-in plugins.

---

## 3. High-Performance Terminal, Graphics, Observer & Accessibility Pipeline

```text
Transport (LocalPty / Ssh / Serial / Containers / Mosh / Telnet / Mux)
  │  64 KiB BytesMut slab reader
  ▼  Bounded mpsc::channel<Bytes>(64)  ──► OS flow-control backpressure (<= 4 MiB RAM)
Background Tokio Worker (`SessionWorkerHandle`, pawsh-term/src/worker.rs)
  ├── Independent FIFO writer/resize pump (never blocked by output floods)
  ├── Adaptive burst coalescing (<= 256 KiB / 1.5 ms; 0 µs wait on single-keystroke echoes)
  ├── Cooperative 32 KiB VTE lock slices yielding whenever UI sets `ui_waiting > 0`
  ├── `TerminalEngine`:
  │     ├── Incremental `Term::damage()` -> 16B `Copy` `CompactCell` + `Arc<TerminalRow>` reuse
  │     ├── Modern protocols: OSC 8, Kitty CSI u / modifyOtherKeys, VT queries, DEC 2026, OSC 9;4/9/99/777
  │     ├── `InlineGraphicsStore`: Kitty APC G / Sixel / iTerm2 + pure-Rust PNG + bounded LRU eviction
  │     └── Vi/Copy Mode, Quick Select Hints, SIMD search, strided minimap, OSC 133 `PromptSnapshot`
  ├── Off-UI `ObserverHub` -> `SessionObserverBridge` -> `TerminalOutputObserverRegistry`
  │     (fans out line/raw streams to active `pawsh.triggers`, `pawsh.recorder`, `pawsh.ai`; skipped if empty)
  ├── Lock-free `ArcSwap<TerminalSnapshot>` + `AtomicU32` mode mirrors (0-lock input encode)
  └── Visibility-gated `dirty_gate` AtomicBool -> `tokio::sync::Notify`
        │
        ▼ (wakes ONLY the target pane; NEVER notifies root `PawshWorkbench`)
Isolated GPUI Entity (`Entity<TerminalPaneView>`, pawsh-app/src/terminal_pane/)
  ├── `TerminalVisualEffects`: optional wallpaper behind canvas + GPU shader overlays (0 ns when inactive)
  ├── `TerminalCanvas` + dual-level `TerminalCanvasCache` (`Arc::ptr_eq` slot hit + 512-entry LRU):
  │     ├── Inline Graphics (`graphics.rs`): bounded `RenderImage` GPU texture LRU (`z_index < 0` behind text)
  │     ├── Tier 1 (`AsciiDirect`): 4×95 printable ASCII glyph atlas (0 shaping calls)
  │     ├── Exact Vector Geometry (`vector_glyphs.rs`): Box Drawing, Blocks, Shades, Braille, Powerline
  │     ├── Tier 2 (`Shaped`): `RunStyleKey` coalescing + CJK/Emoji/Nerd Font + ligatures/OpenType + LRU
  │     └── Inline Graphics (`z_index >= 0` above cells) + hyperlink hover underlines + Vi/Hints overlays
  └── Accessibility Bridge (`pawsh_ui::a11y`):
        `TerminalA11yAdapter` + `A11yTree` + `FocusTrapManager`
          └── `PlatformA11yBridge` (Windows UIA / macOS NSAccessibility / Linux AT-SPI)

Authenticated Local IPC (`crates/pawsh-app/src/ipc/`)
  `pawsh cli <subcommand>` ──(0600 Unix socket / Named Pipe + 256-bit token)──► `IpcServer` ──► `WorkspaceHub`
```

---

## 4. Modular `pawsh-app` Structure

`crates/pawsh-app` is organized into focused single-responsibility modules:

- `crates/pawsh-app/src/main.rs`: Thin GPUI bootstrap, headless `pawsh cli` client dispatch, single-instance IPC forwarding, asset registration, and window launch (`app_id: Some("pawsh")`).
- `crates/pawsh-app/src/bootstrap.rs`: Feature-gated composition root wiring all 31 optional built-in plugins (`plugin-*`), the optional `ExternalPluginHost` (`external-plugins`), and local IPC server startup.
- `crates/pawsh-app/src/cli.rs`: Core flags (`[DIR]`/`--cwd`, `--cmd`, `--reuse-instance`/`--new-instance`, `--no-plugins`, etc.), `pawsh cli` subcommand parser, and dynamic plugin CLI flag help generator.
- `crates/pawsh-app/src/ipc/`: Pure-Rust authenticated local single-instance IPC server/client and length-prefixed JSON RPC protocol powering `pawsh cli`.
- `crates/pawsh-app/src/session_manager.rs` & `workspace_hub.rs`: Transport-agnostic `"pawsh-io"` Tokio runtime, `SessionWorkerHandle` manager, and cross-window `WorkspaceHub` coordinator.
- `crates/pawsh-app/src/terminal_pane/`: Isolated `TerminalPaneView` decomposed across `mod.rs`, `canvas.rs`, `prep.rs`, `font_plan.rs`, `input.rs`, `hyperlinks.rs`, `modes.rs` (Vi & Quick Select Hints), `paste_guard.rs`, `vector_glyphs.rs`, `effects.rs` (wallpapers & shaders), and `graphics.rs` (inline image GPU compositing).
- `crates/pawsh-app/src/core_settings/`: Centered floating Preferences modal (`mod.rs`, `terminal_tab.rs`, `keybindings_tab.rs`, `workspace_tab.rs`, `plugins_tab.rs`, `about_tab.rs` + grouped dynamic plugin tab rail).
- `crates/pawsh-app/src/workbench/`: Lean `PawshWorkbench` decomposed across `mod.rs`, `state.rs`, `titlebar.rs`, `actions.rs`, `input.rs`, `observer_bridge.rs`, `command_guard.rs`, `window_modes.rs` (Quake / Always-on-Top / System Tray / Audio Bell / Windows taskbar progress), `workspace_persistence.rs`, `backdrop_blur.rs`, `close_confirm.rs`, and `plugin_window.rs`.
- `crates/pawsh-app/src/{i18n.rs, logging_init.rs, power_monitor.rs, release_notes.rs, oobe/, updater/}`: Bilingual `en`/`zh-CN` app strings, rotating file log runtime, OS sleep/wake monitor, embedded What's New release notes, OOBE first-run setup wizard, and GitHub Releases auto-updater.

For plugin authoring details see [`docs/plugin-api.md`](plugin-api.md). For verified Before-vs-After benchmark and stress-test numbers see [`docs/benchmarks.md`](benchmarks.md).
