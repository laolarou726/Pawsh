# Pawsh — UI/UX & Visual Systems Design Specification

> **Document Owner:** `ux-designer`
> **Target Application:** Pawsh — Cross-Platform (macOS, Windows, Linux) High-Performance Terminal Emulator & SSH Client (Rust + GPUI)
> **Scope:** Authoritative visual system, surface architecture, component geometry, interaction flows, live theme/color customization UX, exact hex palettes for all 8 built-in themes, and cross-platform keybindings.

---

## 0. Design Philosophy & Visual Identity

Pawsh pairs the raw GPU speed of a native Rust + GPUI terminal with the luminous depth of a modern translucent desktop instrument.

1. **True Layered Acrylic, Never Muddy Transparency:** OS-native Gaussian backdrop blur (`WindowBackgroundAppearance::Blurred`) sits beneath a calibrated theme-tinted base wash and frosted chrome layers separated by crisp `1px` specular hairline borders.
2. **Terminal Grid First:** UI chrome stays compact (`38px` unified titlebar, `26px` status bar, collapsible `264px` sidebar) and low-noise so monospace typography maintains razor-sharp legibility (≥ 7:1 contrast on primary text over default acrylic opacity).
3. **Zero-Latency Live Customization:** Every theme card click, hex input, RGB/HSL slider scrub, opacity adjustment, or font change updates the live `ThemeRuntime` and GPUI render tree on the very same frame while the terminal remains visible beside the frosted settings drawer.
4. **Native Cross-Platform Ergonomics:** macOS respects native traffic lights and `Cmd` shortcuts; Windows and Linux adopt `Ctrl+Shift` terminal conventions (preserving raw `Ctrl+A..Z` shell sequences) and platform-idiomatic custom window controls.

---

## 1. Acrylic & Glassmorphism Design System

### 1.1 Surface Layering Architecture (Z-Order Stack)

Every pixel rendered in Pawsh belongs to one of six explicit compositing layers, implemented across `window_effects.rs`, `theme_runtime.rs`, `terminal_canvas.rs`, `chrome/`, `settings/`, and `ssh_ui/`.

| Layer | Name | Surfaces / Components | Fill Formula (RGBA) | Border & Specular Treatment | Shadow / Elevation |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Z0** | **OS Backdrop** | Native compositor blur behind the window | OS-managed blur (`WindowBackgroundAppearance::Blurred`) | None (OS window corners) | OS native window shadow |
| **Z1** | **Window Base Wash** | Terminal viewport canvas & empty root | `theme.terminal.bg` @ `eff_window_opacity` | None | None |
| **Z2** | **Primary Frosted Chrome** | Unified titlebar, SSH sidebar, bottom status bar | `theme.colors.surface` @ `eff_chrome_opacity` | `1px` structural hairline: `theme.colors.border` @ `0.70` (dark) / `0.85` (light) | None |
| **Z3** | **Elevated Controls** | Active tab, inputs, cards, split pane header, buttons | `theme.colors.elevated` @ `clamp(eff_chrome_opacity + 0.10, 0.55, 0.96)` | `1px` hairline `border` @ `0.80` + top-edge specular sheen (`#FFFFFF` @ `0.06` dark / `0.55` light) | Subtle: `0 1px 2px rgba(0,0,0,0.20)` (dark) / `0 1px 2px rgba(30,36,56,0.06)` (light) |
| **Z4** | **Floating Overlays** | Live Settings slide-over, Quick Connect palette (`Cmd/Ctrl+K`), Quick Theme/Opacity popovers, context menus | `theme.colors.surface` @ `clamp(eff_chrome_opacity + 0.14, 0.88, 0.96)` | `1px` bright rim: `border` @ `0.95` + inner top highlight (`#FFFFFF` @ `0.08` dark / `0.65` light) | Deep: `0 16px 40px rgba(0,0,0,0.45), 0 2px 8px rgba(0,0,0,0.28)` (dark) / `0 16px 40px rgba(30,36,56,0.16), 0 2px 8px rgba(30,36,56,0.08)` (light) |
| **Z5** | **Blocking Modals** | SSH Password/Passphrase prompt, Unknown Host Key confirmation, Host Key Mismatch alert, Add/Edit Host modal | Full-window scrim (`rgba(0,0,0,0.46)` dark / `rgba(28,32,48,0.28)` light) + Card in `theme.colors.surface` @ `0.96` | `1px` semantic rim (`border`, `warning`, or `danger`) + `1px` inner specular top edge | Modal: `0 24px 60px rgba(0,0,0,0.58)` (dark) / `0 24px 60px rgba(30,36,56,0.22)` (light) |

> **Formula Reference:**
> - In `BackdropMode::Opaque`: `eff_window_opacity = 1.00`, `eff_chrome_opacity = 1.00`.
> - In `BackdropMode::Acrylic`: `eff_window_opacity = acrylic.window_opacity`, `eff_chrome_opacity = acrylic.chrome_opacity`.
> - In `BackdropMode::Transparent`: `eff_window_opacity = acrylic.window_opacity`, `eff_chrome_opacity = max(acrylic.chrome_opacity, 0.72)` (prevents unblurred desktop wallpaper clutter from obscuring tab titles and sidebar icons).

---

### 1.2 Backdrop Modes (`BackdropMode`)

| Mode | GPUI `WindowBackgroundAppearance` | Platform Native Integration (`window_effects.rs`) | Visual Behavior |
| :--- | :--- | :--- | :--- |
| **`Acrylic`** *(default)* | `WindowBackgroundAppearance::Blurred` | **macOS:** `NSVisualEffectView` (`UnderWindowBackground` / `HUDWindow` vibrancy) with `NSAppearance` synced to `theme.is_light`.<br>**Windows:** DWM Acrylic (`DWMWA_SYSTEMBACKDROP_TYPE` TransientWindow / Acrylic) + `DWMWA_USE_IMMERSIVE_DARK_MODE` synced to `!theme.is_light`.<br>**Linux:** Wayland/X11 alpha surface + compositor blur hint where supported; graceful transparent tint fallback. | Soft frosted glass with real-time blurred wallpaper behind window and layered chrome tints. |
| **`Transparent`** | `WindowBackgroundAppearance::Transparent` | Alpha-blended frameless window without OS Gaussian blur pass. | Clear tinted glass; slightly higher chrome opacity floor (`0.72`) preserves chrome legibility. |
| **`Opaque`** | `WindowBackgroundAppearance::Opaque` | Standard opaque composited surface. | Solid `1.00` fills across Z1–Z5. Opacity sliders remain stored in config and appear dimmed in Settings with caption *"Applies in Acrylic or Transparent mode"*. |

---

### 1.3 Opacity Ranges, Hairlines & Focus Glows (Dark vs Light Themes)

| Property | Dark Themes (`is_light = false`) | Light Themes (`is_light = true`, e.g. Catppuccin Latte) | User Adjustable Range |
| :--- | :--- | :--- | :--- |
| **Window Opacity (`window_opacity`)** | Default `0.82`–`0.85` (sweet spot `0.82`) | Default `0.86`–`0.90` (`0.88` for Latte) | `0.45` – `1.00` (step `0.01`) |
| **Chrome Opacity (`chrome_opacity`)** | Default `0.78`–`0.82` (`0.78` default) | Default `0.84`–`0.88` (`0.86` for Latte) | `0.40` – `1.00` (step `0.01`) |
| **Legibility Caution Threshold** | Display subtle non-blocking hint below `0.58` | Display subtle non-blocking hint below `0.70` | Always non-blocking |
| **1px Outer Hairline Border** | `theme.colors.border` @ `0.70` | `theme.colors.border` @ `0.85` | Theme-driven |
| **1px Inner Specular Highlight** | `#FFFFFF` @ `0.06` (top/left glass edge) | `#FFFFFF` @ `0.55` (frosted porcelain rim) | Theme-driven |
| **Focused Pane Ring (`focus_glow = true`)** | `1px` border `accent` @ `0.78` + glow `0 0 8px accent @ 0.18` | `1px` border `accent` @ `0.72` + glow `0 0 8px accent @ 0.14` | Toggleable (`focus_glow: bool`) |
| **Focused Pane Ring (`focus_glow = false`)** | Crisp `1px` border `accent` @ `0.55`, zero blur shadow | Crisp `1px` border `accent` @ `0.55`, zero blur shadow | Toggleable |
| **Focused Input / Control Ring** | `1px` `accent` @ `0.90` + `0 0 0 2px accent @ 0.22` | `1px` `accent` @ `0.85` + `0 0 0 2px accent @ 0.18` | Always active on focus |
| **Inactive OS Window State** | Focus glow → `0.0`, active tab indicator alpha → `0.45`, titlebar text dimmed to `text_muted` | Same | Automatic on window blur |

