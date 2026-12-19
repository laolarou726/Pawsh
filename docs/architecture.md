# Pawsh — Architecture, Toolchain & Verified GPUI 0.3 API Guide

> **Document Owner:** `architect`
> **Companion Spec:** [`docs/design-spec.md`](./design-spec.md) (owned by `ux-designer`)
> **Target Platforms:** macOS (arm64 / x86_64), Windows 10/11 (x86_64 / arm64), Linux (Wayland & X11)

---

## 1. Rust Toolchain & Environment Setup

### Verified Toolchain (Installed & Tested on this Machine)

| Component | Version | Binary Path |
| :--- | :--- | :--- |
| `rustc` | `1.100.1 (20ddd0171 2026-11-25)` | `/Users/paullrluo/.cargo/bin/rustc` |
| `cargo` | `1.100.1 (3acc79c0c 2026-11-05)` | `/Users/paullrluo/.cargo/bin/cargo` |
| `clippy` | `0.1.100 (20ddd01716 2026-11-25)` | `/Users/paullrluo/.cargo/bin/cargo-clippy` |
| `rustfmt` | `1.11.0-stable (20ddd01716 2026-11-25)` | `/Users/paullrluo/.cargo/bin/rustfmt` |
| `rustup` | `1.29.4` (default toolchain `1.100.1-aarch64-apple-darwin`) | `/Users/paullrluo/.cargo/bin/rustup` |

### Exact PATH & Cargo Instructions for All Swarm Workers

