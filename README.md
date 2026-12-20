# Pawsh

**Pawsh** is a high-performance, modular, cross-platform (macOS, Windows, Linux) GPU terminal emulator built with **Rust + GPUI 0.3** on a **universal plugin architecture**.

Every non-core capability—pure-Rust SSH, recursive split panes, bottom status bar, 8-theme & 32-slot live Color Studio, OS-native acrylic/vibrancy window effects, Raycast-style Command Palette, and smooth motion animations—is an independently toggleable plugin. Disable all plugins (live via **Preferences → Plugins**, at launch via `--no-plugins`, or at compile time via `--no-default-features`) and Pawsh runs as a lean, opaque, zero-overhead core GPU terminal comparable to macOS Terminal.app.

---

## Core Capabilities (Always Available)

- **Off-Thread High-Throughput VTE & Bounded PTY Engine (`pawsh-term`):**
  - Powered by `alacritty_terminal` + `vte` with 16/256-color & 24-bit TrueColor RGB, bold/italic/dim/underline/double-underline/undercurl/strikethrough/inverse, wide CJK & emoji alignment, alternate screen, bracketed paste, SGR mouse reporting, OSC 0/2 titles, and configurable scrollback (default 10,000 lines).
  - Dedicated background `SessionWorkerHandle` with 64 KiB slab PTY reader, bounded flow-control backpressure (`<= 4 MiB`), adaptive burst coalescing, 32 KiB cooperative UI yields, incremental `Term::damage()` copy-on-write snapshots (`16B Copy CompactCell` + `Arc<TerminalRow>` reuse), SIMD `memchr` scrollback search, and lock-free `ArcSwap` snapshot & input encoding.
- **Two-Tier GPU Terminal Canvas (`pawsh-app::terminal_pane`):**
  - Isolated per-pane `Entity<TerminalPaneView>` so PTY output bursts, cursor blink, selection drags, and scrolling never re-render workbench chrome or sibling panes.
  - **Tier 1 (`AsciiDirect`):** Zero-shaping direct glyph painting (`window.paint_glyph`) backed by a pre-populated 4×95 printable ASCII atlas aligned to GPUI `ShapedLine` with 0px baseline delta.
  - **Tier 2 (`Shaped`):** Coalesced `RunStyleKey` batching, contiguous 2-column CJK shaping, scroll-resilient content-hash LRU row caching (512 entries), and PUA/icon/ZWJ grapheme caching (1,024 entries).
  - Ordered **Multi-Font Fallback Chain** (Icon/Nerd Font → English Mono → Chinese/CJK → Emoji), word/line/block mouse selection, smooth fractional trackpad scrollback, overlay scrollbar, and font zoom.
- **Minimal Native Chrome & Built-in Preferences:**
  - Frameless `38px` titlebar (`IconName::Pawsh` brand mark on Win/Linux, macOS traffic-light spacer), core tab strip, `+` New Local Tab, and `⚙` Preferences drawer (`Terminal` + `Plugins` Manager tabs).

---

## Built-in Toggleable Plugins

Every plugin can be toggled ON/OFF live in **Preferences → Plugins** (with zero overhead when disabled) or excluded at compile time via Cargo feature flags:

| Plugin | ID | Cargo Feature | Description |
| :--- | :--- | :--- | :--- |
| **SSH Client** | `pawsh.ssh` | `plugin-ssh` | Pure-Rust `russh 0.66` (`ring`, zero OpenSSL/libssh2) transport, `~/.ssh/config` import, `~/.ssh/known_hosts` SHA-256 verification, collapsible `264px` sidebar, Host CRUD & Z5 auth/host-key modals, Quick Connect provider. |
| **Split Panes** | `pawsh.split_panes` | `plugin-split-panes` | Recursive horizontal/vertical split layouts, drag-resizable dividers, conditional `24px` pane headers, focus ring, pane zoom. Disabling promotes open splits to standalone tabs without killing shells. |
| **Status Bar** | `pawsh.status_bar` | `plugin-status-bar` | Quiet `26px` bottom status bar hosting session dot/label, grid dimensions (`cols×rows`), font zoom reset chip, and left/right plugin segments. |
| **Themes & Color Studio** | `pawsh.themes` | `plugin-themes` | 8 curated built-in themes (`Pawsh Obsidian`, `Tokyo Night`, `Catppuccin Mocha/Latte`, `Dracula`, `Nord`, `Rosé Pine`, `Gruvbox Dark`), `themes/*.toml` persistence, 32-slot Hex/RGB/HSL editor, WCAG badges, Quick Theme Switcher (`Cmd+Alt+T`). |
| **Window Effects** | `pawsh.window_effects` | `plugin-window-effects` | OS-native Acrylic/Vibrancy/Transparent/Opaque backdrop modes, live window & chrome opacity sliders, padding, focus glow, dim unfocused panes (`Cmd+Alt+U`). Disabling restores solid opaque mode. |
| **Command Palette** | `pawsh.command_palette` | `plugin-command-palette` | Raycast/Linear-style `560px` Command Palette & Quick Connect modal (`Cmd+K` / `Cmd+Shift+P`) searching all active commands and transport Quick Connect providers. |
| **Motion** | `pawsh.motion` | `plugin-motion` | Easing curves, gliding drawer/modal/popover animations, and 30fps breathing cursor (respects OS `reduce_motion`). Disabling snaps instantly with 530ms low-power binary blink. |

