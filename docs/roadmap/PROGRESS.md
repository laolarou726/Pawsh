# Pawsh Roadmap Progress Tracker

This document tracks implementation status across all 6 roadmap phases from **v1.8.1** through **v2.0.0**.

**Status Legend:** `pending` · `in_progress` · `done` · `deferred`

---

## Phase 1 — Hotfixes & Security (`v1.8.1` — complete, 9/9)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P1.1 | Fix X11 forwarding cookie validation | `done` | `544c515` | Pure-Rust X11 setup parser (`'B'`/`'l'`), constant-time fake cookie validation, `.Xauthority` parser + `xauth` fallback, `ForwardX11Trusted` & `ForwardX11Timeout` (`ssh-x11`) |
| P1.2 | Protect `config.toml` from silent loss | `done` | `6c64852` | Atomic `config.toml.broken-<UTC>` backups (keep 5), read-only recovery mode, hot-reload last-known-good retention, bilingual Open/Reload/Reset banner (`config-recovery`) |
| P1.3 | macOS Option-as-Alt and non-US layouts | `done` | `2787921` | `terminal.option_as_alt` (`none`/`left`/`right`/`both`), macOS Left/Right Option detection, non-US layout `key_char` priority, Preferences & Command Palette (`macos-input`) |
| P1.4 | SFTP concurrency and timeouts | `done` | `3661862` | Lock-free `Arc<SftpClient>` multiplexing, `&self` reopen, configurable 5–300s per-request timeout + pending cleanup, non-blocking `tokio::fs`/`spawn_blocking` I/O (`sftp-async`) |
| P1.5 | Redact secrets before sending to the AI | `done` | `2c987ec` | Shared `pawsh_core::redaction::SecretRedactor` across AI & recorder; pre-send redaction, count badge, preview disclosure, allowlist/denylist regexes (`secret-redaction`) |
| P1.6 | VNC cleartext-auth guard | `done` | `c83cb2d` | Prefer TLS VeNCrypt subtypes; gate cleartext `VncAuth`/`Plain` behind timed bilingual modal & per-profile `allow_insecure_auth` (`vnc-auth`) |
| P1.7 | Surface silent failures | `done` | `985f166` | Recorder write/flush error toast+indicator, SSH `want_reply=true` & keychain-save warnings, SSH/RDP async prompt timeout+cancel, WebDAV `MKCOL` & cloud-sync corruption checks, bounded terminal worker command channel (`silent-failures`) |
| P1.8 | Remove or wire dead config | `done` | `681f276` | Wired motion-aware/reduced-motion/WCAG-AAA `terminal.visual_bell` + Preferences toggle & search; audited all 80 `AppConfig` leaf fields (0 remaining dead keys) (`visual-bell`) |
| P1.9-hotfix | Fix tab / segmented control hover readability | `done` | `9071bd2` | Fixed `Hsla::alpha` replacement bug in `SegmentedControl`, OOBE, titlebar, and Tabs sidebar; WCAG AA (`>= 4.5:1`) & AAA (`>= 7.0:1`) verified across all 14 built-in themes (`tab-hover-fix`) |

---

## Phase 2 — Terminal Experience (`v1.9.0` — complete, 5/5)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P2.1 | Prompt navigation and command actions | `done` | `ef71b46` | OSC 133 prev/next prompt, select/copy/rerun last output/command, conflict-free keybindings, env-isolation-guarded Rerun button, scrollbar & minimap prompt ticks (`p2-prompt-nav`) |
| P2.2 | Automatic shell-integration injection | `done` | `385a99e` | Zero-rc-edit embedded zsh/bash/fish/pwsh/nushell integration (`auto`/`manual`/`off`), atomic legacy rc-patch cleanup UI+command, opt-in SSH remote `InjectMemory`/`InstallRemote` bootstrap (`p2-shell-integ`) |
| P2.3 | Per-profile and per-host appearance | `done` | `d068e95` | Shared Layer-0 `AppearanceOverrides`, live-preview Local/SSH editors, per-pane theme/font/cursor/opacity/wallpaper inheritance, env-isolation auto-theme & subtle tint (`p2-profile-look`) |
| P2.4 | Pawsh-owned command history, ghost text, and Ctrl+R | `done` | `136ce64` | Pure-Rust `redb` history store + background importers + P1.5 redaction, fish-style ghost text, bilingual Ctrl+R overlay (filters + env-isolation guard), IntelliSense sharing, opt-in encrypted Cloud Sync `history` scope (`p2-history`) |
| P2.5 | Search and terminal-emulation polish | `done` | `65e6c7f` | Soft-wrapped search, opt-in encrypted scrollback persistence, embedded `pawsh` terminfo + `TERM`, word separators + Unicode 15.1 ambiguous width, DECSET 1016 SGR-Pixel mouse, split pane rotate, WCAG minimum contrast, modular Kitty graphics (`t=f`/`t=t`/`t=s`, `U=1`, animation), opt-in `experimental_bidi` + Bidi/RTL research (`p2-term-polish`) |