Every worker shell should ensure `~/.cargo/bin` is on `PATH` before running Cargo commands:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd /Users/paullrluo/GitHub/Pawsh
cargo check --workspace
cargo test --workspace
```

**Important Workspace Configuration Already Checked In:**
- [`rust-toolchain.toml`](../rust-toolchain.toml) pins `channel = "1.100.1"` with `clippy` and `rustfmt` components so all invocations resolve to the verified intact toolchain.
- [`.cargo/config.toml`](../.cargo/config.toml) sets `[http] multiplexing = false` so crates.io sparse index fetches do not stall over local TUN/proxy connections.
- `gpui_platform` enables the **`runtime_shaders`** feature on macOS/iOS, compiling GPUI's Metal shaders at runtime via Apple's Metal framework without requiring an offline `xcrun metal` / Metal Toolchain download.

---

## 2. Pinned Cross-Platform Crate Versions

All workspace dependencies are pinned in [`Cargo.toml`](../Cargo.toml) and verified via `Cargo.lock` + `cargo check --workspace` + `cargo test --workspace`.

| Layer | Crate | Pinned Spec | Locked Version | Cross-Platform Rationale |
| :--- | :--- | :--- | :--- | :--- |
| **UI Core** | `gpui` | `"0.3.0"` | `0.3.0` | Zed's GPU-accelerated Rust UI framework (Metal on macOS, DirectX/Blade on Windows, Vulkan/wgpu on Linux). |
| **UI Platform** | `gpui_platform` | `"0.3.0"` (`font-kit`, `runtime_shaders`, `wayland`, `x11`) | `0.3.0` | Required in GPUI 0.3 split architecture; `font-kit` enables macOS CoreText text rendering, `runtime_shaders` compiles Metal shaders at runtime, and `wayland`/`x11` cover Linux. |
| **VT / ANSI Emulation** | `alacritty_terminal` | `"0.26.0"` | `0.26.0` | Battle-tested xterm-256color, truecolor, alt-screen, scrollback, wide-char, selection, and DEC mode state machine (pure Rust). |
| **VT Parser** | `vte` | `"0.15.0"` | `0.15.0` | Zero-allocation ANSI escape sequence parser paired with `alacritty_terminal`. |
| **Local PTY** | `portable-pty` | `"0.9.0"` | `0.9.0` | Unified PTY spawning & resizing across macOS (`openpty`), Linux (`openpty`), and Windows (`ConPTY`). |
| **Async SSH** | `russh` | `"0.66.2"` (`default-features = false`, `ring` + full ciphers/kex/keys) | `0.66.2` | Pure-Rust + `ring` async SSH2 client/agent/channel stack. **Explicitly disables `aws-lc-rs`** so builds never require CMake, NASM, OpenSSL, or `libssh2` on Windows/macOS/Linux. |
| **SSH Keys & Fingerprints** | `ssh-key` | `"0.7.0"` (`ed25519`, `rsa`, `ecdsa`, `encryption`, `sha2`) | `0.7.0` | Matches `russh 0.66.2`'s internal `ssh-key` version; parses OpenSSH private/public keys, `known_hosts`, and SHA-256 fingerprints. |
| **Async Runtime** | `tokio` | `"1.54"` (`rt-multi-thread`, `sync`, `net`, `time`, `io-util`, `fs`, `process`) | `1.54.2` | Drives `russh` networking, PTY reader/writer bridge channels, keepalives, and debounced config persistence. |
| **Config & Serialization** | `serde`, `serde_json`, `toml`, `dirs` | `1.0`, `1.0`, `1.2`, `7.0` | `1.0.230`, `1.0.157`, `1.2.3+spec-1.1.0`, `7.0.0` | Human-readable TOML config & themes, JSON theme import/export, OS-standard config paths. |
| **Utilities** | `anyhow`, `thiserror`, `tracing`, `tracing-subscriber`, `parking_lot`, `async-trait`, `bitflags`, `uuid`, `futures` | `1.0`, `2.0`, `0.1`, `0.3`, `0.12`, `0.1`, `2.6`, `1.11`, `0.3` | Locked in `Cargo.lock` | `parking_lot = "0.12"` intentionally matches `gpui 0.3` and `alacritty_terminal 0.26` to prevent duplicate crate builds. |

> **Edition:** Workspace uses Rust **`edition = "2024"`** (required for ergonomic `async move |cx| ...` closures in GPUI 0.3).

---

## 3. Workspace Structure & Disjoint Phase 2 Ownership Boundaries

```text
/Users/paullrluo/GitHub/Pawsh
├── .cargo/config.toml                  # Shared cargo HTTP setting (multiplexing = false)
├── rust-toolchain.toml                 # Pinned Rust 1.100.1 toolchain
├── Cargo.toml                          # Workspace manifest & pinned dependency table
├── Cargo.lock                          # Verified lockfile
├── docs/
│   ├── architecture.md                 # Owned by architect (this file)
│   └── design-spec.md                  # Owned by ux-designer (read-only for implementers)
└── crates/
    ├── pawsh-core/                     # Shared zero-UI domain types & traits (COMPLETE)
    │   └── src/
    │       ├── lib.rs
    │       ├── id.rs                   # SessionId, PaneId, TabId, ProfileId
    │       ├── color.rs                # RgbColor (#RRGGBB serde), ColorSpec, xterm-256 resolver
    │       ├── session.rs              # ConnectionTarget, SshProfile, SshAuthMethod, HostKeyPrompt, AuthPrompt, SessionEvent
    │       ├── terminal.rs             # TerminalSize, TerminalCell, CellFlags, TerminalSnapshot, CursorState, TerminalInputEvent
    │       ├── layout.rs               # SplitDirection (Horizontal=left|right, Vertical=top/bottom), LayoutNode
    │       └── transport.rs            # SessionTransport async trait, TransportError
    │
    ├── pawsh-config/                   # Phase 2 Owner: config-theme worker
    │   └── src/
    │       ├── lib.rs
    │       ├── model.rs                # AppConfig, Theme, ThemeColors, AnsiPalette, BackdropMode, AcrylicSettings, TerminalSettings, SshHostConfig
    │       ├── registry.rs             # ThemeRegistry (all 8 curated themes + duplicate/import/export)
    │       └── store.rs                # ConfigStore (load/save config.toml & themes/*.toml)
    │
    ├── pawsh-term/                     # Phase 2 Owner: term-engine worker
    │   └── src/
    │       ├── lib.rs
    │       ├── engine.rs               # TerminalEngine (alacritty_terminal + vte + scrollback + selection + input encoding)
    │       └── pty.rs                  # LocalPtyTransport (portable-pty implementing SessionTransport)
    │
    ├── pawsh-ssh/                      # Phase 2 Owner: ssh-client worker
    │   └── src/
    │       ├── lib.rs
    │       ├── transport.rs            # SshTransport (russh implementing SessionTransport)
    │       ├── ssh_config.rs           # SshConfigLoader (~/.ssh/config parser)
    │       ├── known_hosts.rs          # KnownHostsStore (~/.ssh/known_hosts SHA-256 verification & append)
    │       └── prompts.rs              # SshPromptBroker (oneshot bridge for host-key & auth prompts)
    │
    └── pawsh-app/                      # GPUI Desktop Application (binary: `pawsh`)
        └── src/
            ├── main.rs                 # App entrypoint, WindowOptions, global actions & keybindings (Integrator)
            ├── state.rs                # PawshState, WorkspaceTab, SessionViewState, ActiveModal (Integrator)
            ├── window_effects.rs       # OS acrylic/vibrancy/mica hooks & WindowBackgroundAppearance mapping
            ├── theme_runtime.rs        # ResolvedTheme (live Hsla/Rgba computation from Theme + AcrylicSettings)
            ├── terminal_canvas.rs      # Custom gpui::Element batched terminal grid canvas + selection/scroll/keys
            ├── chrome/                 # Titlebar, glass tab bar, split pane container, status bar
            │   └── mod.rs
            ├── settings/               # Right-docked Live Theme & Color Settings slide-over
            │   └── mod.rs
            └── ssh_ui/                 # Collapsible SSH sidebar, Add/Edit host modal, Quick Connect, Auth/HostKey modals
                └── mod.rs
