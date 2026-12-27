# Pawsh Accessibility Guide

Pawsh is designed to be operable end-to-end with a keyboard, legible in High-Contrast and scaled-UI environments, and compatible with native desktop assistive technologies on **macOS (VoiceOver)**, **Windows (NVDA / Narrator)**, and **Linux (Orca / AT-SPI2)** — using a 100% pure-Rust accessibility stack with zero C/CMake or `libdbus` dependencies.

---

## 1. Architecture

Pawsh combines **semantic tree modeling**, **AccessKit (`accesskit 0.24`) tree synchronization**, **deterministic modal focus trapping**, and **native OS notification bridges**:

```text
┌───────────────────────────────────────────────────────────────────────────┐
│ Pawsh Workbench & Terminal Panes (crates/pawsh-app, crates/pawsh-components)
│  ├─ Interactive controls: Button, IconButton, TextInput, Switch, Checkbox,
│  │  Slider, SegmentedControl, TabPill, NavRailItem, Modal
│  │  (GPUI .role / .aria_* + WCAG focus rings)
│  └─ TerminalPaneView: live snapshot, cursor, selection, Vi/Hints, OSC 133
└───────────────┬───────────────────────────────────────────┬───────────────┘
                │                                           │
                ▼                                           ▼
┌────────────────────────────────────┐      ┌───────────────────────────────┐
│ GPUI 0.3.0 Live Window AccessKit   │      │ Pawsh A11yController          │
│  ├─ Per-frame AccessKit tree       │      │  ├─ A11yTree (diff + validate)│
│  ├─ Terminal synthetic TextRuns    │      │  ├─ FocusTrapManager (stack)  │
│  │  (populate_gpui_terminal_subtree│      │  ├─ TerminalA11yAdapter       │
│  │   when window.is_a11y_active()) │      │  │  (UTF-8/UTF-16 index,      │
│  └─ Platform AccessKit adapters:   │      │  │   throttled live queue)    │
│     • accesskit_macos              │      │  ├─ AccessKitBridge           │
│     • accesskit_windows            │      │  │  (full + incremental diffs,│
│     • accesskit_unix               │      │  │   ActionRequest decoder)   │
└───────────────┬────────────────────┘      │  └─ PlatformA11yBridge:       │
                │                           │     • macOS: NSAccessibility  │
                │                           │     • Windows: UIA + WinEvent │
                │                           │     • Linux: pure-Rust AT-SPI2│
                ▼                           └───────────────┬───────────────┘
┌───────────────────────────────────────────────────────────┴───────────────┐
│ OS Assistive Technologies: VoiceOver (macOS) · NVDA/Narrator (Win) · Orca │
└───────────────────────────────────────────────────────────────────────────┘
```

### Module Layout