> **P2.5 Bidi/RTL Research Findings:**
> - **Implemented today (opt-in `terminal.experimental_bidi = false`):** Pure-Rust per-row UAX #9 visual reordering (`unicode-bidi`, `crates/pawsh-term/src/bidi.rs`) at row-prep time with zero-alloc O(N) fast path on LTR/ASCII rows, box-drawing (`U+2500..=U+257F`) visual segment barriers (protecting `tmux`/`htop`/`btop` borders), and atomic wide-char + spacer pairs.
> - **Constraints blocking default-on full ECMA-48 Bidi:** (1) GPUI `shape_line` with `force_width: Some(cell_width)` breaks Arabic contextual joining across runs / fixed 1-cell glyph advances; (2) visual reordering currently runs only in `prep.rs`, while cursor column, mouse selection (`mouse.rs`), and OSC 8 / URL hit-testing still index logical columns; (3) `alacritty_terminal`'s VTE state machine does not yet track ECMA-48 explicit/implicit bidi modes (`DECSPM`, `CSI 8 h/l`, `SPD`/`SCP`/`SDS`/`SRS`) to distinguish self-reordering TUI apps (`vim`/`emacs`/`tmux`).
> - **Recommended Phase 3/4 path:** Add per-row bidirectional `logical_col <-> visual_col` maps to `TerminalRow` shared across cursor/selection/link hit-testing, wire ECMA-48 `CSI 8 h/l` in `pawsh-term`, and add contiguous Arabic contextual run shaping with fixed-cell advance fitting in Tier 2 `prep.rs`.

---

## Phase 3 — AI Assistant 2.0 (`v1.10.0` — complete, 5/5)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P3.1 | Streaming | `done` | `49f7cbf` | Pure-Rust SSE/NDJSON streaming for all 5 providers (OpenAI, Anthropic, Gemini, OpenAI-compat, Ollama), bounded framing/timeouts, bilingual Stop (`Esc`) + hot-disable abort, collapsible `<think>`/reasoning disclosure stripped from commands (`p3-ai-stream`) |
| P3.2 | Multi-turn chat | `done` | `b3575b4` | Multi-turn Chat mode (`pawsh.ai.chat`), per-session & per-workspace atomic `0o600` persistence with Cloud Sync Vault `ring` AES-256-GCM + HKDF-SHA256 encryption, 5 P1.5-redacted context chips (Selection/Last Cmd/CWD/async Git/Errors), streaming-safe Markdown with safe Insert/Copy code blocks, unified P3.3 limits/retry/usage (`p3-ai-chat`) |
| P3.3 | Limits, retries and usage | `done` | `d292f47` | Per-provider `max_tokens`/`temperature`, async 5-provider Model Picker, pre-stream HTTP 429/5xx/529 `Retry-After` exponential backoff + cancel, per-message & per-session token usage + editable USD/1M price table (`p3-ai-limits`) |
| P3.4 | Agent mode with MCP | `done` | `0eac3b0` | Approval-gated `Agent` mode (`pawsh.ai.agent`, 4-tier hazard + `PROD`/`STAGING` double-confirm, `O_NOFOLLOW`/64 KiB P1.5-redacted `ReadFile`, stop-on-error/reject/cap/hot-disable, `0o600` serialized rotating `ai-agent-audit.jsonl`), pure-Rust stdio + Streamable HTTP MCP client + Preferences CRUD/tool policies, opt-in `pawsh mcp` local IPC server with timed bilingual default-deny approval modal (`p3-ai-agent`) |
| P3.5 | Tests | `done` | `a2eb14e` | Expanded `pawsh-plugin-ai` suite to 123 tests across 6 hardening modules (5-provider streaming parsers, 5-flow P1.5 redaction, safety classifier, encrypted chat persistence, Agent state machine/executors/audit, stdio & HTTP MCP mock servers) + edge-case security/parser fixes (`p3-ai-tests`) |

---