```

### Parallel Ownership Contract (Zero File Collisions)

| Phase 2 Worker | Owned Paths (Exclusive Write Access) | Must NOT Edit |
| :--- | :--- | :--- |
| **`config-theme`** | `crates/pawsh-config/**` | `crates/pawsh-core/**`, `crates/pawsh-term/**`, `crates/pawsh-ssh/**`, `crates/pawsh-app/**` |
| **`term-engine`** | `crates/pawsh-term/**` | `crates/pawsh-core/**`, `crates/pawsh-config/**`, `crates/pawsh-ssh/**`, `crates/pawsh-app/**` |
| **`ssh-client`** | `crates/pawsh-ssh/**` | `crates/pawsh-core/**`, `crates/pawsh-config/**`, `crates/pawsh-term/**`, `crates/pawsh-app/**` |
| **`ui-canvas`** | `crates/pawsh-app/src/terminal_canvas.rs`, `crates/pawsh-app/src/window_effects.rs`, `crates/pawsh-app/src/theme_runtime.rs` | `chrome/`, `settings/`, `ssh_ui/`, `main.rs`, `state.rs` |
| **`ui-chrome`** | `crates/pawsh-app/src/chrome/**` | `settings/`, `ssh_ui/`, `terminal_canvas.rs`, `main.rs`, `state.rs` |
| **`ui-settings`** | `crates/pawsh-app/src/settings/**` | `chrome/`, `ssh_ui/`, `terminal_canvas.rs`, `main.rs`, `state.rs` |
| **`ui-ssh`** | `crates/pawsh-app/src/ssh_ui/**` | `chrome/`, `settings/`, `terminal_canvas.rs`, `main.rs`, `state.rs` |
| **Integrator** (Phase 3) | `crates/pawsh-app/src/main.rs`, `crates/pawsh-app/src/state.rs`, `Cargo.toml` (only if needed) | Wires Tokio runtime + session controller + all UI modules together |

> **Contract Stability Rule:** Public types in `crates/pawsh-core` are frozen for Phase 2 so all workers compile against the exact same traits and structs simultaneously. If any additive field is required, coordinate through `@coordinator` before changing `pawsh-core`.

---

## 4. Verified GPUI 0.3.0 API Cheat Sheet

Every signature below was extracted directly from `gpui 0.3.0` / `gpui_platform 0.3.0` and **verified by compiling `crates/pawsh-app`**.

### 4.1 Application Bootstrap (BREAKING CHANGE vs GPUI 0.2!)

In GPUI 0.3.0, platform creation lives in `gpui_platform::application()` (there is no `gpui::Application::new()`):

```rust
use gpui::{App, QuitMode};

gpui_platform::application()
    .with_quit_mode(QuitMode::LastWindowClosed)
    .run(|cx: &mut App| {
        // bind keys, open windows, cx.activate(true)
    });
```

### 4.2 Opening a Frameless Blurred Window (ASYNC in GPUI 0.3!)

`App::open_window` returns `Task<anyhow::Result<WindowHandle<V>>>` (it is async — spawn and `.await` or `.detach()`):

```rust
pub fn open_window<V: 'static + Render>(
    &mut self,
    options: WindowOptions,
    build_root_view: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<anyhow::Result<WindowHandle<V>>>
```

Verified `WindowOptions` & `TitlebarOptions` usage (`crates/pawsh-app/src/main.rs`):

```rust
let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);
let options = WindowOptions {
    window_bounds: Some(WindowBounds::Windowed(bounds)),
    titlebar: Some(TitlebarOptions {
        title: Some("Pawsh".into()),
        appears_transparent: true,
        traffic_light_position: Some(point(px(14.0), px(12.0))),
    }),
    window_background: WindowBackgroundAppearance::Blurred,
    window_decorations: Some(WindowDecorations::Client),
    window_min_size: Some(size(px(720.0), px(480.0))),
    app_owns_titlebar_drag: true, // Prevents macOS 27 double-click delay on custom titlebars
    focus: true,
    show: true,
    ..Default::default()
};

let opening = cx.open_window(options, |window, cx| {
    cx.new(|cx| PawshApp::new(window, cx))
});
cx.spawn(async move |cx| {
    if let Err(err) = opening.await {
        tracing::error!(?err, "failed to open window");
        cx.update(|cx| cx.quit());
    }
})
.detach();
```

### 4.3 `WindowBackgroundAppearance` Variants & Live Updates

```rust
pub enum WindowBackgroundAppearance {
    Opaque,
    Transparent,
    Blurred,          // macOS NSVisualEffectView, Windows DWM Acrylic, Linux blur
    MicaBackdrop,     // Windows 11 Mica
    MicaAltBackdrop,  // Windows 11 Mica Alt
}

// Live mutation without recreating the window:
window.set_background_appearance(WindowBackgroundAppearance::Blurred);
```

### 4.4 `Entity<T>`, `Context<T>`, `Render`, and Listeners

```rust
impl Render for MyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_my_action))
            .on_click(cx.listener(|this, _event, window, cx| {
                // mutate `this`, then trigger re-render:
                cx.notify();
            }))
    }
}
```

- Creating an entity: `let entity: Entity<T> = cx.new(|cx: &mut Context<T>| T::new(cx));`
- Updating an entity: `entity.update(cx, |this, cx| { ...; cx.notify(); })`
- Reading an entity: `entity.read(cx)`
- Focusing: `let fh = cx.focus_handle(); fh.focus(window, cx);`

### 4.5 Async Tasks (`AsyncFnOnce` in GPUI 0.3!)

GPUI 0.3 uses Rust 2024 `AsyncFnOnce` closures (note `async move |cx|` instead of `|cx| async move`):

```rust
// On App:
cx.spawn(async move |cx: &mut AsyncApp| {
    cx.update(|cx: &mut App| { /* ... */ });
}).detach();

