# Pawsh Architecture

Pawsh is a high-performance, cross-platform (macOS, Windows, Linux) GPU terminal emulator built in **Rust + GPUI 0.3** around two foundational invariants:

1. **Strict Microkernel Core + Universal Plugin Platform:** Every non-core capability (SSH, split panes, status bar, themes/color studio, acrylic/vibrancy window effects, command palette, smooth motion) is implemented as an independently toggleable workspace plugin crate. Disabling all plugins—either live at runtime (`Preferences -> Plugins` / `--no-plugins`) or at compile time (`--no-default-features`)—reduces Pawsh to a minimal, opaque, macOS Terminal.app-style native GPU terminal with **zero** plugin overhead and **zero** compile-time coupling to non-core crates.
2. **Zero-Stall Terminal Hot Path:** VTE parsing, PTY/SSH I/O, and bounded flow-control backpressure run strictly off the GPUI thread (`SessionWorkerHandle`), publishing incremental copy-on-write snapshots (`ArcSwap<TerminalSnapshot>`) to isolated per-pane GPUI entities (`Entity<TerminalPaneView>`) painted via a two-tier GPU renderer (zero-shaping Tier 1 ASCII direct glyph atlas + cached Tier 2 CJK/emoji/icon shaper).

---

## 1. Strict 5-Layer Acyclic Workspace DAG