## Phase 4 — Remote Workflows (`v1.11.0` — complete, 6/6)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P4.1 | ZMODEM and trzsz | `done` | `9c57826` | Pure-Rust in-band ZMODEM (`rz`/`sz`, CRC-16/32, `ZRPOS` resume, `ZCAN`, `lrzsz` transcript tests) & `trzsz` (`trz`/`tsz`, recursive dirs, zlib+MD5, drag-and-drop) in `pawsh-term`/`pawsh-app` Z5 modal, plus pure-Rust Serial XMODEM/XMODEM-1K/YMODEM in `pawsh.serial` & fuzz-entry decoders (`p4-zmodem`) |
| P4.2 | SFTP 2.0 | `done` | `8b6ec34` | Parallel transfers (`1–8`, default `3`) with rolling speed/ETA/queue totals & verified-offset auto-resume, async local↔remote Folder Compare & 1-way/2-way Sync with mandatory Dry-Run Preview, POSIX-escaped server-side `tar.gz`/`zip` archive/extract, `SSH_FXP_SYMLINK`, `chown`, `copy-data`/`cp -RP`, semantic icons, and serialized Transfer History (`p4-sftp2`) |
| P4.3 | "Connect via SSH host" for RDP, VNC and generic ports | `done` | `5f65600` | Decoupled `SshJumpTunnelProvider` (`pawsh-plugin-api`/`pawsh.ssh`), RDP & VNC **Via SSH Host** ephemeral `-L` forward preserving logical TLS/TOFU hostnames + RAII teardown, SSH Tunnels quick DB templates (PostgreSQL/MySQL/Redis/MongoDB/Custom) with clipboard copy & cancel (`p4-via-ssh`) |
| P4.4 | SSH config completeness and legacy devices | `done` | `fec7b15` | Full OpenSSH first-match-wins directives (`StrictHostKeyChecking` with `@revoked`, `UserKnownHostsFile`/`GlobalKnownHostsFile`, `HostKeyAlias`, prompt-aware `ConnectTimeout`, `ConnectionAttempts`, `RemoteCommand`+`RequestTTY`, bounded `AddKeysToAgent`, `ServerAlive*`, `ForwardX11Timeout`, `Tag`, `+`/`-`/`^` algorithm lists), `Match exec`/`localnetwork`/`tagged`, and per-host **Legacy compatibility** toggle with HC-safe `LEGACY` badges/banner (`p4-ssh-cfg`) |
| P4.5 | Authentication improvements | `done` | `61c1a04` | Pure-Rust CTAP2 HID (`ctap2_cbor`/`ctap2_hid`/`ctap2_os` via Linux `/dev/hidraw*` & macOS `IOKit.framework`, `UPNEEDED`/PIN/cancel, zero C deps), RFC 6238 keychain-backed TOTP (`otpauth://` paste, KBI auto-fill + loop guard, live countdown modal), and real RFC 4462 `gssapi-with-mic` Kerberos auth via dynamic runtime loading (`GSS.framework`/`libgssapi_krb5.so.2`/`Secur32.dll`, zero C build deps, bounded KDC timeouts + graceful fallback) (`p4-auth`) |
| P4.6 | Remote UX | `done` | `83594e8` | SSH zero-idle-wakeup RTT latency badges + slash-separated nested host folders (drag-and-drop & keyboard Move modal), Containers CRUD/Inspect/Live Stats/managed `kubectl port-forward`, RDP `rdpdr` fd-pinned sandboxed drive redirection + `rdpsnd` PCM audio + pure-Rust `rustls` RD Gateway + multi-monitor layout, and VNC Apple ARD (30) & UltraVNC MS-Logon II (113) with cleartext gating (`p4-remote-ux`) |

---