// On Context<T> (auto-captures WeakEntity<T>):
cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
    let _ = this.update(cx, |view, cx| {
        cx.notify();
    });
}).detach();

// On Window:
window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
    let _ = cx.update(|window, app| { /* ... */ });
}).detach();
```

> **Bridging Tokio + GPUI:** Run a dedicated `tokio::runtime::Runtime` (in `Arc<Runtime>` stored on app state or global) for `russh` TCP/SSH I/O and `portable-pty` reader channels. Forward `tokio::sync::mpsc::UnboundedReceiver<SessionEvent>` updates into GPUI by polling/receiving on a GPUI `cx.spawn` task (or via `async_channel` / `futures::StreamExt` bridge) and calling `this.update(cx, |view, cx| cx.notify())` so GPUI repaints cleanly on the UI thread without blocking Metal/DirectX/Vulkan frames.

### 4.6 Custom `Element` Trait (for `terminal_canvas.rs`)

Exact `gpui 0.3.0` trait methods (`gpui-0.3.0/src/element.rs`):

```rust
pub trait Element: 'static + Sized {
    type RequestLayoutState: 'static;
    type PrepaintState: 'static;

    fn id(&self) -> Option<ElementId>;
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>>;

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState);

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState;

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    );
}
```

> **Terminal Rendering Tip:** Inside `paint`, batch contiguous background cells of identical resolved color into single `window.paint_quad(fill(bounds, color))` calls, shape each row's visible runs via `window.text_system().shape_line(...)`, and paint glyphs directly. Because `TerminalCell` stores `ColorSpec` (symbolic `DefaultFg`/`DefaultBg`/`Indexed(u8)`/`Rgb`), changing a theme or palette swatch immediately recolors all visible cells on the next `paint()` frame with zero `TerminalEngine` re-parsing.

### 4.7 Actions & Keybindings

```rust
use gpui::{actions, KeyBinding};