```text
Layer 0 (Zero-UI Domain Kernel)
  └── crates/pawsh-core
        IDs (SessionId, PaneId, TabId, PluginId), RgbColor, ColorSpec, WCAG contrast,
        ThemePalette, SurfaceStyle, 16B Copy CompactCell, CellExtra, RowFlags,
        TerminalRow, TerminalSnapshot, LayoutNode, SessionTarget, SessionControlEvent,
        TransportStreams, SessionTransport trait

Layer 1 (Core Runtime, Config & Plugin Contracts — Zero UI)
  ├── crates/pawsh-config         ──► pawsh-core
  │     TerminalSettings (multi-font chain), PluginsConfig, AppConfig,
  │     legacy v0 auto-migration, atomic ConfigStore
  ├── crates/pawsh-plugin-api     ──► pawsh-core, pawsh-config
  │     PawshPlugin trait, PluginManifest, PluginCapabilities, PluginHost (fault-isolated),
  │     ActiveHookMask (AtomicU64), CommandRegistry, TransportProvider,
  │     QuickConnectProvider, HostEvent, HostAction
  ├── crates/pawsh-term           ──► pawsh-core
  │     Decomposed TerminalEngine (Term::damage() incremental snapshots, SIMD memchr search),
  │     bounded LocalPtyTransport (64 KiB slab reader, single-hop FIFO writer),
  │     GPUI-free SessionWorkerHandle (adaptive burst coalescing, 32 KiB cooperative yield)
  └── crates/pawsh-ssh            ──► pawsh-core   [NEVER depended on by Core!]
        russh 0.66 async SshTransport (bounded streams), ~/.ssh/config loader,
        ~/.ssh/known_hosts verification, SshPromptBroker, SSH domain types

Layer 2 (Reusable GPUI 0.3 Motion/Component Libraries & Platform UI Facade)
  ├── Layer 2a: crates/pawsh-motion      ──► gpui, serde   [ZERO pawsh-* deps]
  │     Pure easing curves & cubic-bezier solver, analytic velocity-preserving springs
  │     (SpringPreset/SpringSpec), MotionTokens, MotionSettings & low-end PC presets
  │     (Ultra/Balanced/LowEnd/Minimal/Off), Global MotionPolicy, OS reduced-motion
  │     detection (Win32 SPI_GETCLIENTAREAANIMATION / macOS / GNOME / KDE), zero-relayout
  │     PrepaintMotionElement, retargetable per-ElementId MotionValueElement (with max_fps
  │     cap), MotionExt presets, PresenceController, PresenceSlot, PageTransitionController,
  │     SpringValue, StaggerGroup, FrameBudgetSampler
  ├── Layer 2b: crates/pawsh-components  ──► gpui, pawsh-motion   [ZERO pawsh-* domain/plugin deps]
  │     Standalone reusable GPUI 0.3 UI component kit driven by ComponentTheme tokens &
  │     MotionPolicy context: Button/IconButton/SplitButton/Chip, Switch/ToggleRow/Checkbox,
  │     SegmentedControl (spring-gliding pill), Slider/GradientSlider/NumericStepper,
  │     TextInput/SearchInput/SecretInput, Card/SelectableCard/Badge/StatusDot/Banner/
  │     EmptyState/SwatchPill/ProgressBar, TabPill/NavRailItem/Stepper/StepDots/BreadcrumbBar,
  │     Modal/Popover/Tooltip/Toast/DrawerContainer/CollapsibleSection/ListRow
  └── Layer 2c: crates/pawsh-ui          ──► pawsh-core, pawsh-config, pawsh-plugin-api,
                                             pawsh-motion, pawsh-components, gpui
        ResolvedTheme (O(1) [Hsla; 256] LUT + precomputed ComponentTheme), GlassTokens,
        PawshAssets + 39 SVG icons (IconName -> IconSource), window_chrome (app_id: "pawsh",
        frameless drag/CSD resize, opaque/backdrop helpers), re-exports of pawsh-motion &
        pawsh-components, UiPlugin trait (incl. provide_motion_policy_for), UiExtensionRegistry
        (active-only indices), HostActionSink, DispatchPluginCommand

Layer 3 (Independently Toggleable Built-in Plugins — Zero Cross-Plugin Coupling)
  ├── plugins/pawsh-plugin-ssh             ──► pawsh-core, pawsh-config, pawsh-plugin-api, pawsh-ui, pawsh-ssh
  ├── plugins/pawsh-plugin-split-panes     ──► pawsh-core, pawsh-plugin-api, pawsh-ui
  ├── plugins/pawsh-plugin-status-bar      ──► pawsh-core, pawsh-plugin-api, pawsh-ui
  ├── plugins/pawsh-plugin-themes          ──► pawsh-core, pawsh-config, pawsh-plugin-api, pawsh-ui
  ├── plugins/pawsh-plugin-window-effects  ──► pawsh-core, pawsh-config, pawsh-plugin-api, pawsh-ui
  ├── plugins/pawsh-plugin-command-palette ──► pawsh-core, pawsh-plugin-api, pawsh-ui
  └── plugins/pawsh-plugin-motion          ──► pawsh-core, pawsh-motion, pawsh-plugin-api, pawsh-ui
  (+ Wave 2 optional plugins: telemetry, broadcast, command-blocks, intellisense, highlighter,
     ssh-tunnels, sftp, scp, env-isolation)

Layer 4 (Thin Composition Root & Core Application Shell)
  └── crates/pawsh-app            ──► pawsh-core, pawsh-config, pawsh-term, pawsh-plugin-api,
                                      pawsh-motion, pawsh-components, pawsh-ui
                                      [+ 16 optional feature-gated plugins in bootstrap.rs ONLY]
```

> **Compile-Time Isolation Proof:**
> - `cargo tree -p pawsh-motion` has **zero** `pawsh-*` dependencies.
> - `cargo tree -p pawsh-components` depends only on `pawsh-motion` among workspace crates (zero domain/config/plugin coupling).
> - `cargo tree -p pawsh-config` has **zero** `gpui` dependency.
> - `cargo tree -p pawsh-app --no-default-features` contains **zero** references to `pawsh-ssh`, `russh`, or any `pawsh-plugin-*` crate.

---

## 2. Core vs. Built-in Plugins Boundary