---

### 1.4 Cross-Platform Window Chrome Spacing

The unified custom titlebar has a fixed height of **`38px`** on all platforms (`window_effects.rs` + `chrome/titlebar.rs`).

| Metric | macOS (`target_os = "macos"`) | Windows (`target_os = "windows"`) | Linux (`target_os = "linux"`) |
| :--- | :--- | :--- | :--- |
| **Titlebar Height** | `38px` | `38px` | `38px` |
| **Native vs Custom Controls** | Native AppKit traffic lights (`appears_transparent: true`, `traffic_light_position: (14px, 12px)`) | Right-aligned Fluent custom controls (Minimize / Maximize-Restore / Close) | Right-aligned CSD custom controls (hidden automatically if system SSD decorations active) |
| **Left Reserved Padding** | **`78px`** (traffic lights span `14px..68px` + `10px` gap before sidebar toggle) | **`10px`** + `18px` Pawsh app glyph + `8px` gap (`36px` total before sidebar toggle) | **`10px`** + `18px` Pawsh app glyph + `8px` gap (`36px` total) |
| **Right Window Controls Width** | **`0px`** (`10px` trailing padding after Settings button) | **`138px`** (`3 × 46px × 38px` full-height buttons) + `1px × 16px` divider (`8px` gap) | **`100px`** (`3 × 28px × 28px` rounded buttons, `4px` gap, `8px` right pad) + `1px × 16px` divider |
| **Close Button Hover Fill** | OS-managed | `#E81123` solid fill + `#FFFFFF` glyph (Windows 11 convention) | `theme.colors.danger` @ `0.90` + contrasting `#FFFFFF` glyph |
| **Min / Max Button Hover Fill** | OS-managed | `theme.colors.elevated` @ `0.85` | `theme.colors.elevated` @ `0.85` |
| **Window Drag Handle** | Empty flex spacer between `+` tab button and right action toolbar (`min-width: 32px`, `WindowControlArea::Drag`); double-click zooms | Same (`min-width: 32px`); double-click toggles maximize/restore | Same (`min-width: 32px`); double-click toggles maximize/restore |

---

### 1.5 Typography, Spacing, Radii & Motion Tokens

- **Spatial Grid:** `4px` base unit (`2px` micro-steps for hairlines and status dots).
- **Corner Radii:**
  - Floating Modals & Quick Connect: `12px`
  - Slide-Over Settings Drawer: `12px 0 0 12px` (left edge rounded, right edge flush with window)
  - Preset Cards, Form Groups, Fingerprint Box: `8px`
  - Tabs, Sidebar Rows, Buttons, Inputs, Dropdown Items: `6px`
  - Inline Badges, Keycaps, Source Tags: `4px`
  - Status Dots, Theme Swatch Pills, Scrollbar Thumb: `9999px` (full pill)
- **UI Type Ramp** (System Sans: `-apple-system, "SF Pro Text", "Segoe UI Variable", "Inter", sans-serif`):
  - Modal / Drawer Heading: `15px` / `600` (Semibold) / `20px` line-height
  - Body / Host Title / Input: `13px` / `500` or `400` / `18px` line-height
  - Tab Title / Button / Tab Segmented Label: `12px` / `500` / `16px` line-height
  - Section Overline: `11px` / `600` / uppercase / `+0.06em` tracking / `text_muted`
  - Status Bar / Subtitle / Keycap / Numeric Readouts: `11px` / `500` / `14px` line-height / `tabular-nums`
- **Terminal Monospace Defaults:**
  - Fallback Stack: `"JetBrains Mono"`, `"SF Mono"`, `"Cascadia Mono"`, `"Fira Code"`, `"Menlo"`, `"Consolas"`, monospace
  - Size: `13.5px` (range `9.0`–`32.0px`, step `0.5px`)
  - Line Height: `1.28` (range `1.00`–`1.80`, step `0.02`)
- **Motion Timings:**
  - Hover / Active tint transition: `90ms` ease-out
  - Sidebar collapse/expand & Settings slide-over: `160ms` ease-out (`cubic-bezier(0.2, 0.8, 0.2, 1)`)
  - Scrollbar auto-fade delay: `900ms` idle → `200ms` fade-out
  - SSH Connecting dot pulse: `1400ms` smooth sine opacity `0.45 ↔ 1.0`

---

## 2. Workspace Layout & Flows

### 2.1 Master Window Wireframe

```text
┌────────────────────────────────────────────────────────────────────────────────────────────────┐
│ [● ● ●] │ [◧] │ [>_ ● zsh — Pawsh  ×] [◈ ● prod-api  2  ×] [+]  <drag>  [⚡ Quick ⌘K] [◫][⬓][⚙] │ 38px Titlebar
├────────────────────────┬───────────────────────────────────┬───────────────────────────────────┤
│ [🔍 Filter hosts…  ][+]│  ● >_ zsh — ~/Pawsh     [◫][⬓][⤢][×]│  ● ◈ prod-api-01     [◫][⬓][⤢][×]│ 24px Pane Hdr (>1 pane)
│                        ├───────────────────────────────────┼───────────────────────────────────┤
│ ▾ ACTIVE SESSIONS (2)  │                                   │                                   │
│   ● zsh — ~/Pawsh      │  ~ $ cargo check --workspace      │  ubuntu@prod-api-01:~$ htop       │
│   ● prod-api-01  18ms  │    Checking pawsh-core v0.1.0     │  CPU [||||||      24.2%]          │
│                        │    Finished dev in 0.42s          │  MEM [||||||||    4.1G/16G]       │
│ ▾ FAVORITES (2)        │  ~ $ █                            │                                   │
│   ★ prod-api-01        │                                   │                     (thin overlay │
│     ubuntu@10.0.1.42   │                                   │                        scrollbar) │
│   ★ homelab-nas        │                                   │                                   │
│     paul@nas.local     │         Focused Pane              │        Unfocused Pane             │
│                        │    (1px accent + soft glow)       │     (subtle 10% veil)             │
│ ▾ PRODUCTION (3)       │                                   │                                   │
│   ◈ db-primary [ssh_cfg]│                                  │                                   │
│     admin@10.0.2.10    │                                   │                                   │
│   ◈ edge-gw-01         │                                   │                                   │
│     root@198.51.100.7  │                                   │                                   │
│                        │                                   │                                   │
│     264px Sidebar      │            1px Glass Divider (6px drag hit target)                    │
├────────────────────────┴───────────────────────────────────┴───────────────────────────────────┤
│ [● SSH] ubuntu@prod-api-01  Connected · 18ms        120 × 38 │ [••• Pawsh Obsidian] [💧 82%]   │ 26px Status Bar
└────────────────────────────────────────────────────────────────────────────────────────────────┘
```

---

### 2.2 Unified Custom Titlebar + Glass Tab Bar (`chrome/titlebar.rs`)

- **Height:** `38px`, Z2 surface (`surface @ eff_chrome_opacity`), `1px` bottom hairline (`border @ 0.70`).
- **Left Cluster** (positioned after `78px` macOS traffic light inset or `36px` Win/Linux brand mark):
  1. **Sidebar Toggle Button** (`26×26px`, radius `6px`): icon `panel-left`. Filled `elevated @ 0.75` + `accent` icon when sidebar is visible; transparent + `text_muted` when collapsed.
  2. **Divider:** `1px × 16px` (`border @ 0.55`), `4px` horizontal margin.
- **Glass Tab Strip** (flex container, `gap: 4px`, vertical padding `5px`, horizontal scroll when tabs overflow min-width):
  - **Tab Dimensions:** `height: 28px`, `min-width: 112px`, `max-width: 210px`, `padding: 0 8px`, `radius: 6px`.
  - **Tab Anatomy (left → right):**
    1. **Protocol Icon (`13px`):** `>_` terminal glyph for Local shell; server/globe node glyph for SSH (tinted `accent` or optional host color tag).
    2. **Live Connection Status Dot (`6px` circle):**
       - Local active: `success` (subtle `0.85` alpha).
       - SSH Connected: solid `success`.
       - SSH Connecting / Authenticating / Reconnecting: pulsing `warning`.
       - SSH Disconnected / Error / Non-zero exit: solid `danger`.
       - Cleanly exited (`exit 0`): `text_muted`.
    3. **Tab Label (`12px` Medium, ellipsis overflow):** Local shows OSC title or `<shell> — <dir>`; SSH shows `<profile_name>` or `<user>@<host>`.
    4. **Split Count Pill** *(shown only when tab contains >1 pane)*: `10px` pill (`elevated` fill, `text_muted`, `padding: 1px 4px`, `radius: 4px`), e.g. `2`.
    5. **Close Button (`16×16px` `×`):** Visible on active tab or on tab hover; hover fills `danger @ 0.18` with `danger` glyph. Middle-click on tab closes immediately.
  - **Active vs Inactive States:**
    - Active: Z3 `elevated` fill + `1px` `border` + crisp `2px` bottom accent indicator (`inset 0 -2px 0 accent`) + `text` color.
    - Inactive: transparent background, `text_muted`; hover transitions to `elevated @ 0.45` and `text`.
  - **New Tab Button (`+`, `26×26px`):** Immediately follows last tab.
    - Left-click: spawns a new Local shell tab.
    - Right-click (or long-press): popover with `New Local Shell`, `Quick Connect SSH…`, divider, and top 5 Favorite SSH profiles.