## Phase 5 — Productivity & Workflows (`v1.12.0` — complete, 7/7)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P5.1 | Launch configs and project workspaces | `done` | `3a46a9b` | Named `launch_configs.toml` multi-tab/nested-split layouts + `LaunchConfigService`, non-blocking `.pawsh/workspace.toml` (256 KiB + symlink jail) + `0o600` SHA-256 Workspace Trust modal (Trust/Restricted/Revoke/DigestChanged), `pawsh cli launch` IPC, Windows Jump List / macOS Dock / Linux `.desktop` quicklists, Command Palette & Tabs sidebar integration (`p4-sftp2`) |
| P5.2 | Workflows and runbooks | `done` | `7509f02` | Shared `pawsh_core::template` engine (defaults/choices/built-in session vars/`\{{` escape), `HostAction::ExecuteGuardedCommand` + `RunbooksSyncProvider` in `pawsh-plugin-api`, toggleable `pawsh.runbooks` drawer (`⌘⌥J`/`Ctrl+Alt+J`) with lossless Markdown `.md` & pure-Rust Warp YAML import/export, safe non-executing Insert, and env-isolation-guarded Run (`p4-ssh-cfg`) |
| P5.3 | Snippets and triggers | `done` | `2dd335d` | Snippets 2.0 (pure-Rust YAML/JSON 4 MiB import/export with Skip/Overwrite/Rename, `{{var\|choice:...}}` segmented/dropdown pickers, decoupled SSH Host-Group execution with hazard+PROD guards & Summary Panel) and Triggers 2.0 (confirmation-gated direct-argv scripts with `PAWSH_TRIGGER_*`, keychain-backed `reqwest`/`rustls` webhooks, lock-free WCAG-AAA inline highlighting via `InlineRowHighlighterService`, iTerm2-style Captured Output drawer) (`p5-snippets-triggers`) |
| P5.4 | Notifications | `done` | `349bc1f` | Zero-idle-wakeup per-session Silence Alerts (`10–3600s`) & Background Activity Alerts (`5–300s` cooldown, clear on focus) with Command Palette/status bar/tab indicators, plus pure-Rust `reqwest`/`rustls` async push delivery (ntfy, Generic Webhook, Slack, Telegram) with OS Keychain-only `Zeroizing` secrets, P1.5 `SecretRedactor` scrubbing, per-event routing, rate limiting, and inline Send Test feedback (`p5-notifications`) |
| P5.5 | Cloud Sync | `done` | `ccff5d4` | Cloud Sync 2.0: 5 individually toggleable E2E-encrypted personal scopes (`hosts`, `keybindings`, `launch_configs`, `runbooks` via `RunbooksSyncProvider`, hardened `history`) with P1.5 redaction & explicit per-scope errors; opt-in debounced (`15s–1h`, default `false`) auto-sync in OOBE & Settings (zero Core→Plugin dep, zero idle wakeups); OS-keychain `ring` Ed25519 signed Team Vault pushes + monotonic hash-chained `SignedMemberManifest` cryptographic role enforcement + key rotation/revocation + tamper-evident hash-chained Team Audit Trail modal (`p5-cloud-sync`) |
| P5.6 | IntelliSense extensibility | `done` | `921fa39` | Off-UI-thread bounded Fig/withfig JSON completion spec loader (`<config>/completions/`, 1,000 files / 1 MiB / depth 16, untrusted `generators.script` strictly stripped, native Rust precedence invariant), plus opt-in pure-Rust SHA-256-verified Community Spec Pack download/update/cancel/remove with zip-slip/zip-bomb defense & Preferences diagnostics (`p5-intellisense`) |
| P5.7 | History side-panel plugin & configurable left/right side-panel docking | `done` | `8793118` | Per-plugin Left/Right side-panel docking across all sidebars/drawers (`ui.plugin_panel_docks`, `PanelDockRegistry`, header toggle, **Preferences → Workspace & Window → Panel Positions**, Command Palette actions, accurate blur/drag bounds) + toggleable `pawsh.history` side panel (`⌘⌥H`/`Ctrl+Alt+H`, Local/Remote/Host/CWD/Failed & date filters, fuzzy search, safe Insert, env-isolation-guarded Run, bounded 2 MiB / 10s P1.5-redacted remote SSH zsh/bash/fish history import) (`p5-history-dock`) |

---

## Phase 6 — Platform, Ecosystem & Engineering (target `v2.0.0`)