---

## Workspace Architecture

Strict 5-layer acyclic Cargo workspace (`v0.1.0`, Rust edition `2024`):

| Layer | Crates | Role |
| :--- | :--- | :--- |
| **0 — Domain Core** | `crates/pawsh-core` | Zero-UI types: `CompactCell`, `TerminalRow`, `TerminalSnapshot`, `LayoutNode`, `ThemePalette`, `SurfaceStyle`, `SessionTarget`, `SessionTransport`. |
| **1 — Runtime & Contracts** | `crates/pawsh-config`, `crates/pawsh-plugin-api`, `crates/pawsh-term`, `crates/pawsh-ssh` | Atomic config + legacy v0 migration, `PawshPlugin`/`PluginHost`, high-speed VTE + `SessionWorkerHandle`, pure-Rust SSH (zero coupling from Core). |
| **2 — GPUI Primitives** | `crates/pawsh-ui` | `ResolvedTheme` (`[Hsla; 256]` LUT), `MotionPolicy`, `PawshAssets` (39 SVGs), window chrome (`app_id: "pawsh"`), quiet widgets, `UiPlugin` & `UiExtensionRegistry`. |
| **3 — Built-in Plugins** | `plugins/pawsh-plugin-{ssh,split-panes,status-bar,themes,window-effects,command-palette,motion}` | 7 self-contained, independently toggleable plugin crates. |
| **4 — Application Shell** | `crates/pawsh-app` | Thin composition root (`main.rs` ~150 LOC), `TerminalPaneView`, Core Preferences (`Terminal` + `Plugins`), lean `PawshWorkbench`. |

Deep dives:
- [Architecture Overview (`docs/architecture.md`)](docs/architecture.md)
- [Universal Plugin API Guide (`docs/plugin-api.md`)](docs/plugin-api.md)
- [Performance Benchmarks & Stress Tests (`docs/benchmarks.md`)](docs/benchmarks.md)
- [Visual Design Spec (`docs/design-spec.md`)](docs/design-spec.md)

### Performance Highlights (Apple M3 Pro — Before vs. After)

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

## Build, Test & Run

### Prerequisites
- **Rust toolchain:** Rust `1.100.1+` (pinned via [`rust-toolchain.toml`](rust-toolchain.toml)).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Windows:** Visual Studio Build Tools with MSVC C++ workload (zero OpenSSL/libssh2/CMake required).
- **Linux:** Wayland/X11 + Vulkan/fontconfig dev headers (`libxkbcommon-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig1-dev`, `libvulkan-dev`).

### Commands

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# Full build with all 7 built-in plugins
cargo run -p pawsh-app --bin pawsh

# Pure Core-Only runtime mode (all plugins disabled, re-enable anytime in Preferences -> Plugins)
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# Pure Core-Only compile-time build (zero SSH or plugin crates compiled)
cargo run -p pawsh-app --no-default-features --bin pawsh

# Run full workspace test suite & clippy
cargo test --workspace
cargo test -p pawsh-app --no-default-features
cargo clippy --workspace --all-targets -- -D warnings