- **Drag Spacer:** `flex: 1`, `min-width: 32px`, `WindowControlArea::Drag`.
- **Right Action Toolbar (`gap: 4px`, right padding `10px` on macOS or before window controls on Win/Linux):**
  1. **Quick Connect Button:**
     - Window width ≥ `960px`: compact glass pill (`height: 26px`, `padding: 0 8px`, `elevated @ 0.65`, `1px` `border`) displaying lightning/search icon + `"Quick Connect"` + keycap `⌘K` (macOS) / `^⇧K` (Win/Linux).
     - Window width < `960px`: collapses to `26×26px` icon button.
  2. **Split Right Button (`26×26px`):** Splits focused pane side-by-side (`SplitDirection::Horizontal` — left/right sibling columns).
  3. **Split Down Button (`26×26px`):** Splits focused pane top-to-bottom (`SplitDirection::Vertical` — top/bottom sibling rows).
  4. **Settings Button (`26×26px`):** Gear/sliders icon. Toggles the Live Theme & Color Settings slide-over; displays active `elevated` fill + `accent` icon when open.

> **Split Direction Convention (Unambiguous Mapping):**
> - **Split Right (side-by-side):** places new pane to the **right** of the focused pane (dividing line is vertical `│`).
> - **Split Down (stacked):** places new pane **below** the focused pane (dividing line is horizontal `─`).
> Implementers must verify `SplitDirection` enum orientation in `pawsh-core` and bind the Split Right (`◫`) and Split Down (`⬓`) buttons accordingly so the visual icon always matches the resulting pane geometry.

---

### 2.3 Collapsible SSH & Sessions Sidebar (`ssh_ui/sidebar.rs`)

- **Width:** `264px` default, resizable via right border drag handle (`210px`–`380px`), collapsible to `0px` (`Cmd+B` / `Ctrl+Shift+B`).
- **Surface:** Z2 (`surface @ eff_chrome_opacity`), `1px` right hairline divider (`border @ 0.70`).
- **Top Bar (`40px` height, `padding: 6px 10px`, `gap: 6px`):**
  - **Instant Filter Input (`flex: 1`, `height: 28px`, `radius: 6px`):** Z3 `elevated @ 0.75` background, `1px` `border`, leading search icon (`12px`), placeholder `"Filter hosts, groups…"`, trailing clear `×` button when non-empty. Filters `Active Sessions`, `Favorites`, `Saved Hosts`, and `~/.ssh/config` entries live on `name`, `host`, `user`, `group`, and `tags`.
  - **Add Host Button (`+`, `28×28px`, `radius: 6px`):** Tinted `accent @ 0.16` background, `accent` icon, `1px` `accent @ 0.35` border; opens the Add SSH Host modal.
- **Scrollable Body Sections** (collapsible accordions, `11px` uppercase headers with count pill):
  1. **ACTIVE SESSIONS** *(shown when ≥1 pane is open)*:
     - Compact `34px` rows showing status dot, protocol icon, session title, host/cwd subtitle, and optional SSH status pill (`18ms` or `Dropped`).
     - Click switches to that tab and focuses that pane. Hover reveals `Close` (`×`).
  2. **FAVORITES** *(shown when ≥1 host has `favorite: true`)*:
     - Same host row anatomy as Saved Hosts with golden/accent `★` indicator.
  3. **HOST GROUPS** *(e.g. `PRODUCTION`, `STAGING`, `UNGROUPED`)*:
     - Collapsible group headers (`26px` height) with chevron and host count.
     - **Host Row (`44px` height, `padding: 6px 8px`, `radius: 6px`, `margin: 1px 6px`):**
       - **Left:** `8px` status/tag dot (live `success` if currently connected, else host color tag or `text_muted @ 0.45`).
       - **Line 1:** Profile display name (`13px` medium, `text`) + optional source badge `ssh_config` (`10px`, `elevated` fill, `1px` `border`, `text_muted`, tooltip `"Imported from ~/.ssh/config"`) if sourced from OpenSSH config.
       - **Line 2:** `user@host` (appending `:port` only when `port != 22`) in `11px` monospace `text_muted`.
       - **Click Behavior:** Single click (or `Enter` when focused) connects in a new tab; `Alt/Option + Click` connects in a side-by-side split pane next to the currently focused pane!
       - **Hover Micro-Actions** (fade in at right edge over frosted gradient):
         - `Connect` (`▶`)
         - `Open in Split` (`◫`)
         - `Edit` (`✎`) — for read-only `~/.ssh/config` hosts, tooltip reads `"Clone to Pawsh Profile"` and opens pre-populated Add Host modal
         - `Toggle Favorite` (`★`)
  4. **IMPORTED FROM `~/.ssh/config` Footer/Group:**
     - Imported hosts without a custom group appear under `SSH CONFIG (~/.ssh/config)` with a compact `↻ Reload` icon button in the section header to re-parse `~/.ssh/config` on demand.
- **Empty & Zero-Match States:**
  - *No hosts saved & no `~/.ssh/config` entries:* Centered muted server icon, `"No SSH hosts configured"`, primary button `Add SSH Host`, caption `"Hosts in ~/.ssh/config load automatically"`.
  - *Filter returns 0 matches:* `"No matches for '<query>'"` + one-click action card `"Quick connect to <query> →"` when query contains a plausible hostname or `user@host`.

#### Add / Edit SSH Host Modal (`ssh_ui/host_modal.rs`)

Presented as a centered Z5 frosted modal (`width: 440px`, `radius: 12px`) so users can add/edit hosts even while the sidebar is collapsed.

- **Header (`48px`):** `"New SSH Host"` or `"Edit SSH Host"` + close `×`.
- **Form Fields (`12px` vertical gap, `16px` horizontal padding):**
  1. `Profile Name` (text input, e.g. `prod-api-01`; optional—defaults to `user@host`).
  2. Row (2-col): `Hostname / IP` (`flex: 1`, required) + `Port` (`76px`, numeric, default `22`).
  3. Row (2-col): `Username` (`flex: 1`, default current OS username) + `Group` (`140px`, freeform or existing group).
  4. `Authentication Method` (3-way segmented control):
     - **`SSH Agent`** *(default)* — caption: *"Uses system SSH agent (`SSH_AUTH_SOCK` / Pageant / OpenSSH Agent)"*.
     - **`Private Key`** — reveals `Identity File` path input (default `~/.ssh/id_ed25519`) + optional `Passphrase` checkbox (`"Prompt on connect"` default ON).
     - **`Password`** — `"Prompt on connect"` toggle (default ON; recommended) + optional masked password field when OFF.
  5. `Color Tag & Favorite`: 6 quick theme-derived dot swatches (`None`, `accent`, `success`, `warning`, `danger`, `ANSI Magenta`) + `★ Favorite` toggle pill.
  6. Collapsible `Advanced` section: `Keepalive Interval (s)` (default `30`), `Startup Command` (optional), `Jump Host / ProxyJump` (optional).
- **Footer (`52px`, `1px` top hairline):**
  - Left: `Delete` (`danger` ghost button, Edit mode only).
  - Right: `Cancel` (secondary), `Save` (secondary/primary), `Save & Connect` (primary `accent` button).

---

### 2.4 Recursive Split Panes & Terminal Viewport (`terminal_canvas.rs` & `chrome/split_view.rs`)

- **Recursive Binary Layout (`LayoutNode`):** Supports arbitrary nested horizontal and vertical splits with per-split ratio clamped to `0.15`–`0.85` (default `0.50`).
- **Crisp 1px Glass Dividers:**
  - Visual line: `1px` `theme.colors.border` @ `0.70`.
  - Hit target: `6px` invisible interactive track centered on the hairline (`col-resize` / `row-resize` cursor).
  - Hover / Drag state: expands visual highlight to `2px` `theme.colors.accent` @ `0.90`.
  - Double-click divider: resets split ratio to `0.50`.