### Core Baseline (Active Even When 100% of Plugins Are Disabled)
When all plugins are disabled (`Preferences -> Plugins -> Disable All`, `--no-plugins` / `--safe-mode`, or `--no-default-features`), Pawsh behaves as a lean native terminal (comparable to macOS Terminal.app):
- **Local PTY Shell:** `LocalPtyTransport` (`portable-pty`) with full VT100/xterm-256color/TrueColor emulation, alternate screen, bracketed paste, SGR mouse reporting, OSC 0/2 titles, and configurable scrollback.
- **Tabs & Windows:** Minimal `38px` native frameless titlebar with platform insets (`IconName::Pawsh` brand emblem on Win/Linux, macOS traffic-light spacer), core tab strip (`>_ title ×`), `+` New Local Tab, drag spacer, Core `⚙` Preferences button, and platform window controls.
- **High-Speed Two-Tier GPU Rendering:** `Entity<TerminalPaneView>` + `TerminalCanvas` with multi-font fallback chain, copy/paste, word/line/block mouse selection, trackpad/wheel scrollback, overlay scrollbar, and font zoom.
- **Opaque Static Theme & Zero-Animation Motion:** `ResolvedTheme::core_default()` (`WindowBackgroundAppearance::Opaque`, 100% solid surfaces) and `MotionPolicy::instant()` (0ms transitions, 530ms low-power binary cursor blink).
- **Core Preferences Drawer:** Right-docked `420px` drawer hosting built-in **`Terminal`** (ordered multi-font chain editor, typography, cursor, scrollback) and **`Plugins`** (live toggle switches, Enable All / Disable All, fault diagnostics) tabs so users can always re-enable any plugin without editing files.

### Built-in Optional Plugins (`plugins/pawsh-plugin-*`)

| Plugin Crate | Plugin ID | Cargo Feature | Capabilities & Features |
| :--- | :--- | :--- | :--- |
| `pawsh-plugin-ssh` | `pawsh.ssh` | `plugin-ssh` | Pure-Rust SSH transport (`russh`), `~/.ssh/config` + `~/.ssh/known_hosts`, collapsible `264px` SSH & Sessions sidebar, Host Editor & Z5 Host-Key/Auth modals, Quick Connect provider, reconnect chip (`Cmd+B`, `Cmd+Shift+H`, `Cmd+Shift+R`). |
| `pawsh-plugin-split-panes` | `pawsh.split_panes` | `plugin-split-panes` | Recursive binary split layouts, drag-resizable dividers, conditional `24px` pane headers, focus ring, pane zoom (`Cmd+D`, `Cmd+Shift+D`, `Cmd+Shift+Enter`). Deactivating automatically emits `HostAction::PromoteSplitsToTabs` so zero shells are closed. |
| `pawsh-plugin-status-bar` | `pawsh.status_bar` | `plugin-status-bar` | Quiet `26px` bottom status bar hosting session status, grid dimensions (`cols×rows`), zoom reset chip, and left/right plugin status segments. |
| `pawsh-plugin-themes` | `pawsh.themes` | `plugin-themes` | 8 curated built-in themes (`Pawsh Obsidian`, `Tokyo Night`, `Catppuccin Mocha/Latte`, `Dracula`, `Nord`, `Rosé Pine`, `Gruvbox Dark`), `themes/*.toml` custom persistence (lazy-loaded on activate), `Themes` & 32-slot `Colors` Studio tabs, WCAG badges, Quick Theme Switcher (`Cmd+Alt+T`). |
| `pawsh-plugin-window-effects` | `pawsh.window_effects` | `plugin-window-effects` | OS-native Acrylic / Vibrancy / Transparent / Opaque backdrop modes, live window & chrome opacity sliders, terminal padding, focus glow, dim unfocused panes, Quick Acrylic popover (`Cmd+Alt+U`). Deactivating automatically restores `WindowBackgroundAppearance::Opaque`. |
| `pawsh-plugin-command-palette` | `pawsh.command_palette` | `plugin-command-palette` | Raycast/Linear-style `560px` Command Palette & Quick Connect modal (`Cmd+K` / `Cmd+Shift+P`) fuzzy-searching all active commands and all active `QuickConnectProvider`s (works seamlessly even when `pawsh.ssh` is disabled). |
| `pawsh-plugin-motion` | `pawsh.motion` | `plugin-motion` | `Motion` Preferences tab (`Appearance`, priority `35`) backed by `pawsh-motion`: 5 performance presets (`Ultra`, `Balanced`, `Low-End PC`, `Minimal`, `Off`), live interactive preview sandbox, OS reduced-motion mode (`Follow OS` / `Always Reduce` / `Ignore OS`), duration multiplier (`0.25×..=2.0×`), FPS cap (`Native` / `60` / `30` / `20`), granular low-end toggles (springs, controls, page slides, stagger, drawers, overlays, simplified OOBE, shadows, smooth breathing cursor), commands, and `--reduce-motion` / `--motion-preset` CLI flags. Deactivating falls back to `MotionPolicy::instant()`. |