actions!(pawsh, [Quit, ToggleSettings, ToggleQuickConnect, ToggleSidebar, DismissOverlay]);

// Register in App startup:
cx.bind_keys([
    KeyBinding::new("cmd-,", ToggleSettings, None),
    KeyBinding::new("cmd-k", ToggleQuickConnect, Some("PawshWorkspace")),
]);
```

- Attach `.key_context("PawshWorkspace")` on root containers so context-scoped bindings work cleanly.
- Use `#[cfg(target_os = "macos")]` (`cmd-...`) vs `#[cfg(not(target_os = "macos"))]` (`ctrl-shift-...` / `alt-...`) per [`docs/design-spec.md` §5](./design-spec.md) to never hijack raw `Ctrl+A..Z` terminal control codes on Windows/Linux.

---

## 5. Cross-Platform Acrylic, Vibrancy & Blur Strategy

All platform compositing lives in `crates/pawsh-app/src/window_effects.rs` paired with `theme_runtime.rs` (Z0–Z5 alpha stack defined in `docs/design-spec.md` §1.1).

| Platform | `BackdropMode::Acrylic` | `BackdropMode::Transparent` | `BackdropMode::Opaque` | Light/Dark Theme Sync |
| :--- | :--- | :--- | :--- | :--- |
| **macOS** | `WindowBackgroundAppearance::Blurred` — GPUI's `gpui_platform_macos` installs a full-bounds `NSVisualEffectView` subview below the Metal layer and sets `NSWindow.isOpaque = false` + `0.0001` alpha clear color to preserve native window shadows. | `WindowBackgroundAppearance::Transparent` — removes `NSVisualEffectView` while keeping alpha-composited Metal surface and shadow intact. | `WindowBackgroundAppearance::Opaque` — solid Metal surface, `alpha = 1.0`. | Sync `NSWindow.appearance` (`NSAppearanceNameVibrantDark` / `NSAppearanceNameVibrantLight`) when `theme.is_light` toggles so vibrancy tint matches light acrylic themes like Catppuccin Latte. |
| **Windows 10/11** | `WindowBackgroundAppearance::Blurred` (DWM Acrylic / TransientWindow) — GPUI's `gpui_platform_windows` configures DWM backdrop; optionally supports `WindowBackgroundAppearance::MicaBackdrop` / `MicaAltBackdrop` on Windows 11 22H2+ or `DwmSetWindowAttribute` (`DWMWA_SYSTEMBACKDROP_TYPE`, `DWMWA_USE_IMMERSIVE_DARK_MODE`) via `windows-sys` if fine-grained DWM attributes are needed. | `WindowBackgroundAppearance::Transparent` — DirectComposition alpha surface without DWM blur pass. | `WindowBackgroundAppearance::Opaque` — solid DWM frame, `alpha = 1.0`. | Sync `DWMWA_USE_IMMERSIVE_DARK_MODE` to `!theme.is_light` so window borders/shadows match dark/light themes. |
| **Linux (Wayland & X11)** | `WindowBackgroundAppearance::Blurred` — GPUI creates an ARGB alpha-capable surface (`wgpu` / Vulkan) and requests compositor blur where supported (e.g. KDE Plasma KWin `org_kde_kwin_blur_manager`, Hyprland blur rules). Gracefully degrades to clean tinted translucency on compositors without a blur protocol. | `WindowBackgroundAppearance::Transparent` — ARGB translucent surface with higher chrome opacity floor (`>= 0.72` per design spec). | `WindowBackgroundAppearance::Opaque` — fully opaque surface (`alpha = 1.0`). | Purely shader/theme driven via `ResolvedTheme` alpha formulas. |