- **Focused Pane Accent Ring:**
  - **Single pane in tab:** Clean edge-to-edge canvas without outer frame noise.
  - **Multiple panes (>1 pane in tab):**
    - Focused pane: `1px` inset border `theme.colors.accent` @ `0.78`; when `acrylic.focus_glow` is enabled, adds soft inner glow `inset 0 0 10px accent @ 0.14`.
    - Unfocused panes: `1px` border `transparent` (separated by glass dividers); when `dim_unfocused_panes` is enabled, renders a subtle `theme.colors.bg` @ `0.10` dimming veil and switches cursor to hollow `1px` outline.
- **Compact Split Pane Header Bar** *(rendered ONLY when active tab has >1 pane)*:
  - Height: `24px`, Z3 surface (`elevated @ eff_chrome_opacity`), `1px` bottom hairline (`border @ 0.55`), padding `0 8px`.
  - Left: `6px` status dot + `11px` protocol icon + pane title (`11px` Medium; `text` when focused, `text_muted` when unfocused).
  - Right (visible on hover or focused pane, `18×18px` micro-buttons, `gap: 2px`):
    - `Split Right` (`◫`)
    - `Split Down` (`⬓`)
    - `Zoom Pane` (`⤢`) — toggles temporary full-viewport zoom of this pane; when zoomed, header displays an `accent`-tinted `"Zoomed"` pill badge (`Cmd+Shift+Enter` / `Ctrl+Shift+Enter` to restore).
    - `Close Pane` (`×`)
- **Terminal Inner Padding:** Controlled by `acrylic.terminal_padding` (`0px`–`32px`, default `12px`), symmetrically inset around the cell grid inside every pane.
- **Custom Thin Overlay Scrollbar:**
  - Zero reserved layout width; floats `3px` inside the right pane edge over a `10px` pointer hit strip.
  - Thumb width: `4px` at rest → smoothly widens to `7px` on hover/drag; full pill radius (`9999px`).
  - Thumb fill: `text_muted` @ `0.32` (rest) → `text_muted` @ `0.58` (hover) → `accent` @ `0.80` (dragging).
  - Visibility: fades out `900ms` after scroll stops when at live bottom; stays visible whenever scrolled up into scrollback.
  - **Jump to Bottom Pill:** When viewport is >5 lines above live output, shows a subtle frosted floating pill (`bottom: 12px`, `right: 16px`, `height: 24px`, Z4 surface, `1px` `border`) reading `↓ Latest Output`.
- **Cursor, Selection & Bell:**
  - `Block`: solid `theme.terminal.cursor` cell (glyph rendered in `term_bg` for guaranteed contrast); hollow `1px` outline when pane or window unfocused.
  - `Beam`: `2px`-wide vertical bar at left edge of cell.
  - `Underline`: `2px`-tall horizontal bar at baseline/bottom of cell.
  - Blink (`cursor_blink = true`): `530ms` interval, immediately locks solid on any keypress.
  - Selection: filled with `theme.terminal.selection` behind text; double-click selects word, triple-click selects logical line.
  - Bell: non-intrusive `120ms` `accent` border pulse on the ringing pane (no jarring full-window flash).

---

### 2.5 Quick Connect / Command Palette Modal (`Cmd+K` / `Ctrl+Shift+K`)

- **Geometry:** Centered horizontally, top offset `14%` of window height, `width: min(560px, window_width - 32px)`, `max-height: 440px`, Z4 frosted surface, `radius: 12px`, `1px` bright rim + deep drop shadow.
- **Omni-Search Input (`46px` height, `padding: 0 14px`, `1px` bottom hairline):**
  - Auto-focused on open; `14px` UI font; leading icon adapts dynamically (`⚡` for SSH string, `>` for command mode, `🔍` for mixed search).
  - Placeholder: `"Connect (user@host:port), search SSH profiles, or type > command…"`.
- **Smart Result Sections (`max-height: 366px` scrollable list, `36px` rows, `radius: 6px`, `margin: 2px 6px`):**
  1. **Direct Quick Connect** *(dynamically generated whenever input parses as `user@host`, `host:port`, `ssh …`, or IP/domain)*:
     - Top highlighted action: `Connect via SSH → user@host:22` with `Quick SSH` `accent` pill.
  2. **Saved & `~/.ssh/config` Hosts** *(fuzzy ranked: Favorites → Recent → Name/Host match)*:
     - Shows color dot, profile name, `user@host` monospace subtitle, group / `ssh_config` badge.
  3. **Commands & Theme Actions** *(always searchable; filter exclusively by typing `>`)*:
     - `New Local Shell`, `Split Pane Right`, `Split Pane Down`, `Toggle Sidebar`, `Open Settings`, `Switch Theme: <Theme Name>`, `Cycle Backdrop Mode`, `Clear Scrollback`, `Add New SSH Host`.
- **Keyboard Flow:** `↑`/`↓` moves highlight, `Enter` executes / opens in new tab, `Shift+Enter` opens connection in a side-by-side split pane, `Esc` dismisses.
- **Footer Strip (`28px`, `1px` top hairline, `11px` `text_muted`):** Keycaps `↑↓ Navigate` · `↵ Open` · `⇧↵ Split` · `Esc Dismiss`.

---

### 2.6 SSH Interactive Auth & Host Key Verification Modals (`ssh_ui/auth_modal.rs`)

All SSH interactive modals render on layer **Z5** (centered over translucent scrim) and block only the requesting session's handshake (never freezing other tabs/panes; user can cancel cleanly with `Esc`).

#### A. Unknown Host Fingerprint Confirmation (First Connection)
- **Card Width:** `460px`, `radius: 12px`, `1px` `warning @ 0.60` border + top `warning` shield-question badge (`32×32px` circle, `warning @ 0.16` fill).
- **Title:** `"Verify Unknown SSH Host"`
- **Subtitle:** `"The authenticity of host '<host>:<port>' cannot be established."`
- **Fingerprint Block** (`elevated` surface, `1px` `border`, `radius: 8px`, `padding: 10px 12px`, monospace `12px`):
  - Row 1: `Algorithm` — e.g. `ssh-ed25519`
  - Row 2: `SHA-256` — `SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU` + inline `Copy` micro-button.
- **Option:** Checkbox (checked by default): `"Save host key to ~/.ssh/known_hosts"`.
- **Actions:** `Cancel` (`Esc`, secondary) and `Trust & Connect` (`Enter`, primary `accent` button).

#### B. Host Key Mismatch Security Alert (Changed Fingerprint)
- **Card Width:** `480px`, `1px` `danger @ 0.85` border + `0 0 24px danger @ 0.22` halo + `danger` shield-exclamation badge.
- **Title:** `"WARNING: Remote Host Identification Has Changed"`
- **Body:** Clearly alerts user of potential man-in-the-middle attack or server reprovisioning, displaying both `Expected (known_hosts)` and `Received` SHA-256 fingerprints side-by-side in monospace.
- **Safe Default:** Primary focused action (`Enter` / `Esc`) is **`Disconnect Safely`** (`danger` filled button). Overriding requires explicitly clicking secondary ghost link `"Replace Key & Continue Anyway"` so accidental confirmation is impossible.

#### C. Password, Passphrase & Keyboard-Interactive Prompt
- **Card Width:** `400px`, `radius: 12px`, `1px` `border`, lock icon badge (`accent @ 0.16`).
- **Header:** Dynamic title (`"SSH Password"`, `"Unlock Private Key"`, or `"Verification Prompt"` for keyboard-interactive/2FA) + monospace target pill (`user@host:port` or `~/.ssh/id_ed25519`).
- **Challenge Instruction** *(when server sends keyboard-interactive instructions/prompt, e.g. TOTP/Duo)*: renders server prompt text verbatim in a muted callout box.
- **Secret Input (`34px` height, auto-focused):** Masked (`••••••`) by default (or unmasked if server specifies `echo: true` in keyboard-interactive), with trailing eye visibility toggle.
- **Retry Error Banner** *(shown on failed attempt)*: compact `danger @ 0.14` strip with `danger` text (`"Authentication failed. Check credentials and try again."`).
- **Actions:** `Cancel` (`Esc`) and `Authenticate` (`Enter`, disabled while input empty unless server allows empty response).

---

### 2.7 Compact Bottom Status Bar (`chrome/status_bar.rs`)

- **Height:** `26px`, Z2 surface (`surface @ eff_chrome_opacity`), `1px` top hairline (`border @ 0.70`), `padding: 0 10px`, `11px` UI font (`tabular-nums`).
- **Left Cluster (`gap: 10px`):**
  1. **Protocol / Host Pill (`height: 18px`, `padding: 0 6px`, `radius: 4px`, `elevated @ 0.75`):**
     - Local: `success` dot + `LOCAL` + shell name (`zsh`, `bash`, `pwsh`).
     - SSH: status dot (`success` / `warning` / `danger`) + `SSH` + `user@host` (with `:port` if non-22).
  2. **Session Status Detail:**
     - Local: truncated working directory (`~/GitHub/Pawsh`) if available via OSC-7, else shell PID/ready status.
     - SSH Connected: `Connected` (plus RTT e.g. `· 18ms` when measured).
     - SSH Connecting: `Connecting…` (`warning`).
     - SSH Disconnected / Exited: `Disconnected` (`danger`) + clickable inline **`Reconnect`** micro-button (`accent @ 0.16` fill).