---

## 3. High-Performance Terminal Pipeline

```text
OS PTY / SSH Socket
  │  64 KiB BytesMut slab reader (LocalPtyTransport / SshTransport)
  ▼  Bounded mpsc::channel<Bytes>(64)  ──► OS flow-control backpressure (<= 4 MiB RAM)
Background Tokio Worker (`SessionWorkerHandle`, pawsh-term/src/worker.rs)
  ├── Independent FIFO writer/resize pump (never blocked by output floods)
  ├── Adaptive burst coalescing (<= 256 KiB / 1.5 ms; 0 µs wait on single-keystroke echoes)
  ├── Cooperative 32 KiB VTE lock slices yielding whenever UI sets `ui_waiting > 0`
  ├── Incremental `Term::damage()` snapshot builder -> 16B `Copy` `CompactCell` + `Arc<TerminalRow>` reuse
  ├── Lock-free `ArcSwap<TerminalSnapshot>` + `AtomicU32` mode/raw-mode mirrors (0-lock input encode!)
  └── Visibility-gated `dirty_gate` AtomicBool -> `tokio::sync::Notify`
        │
        ▼ (wakes ONLY the target pane; NEVER notifies root `PawshWorkbench`!)
Isolated GPUI Entity (`Entity<TerminalPaneView>`, pawsh-app/src/terminal_pane/mod.rs)
  ├── Focused-pane-only idle-gated cursor blink timer (530ms Core binary / 33ms Motion breathing)
  ├── Cached `Arc<ResolvedFontBundle>` (4×95 printable ASCII glyph atlas, 0px baseline delta vs ShapedLine)
  ├── Dual-level row cache (`TerminalCanvasCache`):
  │     1. O(1) blank-row sentinel skip (0 allocs)
  │     2. Per-row generation slot hit (0 allocs, 0 scans, 0 shapes)
  │     3. Scroll-resilient content-hash LRU (cap 512 -> 0 allocs across scroll shifts!)
  ├── Tier 1 (`AsciiDirect`): single-pass `BgSpan` + `window.paint_glyph` + `paint_underline/strikethrough` (0 shaping calls!)
  └── Tier 2 (`Shaped`): `RunStyleKey` coalescing before `Font` clones + contiguous 2-col CJK batching + `grapheme_lru` (cap 1024)
```

---

## 4. Modular `pawsh-app` Structure

Monolithic files (`main.rs` 2,737 LOC, `terminal_canvas.rs` 1,613 LOC, `engine.rs` 1,988 LOC, `transport.rs` 2,251 LOC) have been decomposed into focused single-responsibility modules:

- `crates/pawsh-app/src/main.rs` (~150 LOC): Thin GPUI bootstrap, asset registration, window launch (`app_id: Some("pawsh")`).
- `crates/pawsh-app/src/bootstrap.rs`: Feature-gated composition root wiring optional built-in plugins.
- `crates/pawsh-app/src/cli.rs`: Core + dynamic plugin CLI argument parser and help generator.
- `crates/pawsh-app/src/session_manager.rs`: Transport-agnostic `"pawsh-io"` Tokio runtime & `SessionWorkerHandle` manager.
- `crates/pawsh-app/src/terminal_pane/{mod,canvas,prep,font_plan,input}.rs`: Isolated `TerminalPaneView`, two-tier `TerminalCanvas`, pure cache/prep engine, font bundle & ASCII atlas, keystroke/scroll translation.
- `crates/pawsh-app/src/core_settings/{mod,terminal_tab,plugins_tab}.rs`: Core `420px` Preferences slide-over drawer (`Terminal` & `Plugins` tabs + dynamic plugin tab host).
- `crates/pawsh-app/src/workbench/{mod,state,titlebar,actions,input}.rs`: Lean `PawshWorkbench`, minimal `38px` Core titlebar, dynamic keybinding sync, deferred `HostAction` dispatcher, layered keyboard routing.

For plugin authoring details see [`docs/plugin-api.md`](plugin-api.md). For verified Before-vs-After benchmark and stress-test numbers see [`docs/benchmarks.md`](benchmarks.md).