| Module | Responsibility |
| --- | --- |
| `crates/pawsh-ui/src/a11y/tree.rs` | Validated `A11yTree`, 17 semantic `A11yRole` variants, `A11yState`, `A11yBounds`, `A11yLivePoliteness`, and deterministic incremental `A11yTreeUpdate` diffs. |
| `crates/pawsh-ui/src/a11y/focus.rs` | `FocusTrapManager`: deterministic `Tab` / `Shift+Tab` traversal, WAI-ARIA roving `tabindex` (`Left`/`Right`/`Up`/`Down`/`Home`/`End`), disabled-item skipping, and nested modal focus-trap stack with exact focus restoration on close / `Escape`. |
| `crates/pawsh-ui/src/a11y/terminal_adapter.rs` | `TerminalA11yAdapter` & `TerminalTextIndex`: bidirectional `(row, col) <-> char / UTF-16` offset mapping (ASCII, CJK wide cells, combining zero-width marks, UTF-16 surrogate-pair emoji), cursor/hyperlink/mode summaries, and bounded throttled/deduplicated bilingual live announcements (`en` / `zh-CN`). |
| `crates/pawsh-ui/src/a11y/accesskit_bridge.rs` | `AccessKitBridge`: maps every `A11yRole`, `A11yState`, `A11yAction`, bounds, label, description, shortcut, live-region politeness, and terminal viewport lines (`Role::Terminal` + synthetic `Role::TextRun` children with UTF-8 `character_lengths`, `word_starts`, and `TextSelection` caret/selection) into validated `accesskit::TreeUpdate` snapshots and decodes incoming `accesskit::ActionRequest`s. Also exposes `populate_gpui_terminal_subtree` for GPUI 0.3's live `A11ySubtreeBuilder`. |
| `crates/pawsh-ui/src/a11y/atspi_dbus.rs` | 100% pure-Rust Little-Endian D-Bus v1 wire encoder/decoder, SASL `EXTERNAL` auth, `org.freedesktop.DBus.Hello`, `org.a11y.Bus.GetAddress`, and AT-SPI2 `siiva{sv}` event framing (compiled & unit-tested on all operating systems). |
| `crates/pawsh-ui/src/a11y/platform_linux.rs` | Off-UI-thread Linux AT-SPI2 D-Bus emitter using a bounded `sync_channel(256)` (`try_send`, never blocks UI). Discovers the AT-SPI bus via `$AT_SPI_BUS_ADDRESS`, `$XDG_RUNTIME_DIR/at-spi/bus*`, or `org.a11y.Bus.GetAddress` on the session bus; emits `StateChanged:focused`, `TextCaretMoved`, `TextSelectionChanged`, `TextChanged:insert`, `Announcement`, `Window.Activate`, `ChildrenChanged`, and `PropertyChange`; degrades gracefully with zero panics in headless/CI environments. |
| `crates/pawsh-ui/src/a11y/platform_macos.rs` | macOS AppKit FFI bridge posting `AXAnnouncementRequested` (with `AXPriorityKey`), `AXFocusedUIElementChanged`, `AXTitleChanged`, `AXValueChanged`, `AXSelectedTextChanged`, `AXLayoutChanged`, and `AXMainWindowChanged` gated on `NSWorkspace.sharedWorkspace.isVoiceOverEnabled`. |
| `crates/pawsh-ui/src/a11y/platform_windows.rs` | Windows bridge combining `NotifyWinEvent` (`OBJECT_FOCUS`, `NAMECHANGE`, `VALUECHANGE`, `TEXTSELECTIONCHANGED`, `REORDER`, `LIVEREGIONCHANGED`, `SYSTEM_FOREGROUND`) with dynamic `uiautomationcore.dll` probing (`UiaClientsAreListening`, `UiaHostProviderFromHwnd`, `UiaRaiseNotificationEvent`, `UiaRaiseAutomationEvent`). |
| `crates/pawsh-ui/src/a11y/i18n.rs` | Compile-time checked bilingual (`en` + `zh-CN`) accessibility catalog (`A11yKey`, `a11y.*` namespace). |
| `crates/pawsh-components/src/a11y.rs` | WCAG 2.1 SC 1.4.11 (`>= 3.0:1`) and High-Contrast (`>= 4.5:1`) focus-ring resolver (`resolve_focus_ring_color`, `resolve_outline_focus_ring_color`, `focus_ring_style`, `focus_ring_overlay`) and keyboard activation/roving helpers. |
| `crates/pawsh-app/src/workbench/a11y.rs` | Workbench chrome landmarks, deterministic modal focus scopes (`Settings`, `Plugin Overlay`, `Close Confirm`, `Command Guard`, `Paste Confirm`, `Profile Editor`, `History Search`, `Clear History Confirm`, `MCP Approval`, `Transfer Modal`), and recovery alert synchronization. |

### GPUI 0.3.0 Integration Boundaries (Honest Scope)

Understanding what GPUI 0.3.0 provides natively versus what Pawsh's platform bridges supply avoids duplicate work and clarifies exact OS behavior:

1. **What GPUI 0.3.0 (`gpui-kit 1.1.0`) handles natively**:
   - GPUI initializes per-window AccessKit 0.24 adapters (`accesskit_macos::SubclassingAdapter` on macOS, `accesskit_windows::Adapter` on Windows, `accesskit_unix::Adapter` on Linux X11 and Wayland) and calls `Window::is_a11y_active()` to gate per-frame tree construction.
   - Interactive GPUI elements with `.id(...)` + `.role(...)` + `.aria_*` automatically appear in the native window's AccessKit tree, and `StatefulInteractiveElement::a11y_synthetic_children(...)` lets `TerminalPaneView` attach synthetic `Role::TextRun` children, `TextSelection`, and `Live::Polite` directly inside GPUI's live tree when an assistive technology client connects.
   - GPUI routes incoming `accesskit::ActionRequest`s (`Click`, `Focus`, `Blur`, and custom `.on_a11y_action(...)` listeners) back to window elements.
2. **Where Pawsh's direct platform bridges complement GPUI**:
   - **Imperative live-region speech announcements**: GPUI does not expose a window-level `announce(message, politeness)` API for asynchronous terminal events (OSC 133 command completion, OSC 9/99/777 notifications, Copy/Vi & Quick Select Hints mode transitions, bounded output deltas, PROD Dangerous-Command Guard alerts, and Multi-Line Paste confirmations). Pawsh delivers these directly via `NSAccessibilityPostNotificationWithUserInfo(AXAnnouncementRequested)` (macOS), `UiaRaiseNotificationEvent` (Windows), and `org.a11y.atspi.Event.Object.Announcement` (Linux), while also mirroring them into `AccessKitBridge`'s synthetic live-region node.
   - **Modal focus-trap stack & keyboard focus rings**: Pawsh's workbench routes `Tab` / `Shift+Tab` / `Escape` / `Arrow` keys deterministically through `FocusTrapManager` so nested modals (e.g., Preferences -> Local Profile Appearance Editor, or Preferences -> Close Confirm) trap focus cleanly and restore the exact previously focused element on dismissal, even for custom-painted GPUI modals and plugin Z5 overlays.
   - **Zero-overhead standby**: When no screen reader is listening (`!ctrl.is_active()` and `!window.is_a11y_active()`), terminal snapshot indexing, announcement queueing, and platform event emission short-circuit with zero per-frame allocations.

---

## 2. Keyboard-Only Navigation Cheatsheet

All default shortcuts can be inspected and rebound in **Preferences -> Keybindings** (`Cmd+,` on macOS, `Ctrl+,` on Windows/Linux).

### Global & Window

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Open / Close Preferences | `Cmd+,` | `Ctrl+,` |
| Command Palette | `Cmd+K` | `Ctrl+Shift+K` |
| Keyboard Shortcuts HUD | `Cmd+/` | `Ctrl+Alt+/` |
| New Window | `Cmd+N` | `Ctrl+Shift+N` |
| Toggle Quake Visor Window | `` Ctrl+` `` | `` Ctrl+` `` |
| Toggle Always on Top | `Cmd+Option+P` | `Ctrl+Alt+P` |
| Quit Pawsh | `Cmd+Q` | `Ctrl+Shift+Q` |
| Dismiss active menu / popover / modal / settings | `Escape` | `Escape` |