- **Right Cluster (`gap: 10px`):**
  1. **Grid Dimensions:** `120 × 38` (`cols × rows`, `text_muted`, `tabular-nums`).
  2. **Font Zoom Indicator** *(only visible when font size differs from configured base zoom)*: clickable pill e.g. `115%` (click resets zoom).
  3. **Active Theme Pill (Interactive):**
     - Renders 3 overlapping `7px` circular swatches (`term_bg`, `accent`, `success`) + active theme name (e.g. `Pawsh Obsidian`).
     - **Click Behavior:** Opens a compact **Quick Theme Switcher Popover** (`220px` wide, Z4 glass, anchored directly above the pill) listing all 8 built-in themes + custom themes. Hovering or arrowing highlights; clicking applies immediately with live render.
  4. **Acrylic Opacity Indicator (Interactive):**
     - Droplet/layers icon + concise readout: `Acrylic 82%`, `Glass 78%`, or `Opaque`.
     - **Click Behavior:** Opens a compact **Quick Acrylic Popover** (`240px` wide, Z4 glass, anchored directly above the indicator) with 3 mode pills (`Acrylic` / `Transparent` / `Opaque`), a live Window Opacity slider (`45%`–`100%`), and a link `"More appearance settings…"` that opens Settings straight to the `Acrylic` tab.

---

## 3. Live Theme & Color Settings Panel (`settings/`)

### 3.1 Panel Architecture & Real-Time Preview Behavior

- **Presentation:** Right-docked **Slide-Over Frosted Panel** (`width: 420px`, responsive clamp `min(420px, window_width - 48px)`).
- **Vertical Span:** Anchored strictly between Titlebar bottom (`y = 38px`) and Status Bar top (`y = window_height - 26px`) so the user sees changes to **Titlebar, Active Tab, Terminal Grid, Split Panes, and Status Bar simultaneously in real time**.
- **Surface:** Z4 (`surface` @ `clamp(eff_chrome_opacity + 0.14, 0.88, 0.96)`), `1px` left hairline border (`border`), left-cast drop shadow (`-12px 0 36px rgba(0,0,0,0.36)` dark / `-12px 0 36px rgba(30,36,56,0.14)` light).
- **Header (`46px`, `padding: 0 16px`):**
  - Title: `"Appearance & Settings"` (`15px` Semibold).
  - Live Badge: subtle `success @ 0.14` pill with `6px` `success` dot + `"Live"`.
  - Close button (`×`, `24×24px`, `Esc` also closes).
- **4-Tab Segmented Bar (`38px`, `padding: 0 14px`, `1px` bottom hairline):**
  - Equal-width tabs inside an `elevated @ 0.55` recessed track (`radius: 8px`, `padding: 3px`):
    1. **`Themes`**
    2. **`Colors`**
    3. **`Acrylic`**
    4. **`Terminal`**
- **State & Persistence Contract:**
  - Every edit updates `ThemeRuntime` / `AppConfig` in memory **synchronously** (0ms visual latency).
  - Disk writes (`ConfigStore::save`) are debounced (`250ms`) so rapid slider dragging stays locked at native display refresh rate.
  - Modifying any color token while a built-in theme is active automatically marks an inline `"Customized"` badge (storing an editable custom override or auto-forking into `<Theme Name> (Custom)`), ensuring `Reset` can always restore the pristine built-in preset in one click.
- **Footer (`44px`, `1px` top hairline, `padding: 0 16px`):**
  - Left: active theme status (`"Pawsh Obsidian · Built-in"` or `"Modified · Reset"` clickable link).
  - Right: `Done` button (`elevated`, closes panel).

---

### 3.2 Tab 1 — `Themes`

1. **Filter Bar (`padding: 12px 16px 8px`):** Segmented filter chips `All (8+)` | `Dark` | `Light` | `Custom`.
2. **2-Column Preset Card Grid (`padding: 0 16px`, `gap: 10px`):**
   - Each card (`height: 92px`, `radius: 8px`, overflow hidden, `1px` `border`, or `2px` `accent` + subtle focus glow when active):
     - **Mini Titlebar (`16px`):** Filled with card theme's `colors.surface`, 3 micro-dots (`danger`, `warning`, `success`), right-aligned `Dark`/`Light` micro-tag.
     - **Mini Terminal Body (`46px`):** Filled with card theme's `terminal.bg`; renders stylized 2-line preview (`~ $ ls` in `accent` / `ansi[2]` / `term_fg` and a mock selection chip in `terminal.selection`).
     - **Mini Palette Strip (`6px`):** 8 equal horizontal color blocks (`accent`, `ansi[1]`, `ansi[2]`, `ansi[3]`, `ansi[4]`, `ansi[5]`, `ansi[6]`, `term_fg`).
     - **Card Footer (`24px`):** Theme name (`12px` Medium) + active `✓` badge in `accent`.
   - Clicking a card activates that theme immediately (applying its UI colors, terminal palette, ANSI 0–15, and optionally its recommended opacity unless the user has pinned a custom opacity).
3. **Theme Management Actions (`padding: 12px 16px`, flex wrap `gap: 8px`):**
   - **`Duplicate & Customize`**: clones the currently active theme as `"<Name> (Custom)"`, activates it, and jumps straight to the `Colors` tab.
   - **`Reset`**: resets customized tokens of the active theme back to built-in defaults (or prompts to delete if user-created custom theme).
   - **`Export`**: writes active theme definition as clean JSON/TOML (copies to clipboard with `"Copied theme JSON"` toast + optional Save File dialog).
   - **`Import`**: pastes/loads theme JSON/TOML with inline schema & hex validation.

---

### 3.3 Tab 2 — `Colors`

Designed for effortless fine-grained editing of every single UI and ANSI token without clutter.

1. **Sticky Live ANSI Preview Strip (`height: 48px`, `padding: 8px 16px`, `1px` bottom hairline):**
   - Mini box rendered in current `term_bg` showing sample text in `term_fg`, cursor block in `cursor`, selection highlight in `selection`, and 16 miniature color chips (`0–7` top row, `8–15` bottom row).
2. **UI Chrome Colors Section (`10` Editable Tokens — maps 1:1 to `ThemeColors`):**
   - Rendered in a crisp 2-column token list (`height: 32px` per row, `radius: 6px`, `padding: 4px 8px`):
     - `bg` *(Window Base)* · `surface` *(Frosted Chrome)*
     - `elevated` *(Cards & Active Tab)* · `border` *(Hairline Borders)*
     - `text` *(Primary Text)* · `text_muted` *(Muted Labels)*
     - `accent` *(Focus & Accent)* · `success` *(Connected / OK)*
     - `warning` *(Caution / Pending)* · `danger` *(Error / Alert)*
   - Each row displays: `18×18px` rounded swatch (`1px` contrasting hairline), label, and monospace hex readout (`#60A5FA`). Clicking any row selects it and opens the **Inline Color Picker** directly below the section (or directly under the clicked row).
3. **Terminal Core Colors Section (`4` Editable Tokens):**
   - 2-column grid: `term_bg` *(Background)*, `term_fg` *(Foreground)*, `cursor` *(Cursor)*, `selection` *(Selection)*.
4. **16-Color ANSI Palette Section (`AnsiPalette`, Indices `0`–`15`):**
   - Clean 2×8 interactive swatch matrix (`gap: 6px`):
     - **Row 1 — Normal (`0`–`7`):** `0 Black`, `1 Red`, `2 Green`, `3 Yellow`, `4 Blue`, `5 Magenta`, `6 Cyan`, `7 White`.
     - **Row 2 — Bright (`8`–`15`):** `8 Br.Black`, `9 Br.Red`, `10 Br.Green`, `11 Br.Yellow`, `12 Br.Blue`, `13 Br.Magenta`, `14 Br.Cyan`, `15 Br.White`.
   - Each cell (`height: 30px`, `radius: 6px`) fills with its ANSI color and displays its index (`0`–`15`) in auto-contrasted black/white micro-text. Active selected cell shows a `2px` white/accent ring.