| Task ID | Title | Status | Commit Hash | Notes |
| :--- | :--- | :--- | :--- | :--- |
| P6.1 | Real external-plugin runtime | `done` | `84d3b00` | Pure-Rust `wasmi` 2.0.6 WASM runtime (fuel metering, `StoreLimits`, WIT + linear-memory ABI v2) + modular hardened pure-Rust Lua VM, manifest `api_version`/`min_pawsh_version` & Ed25519 signing (binding permissions + entry), 7 live-toggleable capabilities (`TERMINAL_READ`/`TERMINAL_WRITE`/env-isolation/`SESSION_EVENTS`/`DECLARATIVE_UI`/`STATUS_BAR`/`COMMAND_PALETTE`/HTTPS `NETWORK_IO` SSRF-guarded/jailed `FILESYSTEM_READ`), `pawsh-plugin-sdk` (`#![no_std]`), `cargo-generate` template, 3 examples, bilingual guides, and in-app Plugin Browser + Permission Approval modal (`p6-plugin-rt`) |
| P6.2 | Signed and trusted releases | `done` | `03d14d6` | **Non-signing parts complete (per user decision #77 — code/release signing skipped):** pre-swap backup + atomic `pending-update.json` post-update health-check rollback + bilingual HC/A11y rollback banner, Linux AppImage & standalone `tar.gz` SHA-256/ELF auto-update + package-manager upgrade notices, least-privilege Flatpak sandbox tightening (manifest + generator parity), cross-platform pure-Rust `flake.nix`, and `docs/packaging.md` (`p4-zmodem`) |
| P6.3 | Supply chain, fuzzing, coverage and benchmarks | `done` | `c11ac55` | `deny.toml` (cargo-deny v2 advisories/licenses/Pure-Rust bans/sources audited across 1,120 pkgs incl. `wasmi` & `schemars`) + `.github/dependabot.yml` + `cargo-deny`/`coverage`/`bench-regression` CI; standalone `fuzz/` workspace with 8 libFuzzer targets + 46 corpus seeds + `.github/workflows/fuzz-nightly.yml` + stable corpus replay smoke tests; dev-only `proptest` suites across 5 crates; Criterion hot-path benches + `scripts/check-bench-regression.py`; 9 `*_density.rs` edge-case suites (`p6-supply-fuzz`) |
| P6.4 | Config robustness | `done` | `d55b0bd` | Pure-Rust `schemars` Draft 2020-12 JSON Schema (`assets/schema/config.schema.json` + byte-exact freshness test + `#:schema` header), non-failing schema-backed unknown-key detection + dismissible bilingual banner, ordered `config_version` migrations (`v0 → v1 → v2`) with atomic pre-migration backups & forward-version safety, and off-UI-thread **Export / Validated Preview-Diff Import / Reset All Settings** in Preferences → About (`p6-config-schema`) |
| P6.5 | i18n migration to Fluent | `done` | `a40dcc5` | Pure-Rust `fluent-bundle` 0.16 + `unic-langid` 0.9 runtime (`use_isolating(false)` + `PLATFORM()`), `pawsh-i18n-macros` compile-time `.ftl` syntax/key/`$var` verification + `locale.toml` discovery + `concat_bundles!`, all 81 catalogs (5,372 keys across 162 `en`/`zh-CN` `.ftl` files) migrated, data-driven BCP-47 `Locale` with dynamic fallback chains & symlink-safe bounded folder loading + dynamic Preferences/OOBE selectors, `scripts/check-i18n-keys.py` + CI `i18n-keys` job, and `docs/translating.md` (`p6-fluent-i18n`) |
| P6.6 | Accessibility | `done` | `7a9d8c9` | Pure-Rust AccessKit 0.24 tree bridge (`accesskit_bridge.rs`) + GPUI live `Role::Terminal`/`TextRun` subtree, complete pure-Rust off-UI-thread Linux AT-SPI2 D-Bus v1 wire emission (`atspi_dbus.rs` / `platform_linux.rs`) + strengthened macOS/Windows a11y events, WCAG focus-ring contrast fix across all 14 themes (`>= 4.5:1` on all 4 HC themes), keyboard/ARIA `Slider`, modal focus-trap fixes across all 15 workbench modals, and `docs/accessibility.md` (`p6-a11y`) |
| P6.7 | Architecture refactors | `done` | `e7e89c7`, `6014a5e`, `54712e8` | Complete: `P6.7a-plugins` (`e7e89c7`, 6 >3kL plugin modules → 42 submodules <1,500L), `P6.7a-core` (`6014a5e`, 6 >3kL core modules → 45 submodules <1,500L), `P6.7b` (`54712e8`, `PawshWorkbench` 145 fields → 5 substates, `workbench/mod.rs` <1,500L, 0 non-test `.unwrap()`, 539/539 `unsafe` blocks documented, `undocumented_unsafe_blocks = "deny"`, zero locale test leakage) |
| P6.8 | Docs and community | `done` | *(recorded next)* | Updated `README.md`/`README_CN.md`/`docs/architecture.md` (12 core crates, 36 built-in plugins, 48 workspace crates, Remote Desktop Visual Tour, Phases 1–6), `scripts/check-docs-counts.py` + CI `docs-counts` job, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, GitHub issue/PR templates, updated `docs/plugin-api.md`, `docs/shell-integration.md`, and `docs/migration-2.0.md` (`p6-docs-community`) |