# Run Criterion benchmarks & release stress tests (see docs/benchmarks.md)
cargo bench -p pawsh-term --bench engine_bench
cargo bench -p pawsh-app --bench render_prep_bench
cargo test --release -p pawsh-term --test stress_tests -- --nocapture --test-threads=1
```

### Startup CLI Flags

| Flag | Owner | Description |
| :--- | :--- | :--- |
| `--cmd <command>` | Core | Run an initial command in the startup local shell. |
| `--no-plugins`, `--safe-mode` | Core | Start in pure Core-only mode with all plugins disabled. |
| `--enable-plugin <id>` | Core | Force a specific plugin ON for this launch. |
| `--disable-plugin <id>` | Core | Force a specific plugin OFF for this launch. |
| `--open-settings` | Core | Open the Preferences slide-over drawer on launch. |
| `--settings-tab <slug>` | Core | Open Preferences directly to a tab (`terminal`, `plugins`, `themes`, `colors`, `acrylic`). |
| `--theme <id>` | `pawsh.themes` | Override active theme on launch. |
| `--backdrop <mode>` / `--opacity <f32>` | `pawsh.window_effects` | Override backdrop mode (`acrylic` / `transparent` / `opaque`) or opacity. |
| `--open-sidebar` / `--no-sidebar` | `pawsh.ssh` | Show or hide the SSH & Sessions sidebar on launch. |
| `--open-quick-connect` | `pawsh.command_palette` | Open the Command Palette & Quick Connect modal on launch. |
| `-h`, `--help` | Core + Plugins | Print Core and registered plugin CLI options and exit. |

---

## Keyboard Shortcuts

On **macOS**, shortcuts use `Cmd` so `Ctrl+A..Z` pass uninterrupted to the shell. On **Windows & Linux**, workspace shortcuts use `Ctrl+Shift` / `Alt`. Plugin shortcuts are dynamically bound ONLY while their owning plugin is active.

| Action | Owner | macOS | Windows / Linux |
| :--- | :--- | :--- | :--- |
| New Local Shell Tab | Core | `Cmd+T` | `Ctrl+Shift+T` |
| Close Tab | Core | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| Next / Previous Tab | Core | `Cmd+]` / `Cmd+[` (`Ctrl+Tab`) | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Jump to Tab 1–9 | Core | `Cmd+1`..`Cmd+9` | `Alt+1`..`Alt+9` |
| Preferences (`Terminal` & `Plugins`) | Core | `Cmd+,` | `Ctrl+,` |
| Font Zoom In / Out / Reset | Core | `Cmd+=` / `Cmd+-` / `Cmd+0` | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| Copy / Paste | Core | `Cmd+C` / `Cmd+V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| Clear Scrollback | Core | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| Scroll Page Up / Down / Bottom | Core | `Shift+PgUp` / `PgDn` / `End` | `Shift+PgUp` / `PgDn` / `End` |
| Quit | Core | `Cmd+Q` | `Ctrl+Shift+Q` |
| Split Right / Down / Zoom / Close Pane | `pawsh.split_panes` | `Cmd+D` / `Cmd+Shift+D` / `Cmd+Shift+Enter` / `Cmd+W` | `Ctrl+Shift+D` / `Ctrl+Shift+E` / `Ctrl+Shift+Enter` / `Ctrl+Shift+W` |
| Command Palette & Quick Connect | `pawsh.command_palette` | `Cmd+K` / `Cmd+Shift+P` | `Ctrl+Shift+K` / `Ctrl+Shift+P` |
| Toggle SSH Sidebar / New Host / Reconnect | `pawsh.ssh` | `Cmd+B` / `Cmd+Shift+H` / `Cmd+Shift+R` | `Ctrl+Shift+B` / `Ctrl+Shift+H` / `Ctrl+Shift+R` |
| Quick Theme Switcher | `pawsh.themes` | `Cmd+Alt+T` | `Ctrl+Alt+T` |
| Cycle Backdrop Mode | `pawsh.window_effects` | `Cmd+Alt+U` | `Ctrl+Alt+U` |

---

## Configuration Location

Human-readable TOML settings and custom themes live in your OS configuration directory (legacy v0 configs auto-migrate cleanly on first launch):

- **macOS:** `~/Library/Application Support/pawsh/`
- **Linux:** `~/.config/pawsh/`
- **Windows:** `%APPDATA%\pawsh\`

Files: `config.toml` and `themes/<theme-id>.toml`.

---

## License

Dual-licensed under `MIT OR Apache-2.0` (see [`Cargo.toml`](Cargo.toml)).