### Window Chrome Geometry Invariants

- Fixed **`38px`** custom titlebar height on all platforms (`appears_transparent: true`, `WindowDecorations::Client`).
- **macOS:** `78px` left padding for native traffic lights (`traffic_light_position: (14px, 12px)`), `0px` right window buttons.
- **Windows:** `36px` left brand inset, `138px` right Fluent Min/Max/Close controls.
- **Linux:** `36px` left brand inset, `100px` right CSD controls (auto-hidden when SSD decorations are forced by WM).
- Custom drag region uses GPUI's `WindowControlArea::Drag` / `window.start_window_move()` combined with `app_owns_titlebar_drag: true`.

---

## 6. Data Flow & Concurrency Architecture

```text
  [GPUI Main Thread / Render Loop]
   ├── PawshApp (Entity<PawshApp>)
   │    ├── PawshState (tabs, LayoutNode splits, sessions, modals, AppConfig, ThemeRegistry)
   │    ├── ResolvedTheme (recomputed synchronously on any theme/color/opacity edit → 0ms live preview)
   │    └── TerminalCanvas (reads TerminalSnapshot, paints batched quads + shaped text lines)
   │
   │  UI input (KeyDown / Paste / Mouse / Resize)           SessionEvent stream (Output / State / Prompts)
   ▼                                                        ▲
  [SessionController / Async Bridge]                        │
   ├── TerminalEngine (parking_lot::Mutex<TerminalEngine>) ◄┘  processes Output bytes → updates snapshot
   ├── Arc<dyn SessionTransport>
   │    ├── LocalPtyTransport (portable-pty blocking reader/writer threads → tokio mpsc)
   │    └── SshTransport (russh client on Tokio multi-thread runtime → tokio mpsc + SshPromptBroker)
   └── Debounced ConfigStore writer (250ms debounce → atomic TOML persistence)
```

This separation ensures:
1. **Zero UI jank:** Heavy SSH encryption, PTY I/O, and VT parsing never block GPUI's main render thread.
2. **Instant theme/color live preview:** Mutating `Theme` or `AcrylicSettings` updates `ResolvedTheme` and calls `cx.notify()` synchronously on the same frame while `ConfigStore` saves on a 250ms debounce.
3. **Non-blocking SSH security prompts:** `SshTransport` emits `SessionEvent::HostKeyChallenge` or `SessionEvent::AuthChallenge` and awaits a `oneshot::Receiver` inside `SshPromptBroker`; other tabs and split panes remain 100% responsive while the Z5 modal awaits user input.