### Tabs & Profiles

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| New Local Terminal Tab | `Cmd+T` | `Ctrl+Shift+T` |
| Open Folder in New Tab | `Cmd+Shift+O` | `Ctrl+Shift+O` |
| Open Local Profile 1–9 | `Cmd+Option+1` … `9` | `Ctrl+Shift+1` … `9` |
| Reopen Closed Tab | `Cmd+Shift+T` | `Alt+Shift+T` |
| Close Current Tab (or Pane) | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Alt+W` |
| Next Tab | `Cmd+]` or `Ctrl+Tab` | `Ctrl+Tab` or `Ctrl+PageDown` |
| Previous Tab | `Cmd+[` or `Ctrl+Shift+Tab` | `Ctrl+Shift+Tab` or `Ctrl+PageUp` |
| Jump directly to Tab 1–9 | `Cmd+1` … `9` | `Alt+1` … `9` |

### Split Panes (`pawsh.split_panes`)

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Split Right | `Cmd+D` | `Ctrl+Shift+D` |
| Split Down | `Cmd+Shift+D` | `Ctrl+Shift+E` |
| Toggle Pane Zoom | `Cmd+Shift+Enter` | `Ctrl+Shift+Enter` |
| Focus Next / Previous Pane | `Cmd+Option+Right` / `Left` | `Ctrl+Alt+Right` / `Left` |
| Focus Pane Directionally | `Ctrl+Shift+Arrow` | `Ctrl+Shift+Arrow` |
| Resize Active Pane | `Option+Shift+Arrow` | `Alt+Shift+Arrow` |
| Equalize Pane Splits | `Cmd+Option+=` | `Ctrl+Alt+=` |

### Terminal Navigation, Selection & Modes

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Copy Selection / Paste Clipboard | `Cmd+C` / `Cmd+V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` (or `Ctrl+Insert` / `Shift+Insert`) |
| Select All / Clear Scrollback | `Cmd+Shift+A` / `Cmd+Shift+L` | `Ctrl+Shift+A` / `Ctrl+Shift+L` |
| Scroll Page Up / Down / Bottom | `Shift+PageUp` / `PageDown` / `End` | `Shift+PageUp` / `PageDown` / `End` |
| Jump to Previous / Next Prompt (OSC 133) | `Cmd+Up` / `Cmd+Down` | `Ctrl+Alt+Up` / `Ctrl+Alt+Down` |
| Select Last Command Output | `Cmd+Option+A` | `Ctrl+Alt+A` |
| Find in Terminal (`pawsh.search`) | `Cmd+F` (`Cmd+G` / `Cmd+Shift+G`) | `Ctrl+Shift+F` (`F3` / `Shift+F3`) |
| Fuzzy Command History (`Ctrl+R`) | `Ctrl+R` | `Ctrl+R` |
| Font Zoom In / Out / Reset | `Cmd+=` / `Cmd+-` / `Cmd+0` | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |

### Sidebars & Drawers

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| Toggle SSH Hosts Sidebar (`pawsh.ssh`) | `Cmd+B` | `Ctrl+Shift+B` |
| Quick Connect SSH Host | `Cmd+Shift+H` | `Ctrl+Shift+H` |
| Recent SSH Sessions | `Cmd+Shift+R` | `Ctrl+Shift+R` |
| Toggle SFTP File Drawer (`pawsh.sftp`) | `Cmd+Shift+E` | `Ctrl+Alt+E` |

### Modals, Preferences & Command Palette

| Context | Keys | Behavior |
| --- | --- | --- |
| **All Blocking Modals** (`Preferences`, `Close Confirm`, `Command Guard`, `Paste Confirm`, `Profile Editor`, `History Search`, `Clear History`, `MCP Approval`, `Transfer Modal`, `Plugin Z5 Overlays`) | `Tab` / `Shift+Tab` | Cycles deterministically across enabled controls strictly inside the modal (focus is trapped; disabled controls are skipped). |
| **All Blocking Modals** | `Escape` | Dismisses the top-most modal and restores keyboard focus to the exact element that was focused before it opened (including across nested modals). |
| **Buttons & Checkboxes inside Modals** | `Enter` / `Space` | Activates the focused button or toggles the focused checkbox. Safety modals (`MCP Approval`, `Command Guard`, `Paste Confirm`) never auto-confirm a disabled or unfocused destructive action. |
| **Preferences Modal** | `Cmd+F` / `Ctrl+F` | Focuses global Preferences search across all Core & active Plugin settings. |
| **Preferences Left Navigation Rail** | `Tab` to rail, then `Up` / `Down` / `Home` / `End` | Switches between Preferences tabs in rail display order with a visible WCAG focus ring on the active tab item. |
| **Preferences Close Button** | `Tab` to Close, then `Enter` / `Space` | Closes Preferences and restores focus to the active terminal pane. |
| **Command Palette** | Type to filter, `Up` / `Down`, `Enter`, `Escape` | Fuzzy-searches all registered Core & Plugin commands and runs the highlighted entry. |
| **Sliders & Segmented Controls** | `Left` / `Right` (`Up` / `Down`), `Home` / `End` | Adjusts slider values in 5% increments or moves selection across roving segmented options while skipping disabled items. |

---

## 3. Visual Accessibility Settings

### High-Contrast Themes (All 4 Built-In HC Themes)

Pawsh ships 4 WCAG AAA High-Contrast themes in `pawsh.themes` (and Core high-contrast fallbacks when plugins are disabled):

| Theme ID | Name | Tone | Canvas / Ink | Accent | Focus-Ring Contrast |
| --- | --- | --- | --- | --- | --- |
| `pawsh-hc-dark` | **High Contrast Dark** | Dark | `#000000` / `#FFFFFF` | `#5CE1FF` | `>= 4.5:1` (cyan on black/surface) |
| `pawsh-hc-light` | **High Contrast Light** | Light | `#FFFFFF` / `#000000` | `#0044CC` | `>= 4.5:1` (cobalt on white/surface) |
| `pawsh-hc-amber` | **High Contrast Amber** | Dark | `#000000` / `#FFF5CC` | `#FFD43B` | `>= 4.5:1` (amber on black/surface) |
| `pawsh-hc-desert` | **High Contrast Desert** | Light | `#FFFDF5` / `#14100A` | `#00428A` | `>= 4.5:1` (deep navy on parchment) |

When any High-Contrast theme is active:
- **Opaque surfaces enforced**: Window transparency, acrylic backdrop blur (`blur_radius = 0.0`), and drop shadows (`shadow_alpha = 0.0`) are disabled automatically so text and borders never lose contrast against desktop wallpaper.
- **Crisp visible borders & focus rings**: Interactive controls draw solid 1px borders and opaque WCAG `>= 4.5:1` focus rings (`MIN_HC_FOCUS_RING_CONTRAST`). Non-HC themes enforce WCAG 2.1 SC 1.4.11 (`>= 3.0:1`) for both box-shadow and border-only outline focus rings across all 14 built-in themes.
- **OS High-Contrast Auto-Follow**: Enabled by default (`auto_high_contrast = true` in **Preferences -> Themes**). Pawsh detects OS High Contrast automatically on Windows (`SPI_GETHIGHCONTRAST` + live Win32/registry watcher), macOS (`NSWorkspace.accessibilityDisplayShouldIncreaseContrast`), and Linux (XDG Desktop Portal `org.freedesktop.appearance contrast`, GNOME `gsettings`, KDE `kdeglobals`).

### UI Scaling, Density, Reduced Motion & Visual Bell

- **UI Scaling (`0.75x` – `2.0x`, presets `1.0x`, `1.25x`, `1.5x+`)**: Configured in **Preferences -> Workspace & Window -> UI Scale**. Synchronized directly with GPUI's root `window.rem_size()` (`ui_rem()`), scaling typography, control heights, spacing, padding, icons, focus rings, and modal dimensions uniformly while clamping modals inside narrow viewports.
- **UI Density (`Comfortable` / `Compact`)**: Configured in **Preferences -> Workspace & Window -> UI Density**. `Comfortable` provides generous click/focus targets and reading breathing room; `Compact` tightens chrome geometry while keeping focus rings and text legible.
- **Reduced Motion**: Pawsh automatically respects the operating system's **Reduce Motion** preference (`cx.reduce_motion()`) and provides manual motion tiers (`Ultra`, `Balanced`, `Minimal`, `Off`) in **Preferences -> Motion**. Under Reduced Motion or `Off`, spring physics, page slides, modal travel, and hover animations collapse immediately to instant state changes without suppressing focus rings or status indicators.
- **Visual Bell**: Enabled in **Preferences -> Terminal -> Visual Bell**. Renders a non-layout perimeter flash overlay (`visual_bell.rs`) around the terminal pane on BEL (`0x07`) without shifting layout or triggering PTY resizes, honoring High-Contrast border colors and Reduced Motion. Can be paired with or used instead of the optional audio bell (`Preferences -> Terminal -> Audio Bell`).

---

## 4. Screen-Reader Verification Matrix

Pawsh separates **automated headless / wire-level tests** (verified in CI on every build) from **manual interactive screen-reader verification** (requires a live desktop session with VoiceOver, NVDA, or Orca running).

### Automated Verification Status (Verified via `cargo test`)

| Capability | Verification Mechanism | Status |
| --- | --- | --- |
| `A11yTree` invariants & incremental diffs | `pawsh-ui::a11y::tree::tests` | Verified automatically |
| `AccessKitBridge` full initial tree, incremental updates, `Role::Terminal` + `Role::TextRun` UTF-8 `character_lengths`, `TextSelection`, live-region announcements & `ActionRequest` decoding | `pawsh-ui::a11y::accesskit_bridge::tests` & `crates/pawsh-app/tests/a11y_wiring.rs` | Verified automatically |
| Terminal `(row, col) <-> char / UTF-16` offset mapping (ASCII, CJK, combining marks, emoji surrogate pairs) & throttled/deduped bilingual announcements | `pawsh-ui::a11y::terminal_adapter::tests` | Verified automatically |
| Nested modal focus trapping (`Tab`, `Shift+Tab`, roving arrows, disabled skipping, `Escape` exact focus restoration) across all 10 workbench modal scopes | `pawsh-ui::a11y::focus::tests` & `crates/pawsh-app/tests/a11y_wiring.rs` | Verified automatically |
| WCAG focus-ring contrast (`>= 3.0:1` across all 14 built-in themes; `>= 4.5:1` across all 4 High-Contrast themes; composited outline focus rings) | `pawsh-components::a11y::tests` & `crates/pawsh-app/tests/a11y_wiring.rs` | Verified automatically |
| Linux AT-SPI2 pure-Rust D-Bus v1 wire framing (`AUTH EXTERNAL`, `Hello`, `org.a11y.Bus.GetAddress`, `StateChanged:focused`, `TextCaretMoved`, `TextSelectionChanged`, `TextChanged:insert`, `Announcement`, `Window.Activate`, `ChildrenChanged`, `PropertyChange`) & headless degradation | `pawsh-ui::a11y::atspi_dbus::tests` & `crates/pawsh-app/tests/a11y_wiring.rs` | Verified automatically |
| macOS `NSAccessibility` & Windows UIA/WinEvent protocol constants, child-ID mapping, priority mapping, and headless safety | `pawsh-ui::a11y::platform::tests`, `platform_macos::tests`, `platform_windows::tests` | Verified automatically |
| Both full feature set and `--no-default-features` Core-only build | `cargo test -p pawsh-app --test a11y_wiring` (default & `--no-default-features`) | Verified automatically |

### Manual Screen-Reader Testing Checklists

> **Note:** Automated tests verify tree structure, focus traps, contrast ratios, and OS wire framing, but **do not** replace listening to real speech/braille output with a live screen reader. Run the platform checklist below before release candidates on physical/VM desktops with assistive technology active.

#### macOS — VoiceOver (`Cmd+F5`)

- [ ] Launch Pawsh with VoiceOver enabled (`Cmd+F5`); verify `NSWorkspace.sharedWorkspace.isVoiceOverEnabled` activates the accessibility tree and VoiceOver announces the window title and active terminal session.
- [ ] Run a command (e.g., `echo hello` and `false`); verify VoiceOver speaks polite output/success announcements and interrupts assertively on non-zero exit codes (requires shell integration / OSC 133).
- [ ] Toggle Copy/Vi mode and Quick Select Hints mode; verify assertive mode-entry and mode-exit announcements in both English and Simplified Chinese (`zh-CN`).
- [ ] Open **Preferences (`Cmd+,`)**, press `Tab` through the navigation rail, content area, and Close button, and use `Up`/`Down` on the rail; verify VoiceOver announces roles (`Dialog`, `List item`, `Button`) and visible focus rings track focus.
- [ ] Trigger **Multi-Line Paste Confirmation** and **Close Window Confirmation**; verify `Tab` / `Shift+Tab` stay trapped inside the dialog, `Enter`/`Space` activate only the focused control, and `Escape` restores focus to the terminal pane.
- [ ] Enable macOS **Increase Contrast** and **Reduce Motion** in System Settings -> Accessibility -> Display; verify Pawsh switches to a High-Contrast theme with opaque surfaces and disables animations.

#### Windows — NVDA / Narrator (`Win+Ctrl+Enter`)

- [ ] Launch Pawsh with NVDA (or Windows Narrator) active; verify `UiaClientsAreListening()` returns `true` and the window exposes its GPUI AccessKit UIA tree (`Role::Terminal`, `Role::Dialog`, `Role::Button`, `Role::Switch`, `Role::CheckBox`, `Role::Slider`).
- [ ] Type in the terminal and select text; verify NVDA tracks caret/selection updates (`UIA_Text_TextSelectionChangedEventId` / `EVENT_OBJECT_TEXTSELECTIONCHANGED`) and speaks OSC 133 command completions and OSC 9/99/777 notifications via `UiaRaiseNotificationEvent`.
- [ ] Trigger a `PROD` **Dangerous Command Guard** or **External MCP Tool Approval** modal; verify assertive alert announcement, that `Tab` skips the disabled primary button until confirmation is satisfied, and `Escape` restores terminal focus cleanly.
- [ ] Toggle Windows **Contrast Themes** (e.g., Aquatic / Desert / Dusk / Night Sky); verify Pawsh's live Win32/registry watcher immediately switches to the matching High-Contrast Dark or Light theme with `>= 4.5:1` focus rings.
- [ ] Test at 125% and 150% Windows DPI scaling plus Pawsh UI Scale `1.25x` / `1.5x`; verify zero clipping in Preferences and modals.

#### Linux — Orca (`Alt+Super+S` / `orca`)

- [ ] Ensure the AT-SPI2 bus is running (`at-spi-bus-launcher`) and start **Orca** under both X11 and Wayland sessions.
- [ ] Verify Pawsh discovers the AT-SPI2 bus (via `$AT_SPI_BUS_ADDRESS`, `$XDG_RUNTIME_DIR/at-spi/bus*`, or `org.a11y.Bus.GetAddress` on `$DBUS_SESSION_BUS_ADDRESS`) without blocking the UI thread.
- [ ] Verify Orca announces window activation (`window:activate`), focus moves (`object:state-changed:focused`), terminal output/caret/selection updates (`object:text-caret-moved`, `object:text-selection-changed`, `object:text-changed:insert`), and polite/assertive alerts (`object:announcement`).
- [ ] Navigate **Preferences (`Ctrl+,`)**, **Command Palette (`Ctrl+Shift+K`)**, **History Search (`Ctrl+R`)**, and **SSH Sidebar (`Ctrl+Shift+B`)** using keyboard only; verify focus traps, visible focus rings, and `Escape` restoration.
- [ ] Launch Pawsh in a headless environment with `AT_SPI_BUS_ADDRESS` unset and no D-Bus session daemon; verify clean startup with zero warnings/panics and zero idle CPU overhead.