5. **Inline Color Editor Card** *(appears when any UI, Terminal, or ANSI token is selected; `elevated` surface, `radius: 8px`, `padding: 12px`, `1px` `border`)*:
   - **Header Row:** Token name (e.g., `ANSI 4 — Blue`), live `24×24px` swatch preview, **Hex Input** (`#60A5FA`, validates 3-digit or 6-digit hex, updates live on 6 valid hex chars), and **Contrast Pill** (shown for text/fg tokens against bg/term_bg, e.g. `12.4:1 AAA`).
   - **Color Space Switcher:** `HSL` | `RGB` compact toggle.
     - **HSL Mode:**
       - `H` (`0°`–`360°`, full spectrum gradient slider track)
       - `S` (`0%`–`100%`, gray → full-saturation hue track)
       - `L` (`0%`–`100%`, black → pure hue → white track)
     - **RGB Mode:**
       - `R` (`0`–`255`, channel gradient track)
       - `G` (`0`–`255`, channel gradient track)
       - `B` (`0`–`255`, channel gradient track)
     - Each slider has a `14px` circular glass thumb with `2px` border and right-aligned `36px` `tabular-nums` readout.
   - **Quick Swatch Picker:** 2 rows × 8 curated harmony swatches (derived from the current theme's palette + neutral tones) for rapid consistent recoloring, plus a subtle `Reset Token` link.

---

### 3.4 Tab 3 — `Acrylic` (Acrylic & Appearance)

Maps directly to `AcrylicSettings`:

| Control | Field | Type & Range | Default | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Backdrop Mode** | `backdrop_mode` | 3 visual cards: `Acrylic` · `Transparent` · `Opaque` | `Acrylic` | Displays detected OS blur backend badge (e.g. *macOS Vibrancy*, *Windows DWM Acrylic*, *Compositor Blur*). |
| **Window Opacity** | `window_opacity` | Continuous slider `0.45`–`1.00` (`45%`–`100%`, step `0.01`) | Theme default (`0.82` dark / `0.88` light) | Dimmed in `Opaque` mode. Includes subtle `↺` button to restore theme recommended opacity. Shows soft legibility tip below `58%` (dark) / `70%` (light). |
| **Chrome Surface Opacity** | `chrome_opacity` | Continuous slider `0.40`–`1.00` (`40%`–`100%`, step `0.01`) | Theme default (`0.78` dark / `0.86` light) | Adjusts frosting density of Titlebar, Sidebar, Status Bar, and base panels independently from terminal canvas. |
| **Terminal Inner Padding** | `terminal_padding` | Slider `0px`–`32px` (step `2px`) | `12px` | Live-updates pane grid insets and recalculates PTY `cols × rows`. |
| **Focus Glow** | `focus_glow` | Switch (`bool`) | `true` | Enables subtle `accent` ambient glow around focused split pane and inputs. |
| **Dim Unfocused Panes** | `dim_unfocused_panes` | Switch (`bool`) | `true` | Applies subtle `10%` veil on inactive split panes in multi-pane layouts. |
| **Show Status Bar** | `show_status_bar` | Switch (`bool`) | `true` | Toggles the `26px` bottom status bar for ultra-minimal mode. |

---

### 3.5 Tab 4 — `Terminal` (Typography & Terminal)

Maps directly to `TerminalSettings`:

| Control | Field | Type & Range | Default | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Font Family** | `font_family` | Dropdown + custom text input | `"JetBrains Mono"` *(fallback `"SF Mono"` / `"Menlo"` / `"Cascadia Mono"`)* | Curated list of popular monospace fonts + live preview in dropdown items. |
| **Font Size** | `font_size` | Stepper (`-` / `+`) + slider `9.0`–`32.0px` (step `0.5px`) | `13.5px` | Live-resizes grid cells and syncs with `Cmd/Ctrl + = / - / 0`. |
| **Line Height** | `line_height` | Slider `1.00`–`1.80` (step `0.02`) | `1.28` | Vertical line spacing multiplier for monospace rows. |
| **Cursor Style** | `cursor_style` | 3-way segmented control: `█ Block` · `│ Beam` · `▁ Underline` | `Block` | Instant live change on active terminal cursor. |
| **Cursor Blink** | `cursor_blink` | Switch (`bool`) | `true` | Smooth `530ms` blink when idle. |
| **Scrollback Lines** | `scrollback_lines` | Quick chips (`2k` · `10k` · `50k` · `100k`) + numeric input (`500`–`250,000`) | `10,000` | Applies to newly created and active terminal scrollback buffers. |
| **Default Shell** | `default_shell` | Optional path input (blank = system default) | `None` (`$SHELL` / `pwsh` / `cmd`) | Hint shows resolved default shell path. |

---

## 4. Eight Curated Built-in Themes (Exact Hex Specifications)

All values below are exact 6-digit sRGB hex codes (`#RRGGBB`) ready for verbatim transcription into `crates/pawsh-config`.

### Token Schema Reference

- **Metadata:** `id`, `name`, `is_light`, `default_window_opacity`, `default_chrome_opacity`
- **UI Chrome (`ThemeColors`):** `bg`, `surface`, `elevated`, `border`, `text`, `text_muted`, `accent`, `success`, `warning`, `danger`
- **Terminal Base:** `term_bg`, `term_fg`, `cursor`, `selection`
- **ANSI Palette (`AnsiPalette`, 0–15):**
  - Normal: `0` Black, `1` Red, `2` Green, `3` Yellow, `4` Blue, `5` Magenta, `6` Cyan, `7` White
  - Bright: `8` Bright Black, `9` Bright Red, `10` Bright Green, `11` Bright Yellow, `12` Bright Blue, `13` Bright Magenta, `14` Bright Cyan, `15` Bright White

---

### 4.1 `Pawsh Obsidian` *(Default Signature Dark Acrylic Theme)*

- **ID:** `pawsh-obsidian` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.82`, `chrome: 0.78`
- **Character:** Deep sapphire-obsidian glass with crisp electric-sky accents engineered for maximum legibility over macOS/Windows vibrancy blur.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#0B0E14` | `term_bg` | `#0B0E14` |
| `surface` | `#111621` | `term_fg` | `#E6EDF7` |
| `elevated` | `#1A2130` | `cursor` | `#60A5FA` |
| `border` | `#2A3449` | `selection` | `#263B5E` |
| `text` | `#E6EDF7` | | |
| `text_muted` | `#8492AA` | | |
| `accent` | `#60A5FA` | | |
| `success` | `#34D399` | | |
| `warning` | `#FBBF24` | | |
| `danger` | `#F87171` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#161B26` | `8` Bright Black | `#4B5972` |
| `1` Red | `#F87171` | `9` Bright Red | `#FCA5A5` |
| `2` Green | `#34D399` | `10` Bright Green | `#6EE7B7` |
| `3` Yellow | `#FBBF24` | `11` Bright Yellow | `#FDE68A` |
| `4` Blue | `#60A5FA` | `12` Bright Blue | `#93C5FD` |
| `5` Magenta | `#C084FC` | `13` Bright Magenta | `#D8B4FE` |
| `6` Cyan | `#22D3EE` | `14` Bright Cyan | `#67E8F9` |
| `7` White | `#CBD5E1` | `15` Bright White | `#F8FAFC` |

---

### 4.2 `Tokyo Night`

- **ID:** `tokyo-night` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.84`, `chrome: 0.80`
- **Character:** Midnight indigo skyline lit by neon lavender, crisp periwinkle blues, and sakura coral.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#1A1B26` | `term_bg` | `#1A1B26` |
| `surface` | `#16161E` | `term_fg` | `#C0CAF5` |
| `elevated` | `#24283B` | `cursor` | `#C0CAF5` |
| `border` | `#3B4261` | `selection` | `#283457` |
| `text` | `#C0CAF5` | | |
| `text_muted` | `#787C99` | | |
| `accent` | `#7AA2F7` | | |
| `success` | `#9ECE6A` | | |
| `warning` | `#E0AF68` | | |
| `danger` | `#F7768E` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#15161E` | `8` Bright Black | `#414868` |
| `1` Red | `#F7768E` | `9` Bright Red | `#FF899D` |
| `2` Green | `#9ECE6A` | `10` Bright Green | `#9FE044` |
| `3` Yellow | `#E0AF68` | `11` Bright Yellow | `#FABA4A` |
| `4` Blue | `#7AA2F7` | `12` Bright Blue | `#8DB0FF` |
| `5` Magenta | `#BB9AF7` | `13` Bright Magenta | `#C7A9FF` |
| `6` Cyan | `#7DCFFF` | `14` Bright Cyan | `#A4DAFF` |
| `7` White | `#A9B1D6` | `15` Bright White | `#C0CAF5` |

---

### 4.3 `Catppuccin Mocha`

- **ID:** `catppuccin-mocha` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.84`, `chrome: 0.80`
- **Character:** Soothing pastel espresso dark theme built from canonical Catppuccin Mocha tokens.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#1E1E2E` | `term_bg` | `#1E1E2E` |
| `surface` | `#181825` | `term_fg` | `#CDD6F4` |
| `elevated` | `#313244` | `cursor` | `#F5E0DC` |
| `border` | `#45475A` | `selection` | `#45475A` |
| `text` | `#CDD6F4` | | |
| `text_muted` | `#A6ADC8` | | |
| `accent` | `#CBA6F7` | | |
| `success` | `#A6E3A1` | | |
| `warning` | `#F9E2AF` | | |
| `danger` | `#F38BA8` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#45475A` | `8` Bright Black | `#585B70` |
| `1` Red | `#F38BA8` | `9` Bright Red | `#F38BA8` |
| `2` Green | `#A6E3A1` | `10` Bright Green | `#A6E3A1` |
| `3` Yellow | `#F9E2AF` | `11` Bright Yellow | `#F9E2AF` |
| `4` Blue | `#89B4FA` | `12` Bright Blue | `#89B4FA` |
| `5` Magenta | `#F5C2E7` | `13` Bright Magenta | `#F5C2E7` |
| `6` Cyan | `#94E2D5` | `14` Bright Cyan | `#94E2D5` |
| `7` White | `#BAC2DE` | `15` Bright White | `#CDD6F4` |

---

### 4.4 `Catppuccin Latte` *(Light Acrylic Theme)*

- **ID:** `catppuccin-latte` | **Mode:** Light (`is_light: true`) | **Default Opacity:** `window: 0.88`, `chrome: 0.86`
- **Character:** Airy frosted porcelain light acrylic with rich ink-slate typography, crisp white specular highlights, and vibrant mauve/blue accents.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#EFF1F5` | `term_bg` | `#EFF1F5` |
| `surface` | `#E6E9EF` | `term_fg` | `#4C4F69` |
| `elevated` | `#F7F8FB` | `cursor` | `#DC8A78` |
| `border` | `#BCC0CC` | `selection` | `#CCD0DA` |
| `text` | `#4C4F69` | | |
| `text_muted` | `#6C6F85` | | |
| `accent` | `#8839EF` | | |
| `success` | `#40A02B` | | |
| `warning` | `#DF8E1D` | | |
| `danger` | `#D20F39` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#5C5F77` | `8` Bright Black | `#6C6F85` |
| `1` Red | `#D20F39` | `9` Bright Red | `#D20F39` |
| `2` Green | `#40A02B` | `10` Bright Green | `#40A02B` |
| `3` Yellow | `#DF8E1D` | `11` Bright Yellow | `#DF8E1D` |
| `4` Blue | `#1E66F5` | `12` Bright Blue | `#1E66F5` |
| `5` Magenta | `#EA76CB` | `13` Bright Magenta | `#EA76CB` |
| `6` Cyan | `#179299` | `14` Bright Cyan | `#179299` |
| `7` White | `#ACB0BE` | `15` Bright White | `#BCC0CC` |

---

### 4.5 `Dracula`

- **ID:** `dracula` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.84`, `chrome: 0.80`
- **Character:** High-contrast gothic charcoal with vivid electric purple, mint green, cyan, and magenta syntax highlights.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#282A36` | `term_bg` | `#282A36` |
| `surface` | `#21222C` | `term_fg` | `#F8F8F2` |
| `elevated` | `#343746` | `cursor` | `#F8F8F2` |
| `border` | `#44475A` | `selection` | `#44475A` |
| `text` | `#F8F8F2` | | |
| `text_muted` | `#8B94B8` | | |
| `accent` | `#BD93F9` | | |
| `success` | `#50FA7B` | | |
| `warning` | `#FFB86C` | | |
| `danger` | `#FF5555` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#21222C` | `8` Bright Black | `#6272A4` |
| `1` Red | `#FF5555` | `9` Bright Red | `#FF6E6E` |
| `2` Green | `#50FA7B` | `10` Bright Green | `#69FF94` |
| `3` Yellow | `#F1FA8C` | `11` Bright Yellow | `#FFFFA5` |
| `4` Blue | `#BD93F9` | `12` Bright Blue | `#D6ACFF` |
| `5` Magenta | `#FF79C6` | `13` Bright Magenta | `#FF92DF` |
| `6` Cyan | `#8BE9FD` | `14` Bright Cyan | `#A4FFFF` |
| `7` White | `#F8F8F2` | `15` Bright White | `#FFFFFF` |

---

### 4.6 `Nord`

- **ID:** `nord` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.84`, `chrome: 0.80`
- **Character:** Arctic Polar Night slate paired with glacial Frost cyan and serene Aurora accents.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#2E3440` | `term_bg` | `#2E3440` |
| `surface` | `#272C36` | `term_fg` | `#D8DEE9` |
| `elevated` | `#3B4252` | `cursor` | `#D8DEE9` |
| `border` | `#4C566A` | `selection` | `#434C5E` |
| `text` | `#ECEFF4` | | |
| `text_muted` | `#9AA5B8` | | |
| `accent` | `#88C0D0` | | |
| `success` | `#A3BE8C` | | |
| `warning` | `#EBCB8B` | | |
| `danger` | `#BF616A` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#3B4252` | `8` Bright Black | `#4C566A` |
| `1` Red | `#BF616A` | `9` Bright Red | `#BF616A` |
| `2` Green | `#A3BE8C` | `10` Bright Green | `#A3BE8C` |
| `3` Yellow | `#EBCB8B` | `11` Bright Yellow | `#EBCB8B` |
| `4` Blue | `#81A1C1` | `12` Bright Blue | `#81A1C1` |
| `5` Magenta | `#B48EAD` | `13` Bright Magenta | `#B48EAD` |
| `6` Cyan | `#88C0D0` | `14` Bright Cyan | `#8FBCBB` |
| `7` White | `#E5E9F0` | `15` Bright White | `#ECEFF4` |

---

### 4.7 `Rosé Pine`

- **ID:** `rose-pine` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.84`, `chrome: 0.80`
- **Character:** Velvety plum-indigo canvas accented with warm rosewood, muted gold, foam teal, and iris.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#191724` | `term_bg` | `#191724` |
| `surface` | `#1F1D2E` | `term_fg` | `#E0DEF4` |
| `elevated` | `#26233A` | `cursor` | `#EBBCBA` |
| `border` | `#403D52` | `selection` | `#403D52` |
| `text` | `#E0DEF4` | | |
| `text_muted` | `#908CAA` | | |
| `accent` | `#EBBCBA` | | |
| `success` | `#9CCFD8` | | |
| `warning` | `#F6C177` | | |
| `danger` | `#EB6F92` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#26233A` | `8` Bright Black | `#6E6A86` |
| `1` Red | `#EB6F92` | `9` Bright Red | `#EB6F92` |
| `2` Green | `#31748F` | `10` Bright Green | `#31748F` |
| `3` Yellow | `#F6C177` | `11` Bright Yellow | `#F6C177` |
| `4` Blue | `#9CCFD8` | `12` Bright Blue | `#9CCFD8` |
| `5` Magenta | `#C4A7E7` | `13` Bright Magenta | `#C4A7E7` |
| `6` Cyan | `#EBBCBA` | `14` Bright Cyan | `#EBBCBA` |
| `7` White | `#E0DEF4` | `15` Bright White | `#E0DEF4` |

---

### 4.8 `Gruvbox Dark`

- **ID:** `gruvbox-dark` | **Mode:** Dark (`is_light: false`) | **Default Opacity:** `window: 0.85`, `chrome: 0.82`
- **Character:** Warm retro-earthy charcoal with amber orange, sage green, mustard gold, and terracotta highlights.

| UI Chrome Token | Hex | Terminal Base Token | Hex |
| :--- | :--- | :--- | :--- |
| `bg` | `#282828` | `term_bg` | `#282828` |
| `surface` | `#1D2021` | `term_fg` | `#EBDBB2` |
| `elevated` | `#3C3836` | `cursor` | `#EBDBB2` |
| `border` | `#504945` | `selection` | `#504945` |
| `text` | `#EBDBB2` | | |
| `text_muted` | `#A89984` | | |
| `accent` | `#FE8019` | | |
| `success` | `#B8BB26` | | |
| `warning` | `#FABD2F` | | |
| `danger` | `#FB4934` | | |

| ANSI Normal (0–7) | Hex | ANSI Bright (8–15) | Hex |
| :--- | :--- | :--- | :--- |
| `0` Black | `#282828` | `8` Bright Black | `#928374` |
| `1` Red | `#CC241D` | `9` Bright Red | `#FB4934` |
| `2` Green | `#98971A` | `10` Bright Green | `#B8BB26` |
| `3` Yellow | `#D79921` | `11` Bright Yellow | `#FABD2F` |
| `4` Blue | `#458588` | `12` Bright Blue | `#83A598` |
| `5` Magenta | `#B16286` | `13` Bright Magenta | `#D3869B` |
| `6` Cyan | `#689D6A` | `14` Bright Cyan | `#8EC07C` |
| `7` White | `#A89984` | `15` Bright White | `#EBDBB2` |

---

## 5. Cross-Platform Keyboard Shortcut Map

**Design Rule:** On **macOS**, shortcuts use `Cmd` so `Ctrl+A..Z` pass uninterrupted to the PTY/SSH shell. On **Windows & Linux**, terminal-context shortcuts use **`Ctrl+Shift`** (or `Alt` for tab digits / pane navigation) so raw `Ctrl+C`, `Ctrl+D`, `Ctrl+K`, `Ctrl+L`, `Ctrl+R`, `Ctrl+W`, and `Ctrl+Z` always reach the remote/local shell unmodified.

### 5.1 Tabs & Windows

| Action Name (GPUI) | macOS | Windows / Linux | Behavior |
| :--- | :--- | :--- | :--- |
| `NewLocalTab` | `Cmd+T` | `Ctrl+Shift+T` | Open a new Local shell tab |
| `ClosePane` | `Cmd+W` | `Ctrl+Shift+W` | Close focused pane (closes tab if last pane) |
| `CloseTab` | `Cmd+Shift+W` | `Ctrl+Alt+W` | Close entire active tab and its panes |
| `NewWindow` | `Cmd+N` | `Ctrl+Shift+N` | Open a new Pawsh window |
| `NextTab` | `Cmd+]` or `Ctrl+Tab` | `Ctrl+Tab` or `Ctrl+PageDown` | Switch to next tab (wraps) |
| `PrevTab` | `Cmd+[` or `Ctrl+Shift+Tab` | `Ctrl+Shift+Tab` or `Ctrl+PageUp` | Switch to previous tab (wraps) |
| `SelectTab1..9` | `Cmd+1` .. `Cmd+9` | `Alt+1` .. `Alt+9` | Jump to tab 1–8 (`9` = last tab) |

### 5.2 Split Panes

| Action Name (GPUI) | macOS | Windows / Linux | Behavior |
| :--- | :--- | :--- | :--- |
| `SplitRight` | `Cmd+D` | `Ctrl+Shift+D` | Split focused pane side-by-side (new pane on right) |
| `SplitDown` | `Cmd+Shift+D` | `Ctrl+Shift+E` | Split focused pane top-to-bottom (new pane below) |
| `FocusPaneLeft` | `Cmd+Alt+Left` | `Ctrl+Alt+Left` | Move keyboard focus to adjacent left pane |
| `FocusPaneRight` | `Cmd+Alt+Right` | `Ctrl+Alt+Right` | Move keyboard focus to adjacent right pane |
| `FocusPaneUp` | `Cmd+Alt+Up` | `Ctrl+Alt+Up` | Move keyboard focus to adjacent upper pane |
| `FocusPaneDown` | `Cmd+Alt+Down` | `Ctrl+Alt+Down` | Move keyboard focus to adjacent lower pane |
| `ResizePaneLeft` | `Cmd+Ctrl+Left` | `Ctrl+Shift+Alt+Left` | Nudge vertical split divider left by `4%` |
| `ResizePaneRight` | `Cmd+Ctrl+Right` | `Ctrl+Shift+Alt+Right` | Nudge vertical split divider right by `4%` |
| `ResizePaneUp` | `Cmd+Ctrl+Up` | `Ctrl+Shift+Alt+Up` | Nudge horizontal split divider up by `4%` |
| `ResizePaneDown` | `Cmd+Ctrl+Down` | `Ctrl+Shift+Alt+Down` | Nudge horizontal split divider down by `4%` |
| `TogglePaneZoom` | `Cmd+Shift+Enter` | `Ctrl+Shift+Enter` | Temporarily maximize/restore focused pane in tab |

### 5.3 SSH, Navigation & Modals

| Action Name (GPUI) | macOS | Windows / Linux | Behavior |
| :--- | :--- | :--- | :--- |
| `ToggleQuickConnect` | `Cmd+K` (or `Cmd+Shift+P`) | `Ctrl+Shift+K` (or `Ctrl+Shift+P`) | Open / close Quick Connect & Command Palette modal |
| `ToggleSidebar` | `Cmd+B` | `Ctrl+Shift+B` | Expand / collapse SSH & Sessions sidebar |
| `NewSshHost` | `Cmd+Shift+H` | `Ctrl+Shift+H` | Open Add SSH Host modal |
| `ReconnectSession` | `Cmd+Shift+R` | `Ctrl+Shift+R` | Reconnect disconnected SSH session in active pane |
| `DismissOverlay` | `Escape` | `Escape` | Close active modal, popover, or Settings slide-over |

### 5.4 Appearance, Themes & Zoom

| Action Name (GPUI) | macOS | Windows / Linux | Behavior |
| :--- | :--- | :--- | :--- |
| `ToggleSettings` | `Cmd+,` | `Ctrl+,` | Open / close Live Theme & Color Settings slide-over |
| `ToggleThemeSwitcher` | `Cmd+Alt+T` | `Ctrl+Alt+T` | Open Quick Theme Switcher popover above status bar |
| `CycleBackdropMode` | `Cmd+Alt+U` | `Ctrl+Alt+U` | Cycle `Acrylic` → `Transparent` → `Opaque` live |
| `FontZoomIn` | `Cmd+=` (or `Cmd++`) | `Ctrl+=` (or `Ctrl+Shift+=`) | Increase font size by `+0.5px` |
| `FontZoomOut` | `Cmd+-` | `Ctrl+-` (or `Ctrl+Shift+-`) | Decrease font size by `-0.5px` |
| `FontZoomReset` | `Cmd+0` | `Ctrl+0` (or `Ctrl+Shift+0`) | Reset font size to saved default |

### 5.5 Terminal Editing & Scrollback

| Action Name (GPUI) | macOS | Windows / Linux | Behavior |
| :--- | :--- | :--- | :--- |
| `Copy` | `Cmd+C` | `Ctrl+Shift+C` | Copy selected terminal text to system clipboard |
| `Paste` | `Cmd+V` | `Ctrl+Shift+V` | Paste clipboard text (with bracketed paste support) |
| `SelectAll` | `Cmd+A` | `Ctrl+Shift+A` | Select visible buffer + scrollback |
| `ClearScrollback` | `Cmd+Shift+L` | `Ctrl+Shift+L` | Clear terminal screen and scrollback history |
| `ScrollPageUp` | `Shift+PageUp` | `Shift+PageUp` | Scroll viewport up one page |
| `ScrollPageDown` | `Shift+PageDown` | `Shift+PageDown` | Scroll viewport down one page |
| `ScrollToBottom` | `Shift+End` | `Shift+End` | Snap viewport back to live cursor output |

---

## 6. Implementation Handoff Checklist (Per Module)

- **`crates/pawsh-config`:** Transcribe all 8 themes in Section 4 verbatim (exact IDs, `is_light`, default opacities, 10 UI `ThemeColors`, 4 terminal base tokens, and 16 `AnsiPalette` entries) + `BackdropMode` (`Acrylic` | `Transparent` | `Opaque`), `AcrylicSettings`, and `TerminalSettings` defaults.
- **`crates/pawsh-app/src/window_effects.rs` & `theme_runtime.rs`:** Implement Z0–Z5 opacity formulas (Section 1.1–1.3), `is_light` OS appearance syncing, live hex/HSL/RGB color mutation without restart, and `250ms` debounced config persistence.
- **`crates/pawsh-app/src/chrome/`:** Enforce `38px` titlebar (`78px` macOS left inset; `138px` Windows / `100px` Linux right controls), `26px` status bar with interactive Theme & Acrylic popovers, `1px` glass split dividers (`6px` hit target), conditional `24px` split pane header (>1 pane only), and `focus_glow`.
- **`crates/pawsh-app/src/terminal_canvas.rs`:** Apply configurable `terminal_padding` (`12px` default), `Block`/`Beam`/`Underline` cursors with unfocused hollow block, `selection` fill, and auto-fading `4px→7px` overlay scrollbar + `↓ Latest Output` pill.
- **`crates/pawsh-app/src/settings/`:** Build right-docked `420px` Z4 slide-over spanning strictly between titlebar and status bar with all 4 tabs (`Themes`, `Colors`, `Acrylic`, `Terminal`) and inline Hex + HSL/RGB + Swatch color editor.
- **`crates/pawsh-app/src/ssh_ui/`:** Build collapsible `264px` sidebar (instant filter, Active Sessions, Favorites, Groups, `~/.ssh/config` badge), Add/Edit Host `440px` modal, Quick Connect (`Cmd/Ctrl+Shift+K`) `560px` palette, and Z5 SSH auth/fingerprint/mismatch security modals.
