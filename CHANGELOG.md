# Changelog

**English** | [简体中文](CHANGELOG_CN.md)

All notable changes to **Pawsh** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Configurable Left/Right Side-Panel Docking (`pawsh-config`, `pawsh-plugin-api`, `pawsh-ui`, `pawsh-app`)**: Added per-plugin `Left` / `Right` side-panel docking across all sidebars and drawers (SSH Hosts, Containers, Tabs, History, Runbooks, Snippets, SFTP, AI Assistant, and future side panels), persisted in `ui.plugin_panel_docks`, with one-click header dock toggles, a **Panel Positions (Left / Right)** switcher in **Preferences → Workspace & Window**, Command Palette move/toggle actions, and accurate acrylic backdrop-blur and window-drag bounds.
- **History Side-Panel Plugin (`pawsh.history`)**: Added a toggleable built-in Command History side panel (`⌘⌥H` / `Ctrl+Alt+H`) supporting both local and remote sessions on top of Layer-0 `HistoryService`, featuring Local/Remote/Host/CWD/Failed and date filters, instant fuzzy search, safe prompt insertion, env-isolation-guarded command execution, one-click Left/Right docking, and bounded off-UI-thread remote SSH shell history import (`zsh`/`bash`/`fish`, 2 MiB cap, 10s timeout, mandatory P1.5 secret redaction, idempotent deduplication).
- **IntelliSense — External Fig/withfig JSON Completion Specs (`pawsh.intellisense`)**: Added bounded, off-UI-thread loading of external Fig/withfig `.json` completion specs from `<config>/completions/` (max 1,000 files, 1 MiB/file, nesting depth cap of 16) supporting aliases, recursive subcommands, `isRequired`/`isRepeatable`/`exclusiveOn`/`dependsOn` options, static suggestions, and safe `filepaths`/`folders`/`history`/`help` templates while strictly ignoring untrusted `generators.script` shell execution. Built-in Rust specs always take precedence over external JSON specs.
- **IntelliSense — Checksum-Verified Community Spec Pack & Preferences Controls (`pawsh.intellisense`)**: Added opt-in Community Spec Pack download/update/cancel/remove controls with configurable manifest URL, mandatory SHA-256 verification before extraction, anti-zip-bomb and strict `.json`-only archive path sanitization, atomic installation into `<config>/completions/community/`, plus **Reload Specs**, **Open Completions Folder**, and inline spec load diagnostics in **Preferences → IntelliSense**.
- **Notifications 2.0 — Silence & Background Activity Alerts (`pawsh.notifications`)**: Added toggleable per-session **Silence Alerts** (configurable `10–3600s` threshold, default `30s`; resets on output, fires once per silence period with OS notification, in-app toast, tab indicator, and zero idle wakeups when unwatched) and **Background Activity Alerts** (per-session or global opt-in watch for output in non-focused tabs with configurable `5–300s` cooldown that clears automatically on tab focus), plus bilingual Command Palette actions (`Toggle Silence Alert for Current Tab`, `Toggle Activity Alert for Current Tab`) and status bar indicators.
- **Notifications 2.0 — Keychain-Backed Remote Push Channels (`pawsh.notifications`)**: Added pure-Rust async remote push delivery (`reqwest` + `rustls` + `ring`, 10s timeout, strict 3xx redirect rejection, bounded response reads, per-channel rate limiting) for **ntfy**, **Generic Webhook**, **Slack**, and **Telegram**. All tokens and webhook secrets (including Slack webhook URLs and Telegram bot tokens) are stored exclusively in the OS keychain (`Zeroizing<String>`), every outbound message is scrubbed through P1.5 `SecretRedactor`, routing is individually toggleable across long-command completion, trigger matches, silence alerts, and activity alerts, and each channel includes an inline **Send Test Notification** control with explicit delivery feedback.
- **Snippets 2.0 — YAML/JSON Import & Export, Choice Variables & SSH Host-Group Execution (`pawsh.snippets`)**: Added pure-Rust YAML & JSON library import/export (strict 4 MiB cap, non-blocking native file pickers, conflict preview with Skip/Overwrite/Rename merge modes), choice/enum template variables (`{{env|choice:dev,staging,prod}}` with optional prompt & default rendered via keyboard-navigable segmented/dropdown pickers), and decoupled **Run on SSH Host Group** execution with mandatory pre-flight hazard + PROD/STAGING confirmation guards, bounded concurrent execution (reusing live SSH sessions or opening standalone exec sessions with timeout & cancel), P1.5 secret redaction, and a searchable **Host-Group Execution Summary Panel** (Copy / Retry Failed / Export Markdown & JSON).
- **Triggers 2.0 — Confirmation-Gated Scripts, Keychain Webhooks, Inline Highlights & Captured Output (`pawsh.triggers`, `pawsh-plugin-api`)**: Added four new trigger actions: sandboxed **Run Script/Command** (explicit user confirmation banner with live countdown/Cancel, direct argv execution passing captures only via `PAWSH_TRIGGER_*` env vars, `kill_on_drop`, bounded timeout), async **Send Webhook** (pure-Rust `reqwest` + `rustls` + `ring`, 10s timeout, `redirect::Policy::none()`, P1.5 secret redaction default-on, OS Keychain-only auth secrets, debounce & rate limiting), lock-free **Inline Text Highlighting** in terminal rows (respecting WCAG AAA legibility across all 4 High-Contrast themes and clearing instantly on hot-disable), and an iTerm2-style **Captured Output** drawer (`Cmd+Alt+O` / `Ctrl+Alt+O`) with search/session filtering, click-to-jump scrollback navigation, copy line/all, and clear.
- **Named Launch Configs, `pawsh cli launch` & OS Quick Launch Integration (`pawsh-config`, `pawsh-app`, `pawsh.quick_launch`, `pawsh.tabs`)**: Added reusable named launch configurations (`launch_configs.toml`) supporting multi-tab nested split-pane layouts, per-pane working directories, local profiles, environment variables, startup commands (routed through `CommandExecutionInterceptor` protection), and saved/direct SSH targets; added **Save Current Layout as Launch Config…** and **Manage Launch Configs & Project Workspaces…** modals, Command Palette / `+ ▾` popover / Tabs sidebar entries, authenticated **`pawsh cli launch <name>`** (`--list`, `--repo`, `--json`) IPC support, and live **Windows Jump List / macOS Dock / Linux `.desktop` quicklist** integration with strict shell/option-injection escaping.
- **Per-Repository `.pawsh/workspace.toml` & SHA-256-Pinned Workspace Trust (`pawsh-config`, `pawsh-app`)**: Added non-blocking per-repo `.pawsh/workspace.toml` discovery (256 KiB size cap, canonical repo-root symlink containment) paired with a `0o600` SHA-256-pinned Workspace Trust registry (`workspace_trust.json`) and VS Code–style bilingual **Workspace Trust Modal** displaying tabs, SSH targets, P1.5-redacted environment variables, and startup commands before execution — supporting **Trust & Open**, **Open Without Commands/Env (Restricted)**, trust revocation, and automatic re-prompting whenever `.pawsh/workspace.toml` changes after trust.
- **Shared Parameterized Template Engine (`pawsh-core`)**: Extracted and extended Pawsh's pure-Rust template engine (`pawsh_core::template`) supporting `{{var|prompt|default}}`, `{{var:default}}`, choice/enum variables (`{{env|choice:dev,staging,prod}}` with optional prompts and defaults), escaped `\{{` literals, and built-in session context variables (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`).
- **Interactive Workflows & Runbooks Plugin (`pawsh.runbooks`, `pawsh-plugin-api`)**: Added a toggleable built-in Runbooks drawer (`⌘⌥J` / `Ctrl+Alt+J`) and Create/Edit Runbook modal with native Markdown (`.md` frontmatter + ordered `## Step` fenced code blocks) lossless import/export, pure-Rust Warp workflow YAML (`.yaml`/`.yml`, single- and multi-document) import, live parameterized command previews, conflict-aware off-UI-thread atomic persistence, decoupled `RunbooksSyncProvider` / `SyncContributor` (`scope: "runbooks"`) hooks for Cloud Sync, safe non-executing multi-line prompt **Insert**, and command-guard-enforced per-step **Run** (`HostAction::ExecuteGuardedCommand`) that always routes through `pawsh.env_isolation` PROD/STAGING protection.

## [1.11.0] - 2026-12-27

### Highlights

Delivers Phase 4 — **Remote Workflows** across SSH, SFTP, Serial, Containers, RDP, and VNC in 100% pure Rust: introduces **in-band ZMODEM & `trzsz` file transfers** (with `ZRPOS` resume, recursive directories, drag-and-drop, and Serial XMODEM/XMODEM-1K/YMODEM); launches **SFTP 2.0** with parallel transfers, rolling speed/ETA, verified-offset auto-resume, 1-way/2-way Folder Compare & Sync with Dry-Run Preview, server-side `tar.gz`/`zip`/symlink/`chown`/`copy-data`, file-type icons, and persistent Transfer History; adds one-click **Connect via SSH Host** ephemeral tunnels for RDP, VNC, and Quick DB Port Templates; completes **OpenSSH config directives**, `Match exec`/`localnetwork`/`tagged`, and an opt-in per-host **Legacy compatibility** toggle; upgrades SSH authentication with **native pure-Rust FIDO2 CTAP2 HID**, **keychain-backed RFC 6238 TOTP auto-fill**, and **dynamic runtime-loaded GSSAPI/Kerberos**; and rounds out remote UX with live SSH latency badges, nested host folders, Containers lifecycle/inspect/live stats/`kubectl port-forward`, RDP sandboxed drive redirection (`rdpdr`), local audio (`rdpsnd`), pure-Rust RD Gateway & multi-monitor layouts, and VNC Apple ARD + MS-Logon II auth.

### Added

- **SSH Live Latency Badge & Nested Host Folders (`pawsh.ssh`)**: Added zero-idle-wakeup periodic `session.ping()` RTT monitoring (configurable in **Preferences → SSH**, paused when disconnected/disabled) displaying High-Contrast-aware latency badges (`< 80 ms` green, `80–200 ms` amber, `> 200 ms` red) on tabs, status bar, and SSH sidebar; migrated flat host `group` values seamlessly to slash-separated nested folder trees (`Prod/EU/DB`) with sidebar drag-and-drop and a keyboard-accessible **Move to folder…** modal.
- **Containers Full Lifecycle Controls, Inspect, Live Stats & Port Forwarding (`pawsh.containers`)**: Added off-UI-thread Start, Stop, Restart, and confirmation-gated Remove / `kubectl delete pod` controls (for Docker, Podman, nerdctl, and Kubernetes, local & remote via SSH), validated published port inspection with Copy/Open actions, managed `kubectl port-forward` tunnels (startup timeout, `kill_on_drop`, deterministic cleanup on hot-disable), bounded streaming searchable JSON **Inspect** modal (2 MiB cap), and on-demand **Live Stats** modal with immediate abort and zero background polling when closed.
- **RDP Sandboxed Drive Redirection, Local Audio, RD Gateway & Multi-Monitor (`pawsh.rdp`)**: Added pure-Rust `rdpdr` drive redirection with `O_NOFOLLOW` fd-pinned canonicalized path-jail sandboxing (blocking `../` and TOCTOU symlink escapes, optional read-only mode), `rdpsnd` PCM audio decoding (`Play Locally` + live Mute toggle via pluggable pure-Rust `AudioSink`), pure-Rust `rustls` HTTPS RD Gateway tunneling with OS Keychain-only zeroized credentials and fatal auth/TLS error classification (preventing AD lockout retries), and multi-monitor layout configuration (`CS_MONITOR` + dynamic MS-RDPEDISP updates capped to `8192×4320` with shared-edge validation).
- **VNC Apple ARD & UltraVNC MS-Logon II Authentication (`pawsh.vnc`)**: Added pure-Rust Apple ARD (RFB security type `30`, Diffie-Hellman + MD5 + AES-128-ECB with strict modulus DoS cap) and UltraVNC MS-Logon II (RFB security type `113`, 64-bit Diffie-Hellman + DES-CBC) authentication with zeroized credential buffers while preserving VeNCrypt TLS priority and cleartext-auth confirmation gating on unencrypted transports.
- **Native Pure-Rust FIDO2 / Hardware Security Keys on macOS & Linux (`pawsh-ssh`, `pawsh.ssh`)**: Implemented a pure-Rust CTAP2 HID stack (CTAPHID framing/reassembly, canonical CBOR, `GetInfo`, `ClientPin` v1/v2 over ECDH P-256 + AES-256-CBC + HMAC-SHA-256, and `GetAssertion` for `sk-ed25519` and `sk-ecdsa`) backed directly by Linux `/dev/hidraw*` and macOS `IOKit.framework` `IOHIDManager` with zero C/CMake/`libhidapi` build dependencies. Wired live `UPNEEDED` touch prompts, FIDO2 PIN entry with zeroized buffers, and `CTAPHID_CANCEL` cancellation directly into Pawsh's bilingual SSH prompt UI.
- **Per-Host Keychain-Backed TOTP (RFC 6238) & Keyboard-Interactive Auto-Fill (`pawsh-ssh`, `pawsh.ssh`)**: Added pure-Rust RFC 6238 TOTP (`SHA1`/`SHA256`/`SHA512`, 6/8 digits, configurable period) with secrets stored strictly in the OS keychain (never in `config.toml` or host JSON), `otpauth://` URI paste auto-population in the Host Editor, automatic keyboard-interactive MFA prompt matching & submission with a 1-attempt loop guard, and a live TOTP code + countdown copy modal with zero idle wakeups when closed.
- **Dynamic Runtime-Loaded GSSAPI / Kerberos Authentication (`pawsh-ssh`, `pawsh.ssh`)**: Wired RFC 4462 `gssapi-with-mic` authentication into `russh` using dynamic runtime loading of system Kerberos libraries (`GSS.framework` on macOS, `libgssapi_krb5.so.2` on Linux, `Secur32.dll` SSPI on Windows) with zero C build-time dependencies, bounded KDC timeouts, RFC 2744 status masking, and automatic fallback when Kerberos libraries or tickets are unavailable.
- **In-Band ZMODEM & trzsz Terminal File Transfers (`pawsh-term`, `pawsh-app`)**: Added a pure-Rust, zero-new-dependency ZMODEM (`rz`/`sz`) and `trzsz` (`trz`/`tsz`) transfer engine integrated directly into the terminal worker stream for both local PTY and SSH sessions. Supports CRC-16/CRC-32 framing, `ZRPOS` crash-recovery resume, recursive directory transfers with zlib compression and MD5 verification, drag-and-drop `trzsz` uploads (gated to idle non-alt-screen prompts with off-UI-thread probing), strict path-traversal/zip-bomb/unexpected-frame protection, non-blocking native file/save pickers, fuzz-ready decoders, and a bilingual (`en` + `zh-CN`) Z5 progress modal with speed, ETA, and clean cancel (`ZCAN` / `#FAIL:`).
- **Serial XMODEM, XMODEM-1K & YMODEM Transfers (`pawsh.serial`)**: Added pure-Rust XMODEM (checksum & CRC-16 with automatic `NAK` fallback), XMODEM-1K (1024-byte `STX`), and YMODEM (multi-file batch Block 0) send & receive protocols to `pawsh.serial` with non-blocking serial stream hijacking, `[CAN, CAN]` cancellation, path-traversal sanitization, fuzz-ready block decoding, and a bilingual live progress/cancel strip in the serial toolbar.
- **OpenSSH Config Completeness & `Match` Block Evaluation (`pawsh-ssh`)**: Completed first-match-wins parsing and full runtime wiring for `StrictHostKeyChecking` (`yes`/`accept-new`/`no`/`ask`, unconditionally rejecting `@revoked` keys), `UserKnownHostsFile`/`GlobalKnownHostsFile` (multi-file, `none`, `~`/`%` tokens), `HostKeyAlias`, prompt-aware `ConnectTimeout` (including `ProxyJump` `direct-tcpip`), `ConnectionAttempts`, `RemoteCommand` + `RequestTTY`, bounded-timeout `AddKeysToAgent`, `ServerAliveInterval`/`ServerAliveCountMax`, `ForwardX11Timeout`, `Tag`, and `+`/`-`/`^` algorithm overrides (`Ciphers`, `KexAlgorithms`, `HostKeyAlgorithms`, `MACs`, `PubkeyAcceptedAlgorithms`/`PubkeyAcceptedKeyTypes`). Added `Match exec` (safe opt-in with bounded 3s timeout, `kill_on_drop`, and CVE-2023-51385 token validation), `Match localnetwork` (IPv4/IPv6 CIDR + `!` negation via pure-Rust OS interface enumeration), and `Match tagged` evaluation.
- **Per-Host Legacy Device Compatibility Mode (`pawsh-ssh`, `pawsh.ssh`)**: Kept modern SSH defaults strictly free of weak SHA-1 and AES-CBC algorithms while adding an explicit per-host **Legacy compatibility** toggle in the SSH Host Editor (`legacy_compatibility`, default `false`) for older routers, switches, and embedded devices. Legacy-enabled hosts display clear bilingual `LEGACY` warning badges in the sidebar, tab strip, and status bar plus a persistent terminal-top warning banner during active sessions.
- **SFTP 2.0 Parallel Transfers, ETA & Auto-Resume (`pawsh-ssh`, `pawsh.sftp`)**: Replaced sequential queueing with configurable parallel transfers (`1–8`, default `3` in **Preferences → SFTP**), rolling transfer speed, per-file and aggregate queue progress/ETA, and automatic verified-offset resume after transient disconnects or partial failures (falling back safely to full transfer when a server rejects offset seek).
- **SFTP Folder Compare & 1-Way / 2-Way Sync (`pawsh-ssh`, `pawsh.sftp`)**: Added non-blocking recursive local-vs-remote folder comparison by size/mtime or optional SHA-256 hash (`check-file-name`/`check-file-handle` with SSH `sha256sum` fallback), backed by a mandatory Dry-Run Preview modal with per-file checkboxes, empty-directory creation, and explicit conflict resolution.
- **SFTP Server-Side Operations, File-Type Icons & Persistent Transfer History (`pawsh-ssh`, `pawsh.sftp`)**: Added POSIX-escaped server-side `tar.gz`/`zip` archive & extract, Create Symlink (`SSH_FXP_SYMLINK`), Change Owner (`chown`), Server-Side Copy (`copy-data` with escaped `cp -RP` fallback), semantic file-type icons in the SFTP browser, and serialized off-UI-thread Transfer History with Retry & Clear actions.
- **Connect via SSH Host for RDP & VNC (`pawsh-plugin-api`, `pawsh.ssh`, `pawsh.rdp`, `pawsh.vnc`)**: Added a decoupled `SshJumpTunnelProvider` service in `pawsh-plugin-api` implemented by `pawsh.ssh` and a **Via SSH Host** selector in RDP and VNC connection dialogs (`via_ssh_host_id` on `RdpProfile` / `VncProfile`). Connecting automatically opens a loopback-only ephemeral `-L` forward (`127.0.0.1:<ephemeral>`, reusing active SSH sessions or dialing with full `ProxyJump` support), preserves logical remote hostnames for TLS/TOFU verification, shows a live `via <ssh-host> -> 127.0.0.1:<port>` status badge, and deterministically tears down the tunnel on disconnect, cancellation, error, or SSH plugin disable.
- **Quick DB Port Forward Templates in SSH Tunnels (`pawsh.ssh_tunnels`, `pawsh.ssh`)**: Added one-click ephemeral local forward templates (plus Command Palette entries) for **PostgreSQL (5432)**, **MySQL (3306)**, **Redis (6379)**, **MongoDB (27017)**, and editable **Custom** ports over any saved SSH host, automatically copying `127.0.0.1:<port>` to the clipboard with bilingual confirmation toasts, in-flight cancellation, and one-click copy/stop controls.

## [1.10.0] - 2026-12-27

### Highlights

Delivers Phase 3 — **AI Assistant 2.0** across all 5 BYOK providers (OpenAI, Anthropic, Gemini, OpenAI-Compatible, Ollama): upgrades responses to **pure-Rust real-time SSE/NDJSON streaming** with Stop/Esc cancellation and collapsible `<think>`/reasoning disclosures; launches an interactive **multi-turn Chat mode** with per-session and per-workspace Cloud Sync Vault–encrypted persistence, 5 P1.5-redacted terminal context chips, and streaming-safe Markdown code blocks; adds **per-provider `max_tokens`/`temperature`**, an async **Fetch Models** picker, RFC 9110 **`Retry-After` 429/5xx backoff**, and **token usage + USD cost tracking**; introduces an **approval-gated AI Agent mode** with a pure-Rust **MCP client** (stdio & Streamable HTTP), an opt-in **`pawsh mcp` IPC server** protected by timed default-deny approval modals, and a rotating `0o600` JSONL audit log; and hardens the AI plugin with a **123-test** comprehensive verification suite alongside titlebar button visibility controls, middle-click context menus, and terminal/protocol fixes.

### Added

- **Approval-Gated AI Agent Mode & Audit Log (`pawsh.ai`)**: Added `Agent` mode (`pawsh.ai.agent`) to the AI overlay and Command Palette proposing structured multi-step plans (`RunCommand`, `ReadFile`, `McpTool`, `Complete`) with mandatory explicit per-step approval (never auto-executing), 4-tier hazard classification with `PROD`/`STAGING` checkbox + typed confirmation double-confirm (locking Insert until confirmed), bounded symlink-safe (`O_NOFOLLOW`) 64 KiB binary-guarded file reads with P1.5 secret redaction before model feedback, bounded cancellable post-exit pipe draining, immediate stop on failure/reject/cancel/`max_agent_steps`/hot-disable, and a serialized private (`0o600`) rotating JSONL audit log (`ai-agent-audit.jsonl`).
- **Pure-Rust MCP Client — Stdio & Streamable HTTP (`pawsh.ai`)**: Added a pure-Rust JSON-RPC 2.0 MCP client supporting local stdio subprocesses (`kill_on_drop`, 4 MiB framing, timeouts) and remote Streamable HTTP (`application/json` + incremental keep-open `text/event-stream` SSE, `Mcp-Session-Id`, strict redirect rejection, OS Keychain-only zeroized auth tokens), with **Preferences → AI → MCP Servers** CRUD, async tool discovery (**Test / Refresh Tools**), and per-tool `Ask`/`Deny` policies.
- **Optional Opt-In Pawsh MCP Server (`pawsh-app`)**: Added a disabled-by-default `pawsh mcp` stdio MCP bridge over Pawsh's local IPC (**Preferences → Workspace & Window → MCP Server**) exposing `list_sessions`, full-buffer P1.5-redacted `read_scrollback`, and `send_text`, each strictly gated by a timed bilingual in-app approval modal with target-session pinning, embedded CR/LF hazard escalation, and default-deny timeout.
- **AI Multi-Turn Chat Mode (`pawsh.ai`)**: Added an interactive multi-turn **Chat** mode (`pawsh.ai.chat`) alongside Generate, Explain & Fix, and Summarize in the AI Assistant drawer/overlay and Command Palette, streaming bounded alternating conversation history across all 5 BYOK providers (inheriting per-provider `max_tokens`/`temperature`, pre-stream 429/5xx `Retry-After` backoff, and dispatched-model token/cost attribution) with Stop/Esc partial-turn preservation, per-message collapsible `<think>` reasoning disclosures, and live P1.5 secret redaction counts + outbound payload previews.
- **Per-Session & Per-Workspace Encrypted Chat Persistence (`pawsh-plugin-api`, `pawsh.ai`, `pawsh.cloud_sync`)**: Added session-scoped and workspace-scoped conversation management (**New**, inline **Rename**, two-step confirmed **Delete**) persisted atomically off the UI thread with `0o600` permissions; automatically encrypts chat history at rest using `ring` AES-256-GCM + HKDF-SHA256 + AAD whenever Cloud Sync Vault is active and unlocked (via a decoupled `ServiceRegistry` key provider), surfacing locked/corrupt/decrypt errors explicitly without overwriting disk files.
- **Attachable Terminal Context Chips & Streaming-Safe Markdown Code Blocks (`pawsh-plugin-api`, `pawsh-app`, `pawsh.ai`)**: Added interactive P1.5-redacted context chips (**Selection**, **Last Command Block**, **CWD**, non-blocking 2s-timeout **Git Status**, and **Recent Errors**) and a pure-Rust streaming-safe Markdown renderer whose fenced code blocks include **Insert** (strips `<think>`, checks hazards, honors `PROD`/`STAGING` elevated review, never auto-executes) and **Copy** actions.
- **AI Assistant Configurable Limits & Async Model Picker (`pawsh.ai`)**: Added per-provider configurable `max_tokens` (64–128,000, replacing the hardcoded 1,024 limit) and `temperature` (honoring Anthropic's 0.0–1.0 range and automatically omitting temperature for OpenAI `o1`/`o3`/`o4` reasoning models), plus a non-blocking **Fetch Models** picker in **Preferences → AI** for OpenAI, Anthropic, Gemini (`generateContent`-capable models), OpenAI-Compatible, and Ollama alongside manual custom model entry.
- **AI Automatic 429/5xx Backoff & `Retry-After` Resilience (`pawsh.ai`)**: Added configurable pre-stream retry with exponential backoff, bounded jitter, and RFC 9110 `Retry-After` (delta-seconds and HTTP-date, capped at 60s) for HTTP 429/5xx (including Anthropic 529) and transient connection drops, with live retry countdown indicators and immediate cancellation on Stop/Esc/disable.
- **AI Token Usage & Estimated Cost Tracking (`pawsh.ai`)**: Captured prompt, completion, reasoning, and cached input token usage across all 5 providers' streaming and non-streaming responses; added per-message and per-session cumulative token + estimated USD cost badges in the AI drawer/overlay and an editable, resettable USD/1M pricing table in **Preferences → AI** (`$0.00` for local Ollama, tokens-only display for unpriced custom models).
- **AI Assistant Real-Time Streaming, Cancellation & Reasoning Blocks (`pawsh.ai`)**: Upgraded all 5 BYOK providers (OpenAI, Anthropic, Gemini, OpenAI-Compatible, Ollama) to incremental pure-Rust SSE/NDJSON streaming with bounded buffer limits, UTF-8/CRLF chunk-boundary safety, idle/overall timeouts, a bilingual Stop button (`Esc`) that aborts in-flight requests cleanly while preserving partial output, and a collapsible Reasoning disclosure for structured thinking deltas and `<think>` blocks strictly stripped from extracted shell commands.
- **Titlebar Toolbar Button Visibility & Middle-Click Context Menu (`pawsh-config`, `pawsh-ui`, `pawsh-app`)**: Added **Preferences → Workspace & Window** settings to show, hide, or reset individual left/right titlebar toolbar buttons, and added a `ContextMenu` option to `terminal.middle_click_action` (#18).

### Fixed

- **AI Assistant Test Hardening & Edge-Case Fixes (`pawsh.ai`)**: Expanded the `pawsh-plugin-ai` test suite to 123 tests covering all 5 provider streaming parsers (SSE/NDJSON, split UTF-8, `<think>` separation, error envelopes), P1.5 secret redaction across all 5 AI workflows, shell hazard classification (`dd of=/dev/*`, segment-scoped base64-piped execution, split/long-flag `rm`, chained commands, `PROD`/`STAGING` double-confirm), encrypted chat persistence tamper/no-downgrade guards, approval-gated Agent Mode (`ReadFile`/`RunCommand`/`McpTool`/audit log), and mock stdio/Streamable HTTP MCP servers; fixed Anthropic cached-input token merge, Gemini `promptFeedback.blockReason` fallback, JSON-escaped MCP secret preview redaction, unclosed-PEM truncation scrubbing (`[A-Z0-9 ]*` marker grammar), and shell safety rule gaps.
- **Terminal Rendering, Containers & Protocol Connection UI Fixes (`pawsh-components`, `pawsh-app`, `pawsh.containers`, `pawsh.rdp`, `pawsh.vnc`, `pawsh.telnet`, `pawsh.serial`, `pawsh.mosh`, `pawsh.ssh`, `pawsh.command_palette`)**: Locked Tier 2 terminal glyph columns and guarded grid-compressing ligatures; reused existing container tabs and eliminated container sidebar refresh flicker (#17); and fixed protocol connection edit/delete actions and button click propagation across quick-connect surfaces.

## [1.9.0] - 2026-12-27

### Highlights

Transforms the day-to-day terminal experience across Phase 2: adds **OSC 133 prompt navigation**, last-command/output actions, env-isolation-guarded command rerun, and scrollbar/minimap prompt ticks; introduces **automatic zero-rc-edit shell integration** for zsh, bash, fish, pwsh, and nushell plus opt-in SSH remote bootstrap; brings **per-profile and per-host appearance overrides** with embedded real-time previews and Environment Isolation auto-theming; launches a pure-Rust **`redb` command history store** with fish-style inline ghost text, a bilingual **Ctrl+R** fuzzy search overlay, and opt-in encrypted Cloud Sync history; and polishes terminal emulation with soft-wrapped search, optional keychain-encrypted scrollback persistence, embedded `pawsh` terminfo + configurable `TERM`, SGR-Pixel mouse (1016), split pane rotation, WCAG minimum contrast, Unicode 15.1 ambiguous width, opt-in experimental Bidi, and modular Kitty graphics (`t=f`/`t=t`/`t=s`, `U=1` placeholders, animations).

### Added

- **Soft-Wrapped Search, Embedded `pawsh` Terminfo & Configurable `TERM`, SGR-Pixel Mouse (1016) & Pane Rotation (`pawsh-core`, `pawsh-config`, `pawsh-term`, `pawsh-ssh`, `pawsh-app`, `pawsh.split_panes`, `pawsh.search`, `pawsh.minimap`, `pawsh.ssh`)**: Joined consecutive soft-wrapped rows during terminal search with accurate multi-row highlight spans across `TerminalCanvas` and the minimap; bundled an embedded `pawsh` terminfo definition and pure-Rust extended ncurses compiler/installer (`TERMINFO_DIRS`) alongside configurable `terminal.term` for both local PTY and SSH (plus per-host SSH `term` override); added DECSET 1016 SGR-Pixel mouse reporting; and added clockwise/counter-clockwise split pane rotation commands with conflict-free shortcuts.
- **Optional Encrypted Scrollback Persistence, WCAG Minimum Contrast, Word Separators, Ambiguous Width & Experimental Bidi (`pawsh-core`, `pawsh-config`, `pawsh-term`, `pawsh-app`)**: Added opt-in gzip-compressed per-pane scrollback persistence on workspace restore (`workspace.persist_scrollback`, `scrollback_max_lines`, `encrypt_scrollback`) using private atomic off-thread writes (`0o600`/`0o700`), sanitized ANSI restore, and optional `ring` AES-256-GCM encryption keyed strictly via the OS keychain (with batch/process key caching and zeroized buffers); added a fast WCAG `terminal.minimum_contrast` readability floor (`Off` / `4.5 AA` / `7.0 AAA`), customizable double-click `terminal.word_separators`, Unicode 15.1 `terminal.ambiguous_width` (`narrow` / `wide`), and opt-in `terminal.experimental_bidi` per-row UAX #9 visual reordering in **Preferences → Terminal**.
- **Modular Kitty Graphics Protocol Enhancements (`pawsh-term`, `pawsh-app`)**: Split inline graphics into modular submodules and added `t=f` file, strictly sandboxed `t=t` temp-file (`O_NOFOLLOW`), and page-aligned bounded `t=s` POSIX shared-memory transmission media, `U=1` Unicode placeholders (`U+10EEEE`) for `tmux`, and basic `a=f`/`a=a`/`a=c` animation frame playback honoring memory caps with zero idle wakeups when paused, hidden, unfocused, or under reduced motion.
- **Pawsh-Owned Command History (`pawsh-core`, `pawsh-config`, `pawsh-term`, `pawsh-app`)**: Added a pure-Rust embedded `redb` command history store (`history.redb`) with automatic OSC 133 recording, idempotent first-run background shell history import (`zsh` extended/multiline/metafied, `bash`, `fish`, PowerShell), mandatory P1.5 secret redaction before write, leading-space skip, exclude regex rules, and configurable retention pruning (default 100,000 entries).
- **Fish-Style Inline Ghost Text Autosuggestions (`pawsh-core`, `pawsh-app`)**: Added dimmed inline suffix suggestions ranked by exact prefix, CWD/host boost, and frecency (skipping failed commands), with `Right`/`End` full accept, `Alt+Right` word accept, automatic alt-screen suppression, and WCAG AA contrast across all 4 High-Contrast themes.
- **Ctrl+R Fuzzy History Overlay & Encrypted Cloud Sync History Scope (`pawsh-app`, `pawsh.intellisense`, `pawsh.cloud_sync`)**: Added a bilingual (`en` + `zh-CN`) Ctrl+R search modal with directory/host/failed-only/date filters, match highlighting, metadata preview strip, `Enter` safe insert (clearing partial prompts and guarding multiline pastes), `Alt+Enter` execution routed through the env-isolation command guard, single-entry deletion, Clear History confirmation, configurable `history.ctrl_r_mode`, shared `HistoryService` hydration in IntelliSense, and an opt-in end-to-end encrypted `history` Cloud Sync scope with idempotent deduplicating merge.
- **Automatic Zero-RC-Edit Shell Integration (`pawsh-config`, `pawsh-term`, `pawsh-app`, `pawsh.command_blocks`)**: Added `terminal.shell_integration = "auto" | "manual" | "off"` (default `"auto"`) to automatically inject embedded OSC 133 (command markers & exit codes), OSC 7 (CWD), and OSC 1337 (`SetUserVar`) integration for **zsh**, **bash**, **fish**, **pwsh**, and **nushell** via private content-hashed runtime shims (`ZDOTDIR`, `--rcfile`, `XDG_DATA_DIRS`, `-NoExit -Command`, `-e`) without editing `~/.zshrc`, `~/.bashrc`, `config.fish`, or `$PROFILE`. Added a previewable, atomic legacy rc-patch cleanup tool in **Preferences → Terminal** and the Command Palette (`core.remove_legacy_shell_integration`) while keeping manual patching available under `manual` mode.
- **Opt-In SSH Remote Shell Integration Bootstrap (`pawsh-ssh`, `pawsh.ssh`)**: Added per-host `remote_shell_integration` (`Off` / `In-Memory` / `Install to ~/.config/pawsh`) in SSH host settings to bootstrap zsh/bash OSC 133/7/1337 marks on remote SSH sessions via short-line chunked in-memory injection without writing remote files (`InjectMemory`) or via an explicit `~/.config/pawsh/shell-integration.sh` install (`InstallRemote`) with bilingual session warning surfacing on failure.
- **Per-Profile & Per-Host Appearance Overrides with Live Preview (`pawsh-core`, `pawsh-config`, `pawsh-ssh`, `pawsh-ui`, `pawsh-app`, `pawsh.ssh`, `pawsh.themes`)**: Added optional per-pane appearance overrides for local terminal profiles (`[profile_appearances."<id>"]`) and SSH host profiles (`SshProfile.appearance`) covering color theme, font family, font size, line height, cursor shape & blink, pane opacity, and background image (with `~` expansion, fit mode, and image opacity). Unset fields dynamically inherit live global settings; split panes and tabs render distinct appearances simultaneously, and editing or resetting overrides updates already-open panes immediately. Both the Local Profile Appearance dialog (**Preferences → Terminal**) and **SSH Host Editor** include a collapsible Appearance section with an embedded real-time mini terminal preview card and non-blocking background image picker (works in both full and Core-only builds).
- **Environment Isolation Automatic Theme & Subtle Background Tint (`pawsh.env_isolation`)**: Added opt-in per-environment-tier automatic theme switching and subtle contrast-checked terminal background tinting (with adjustable tint intensity), strictly suppressed under High Contrast themes to preserve WCAG AAA legibility and cleanly reverted on plugin hot-disable.
- **OSC 133 Prompt Navigation & Command Actions (`pawsh-core`, `pawsh-term`, `pawsh-plugin-api`, `pawsh-app`, `pawsh.command_blocks`)**: Added Core actions `core.prev_prompt`, `core.next_prompt`, `core.select_last_output`, `core.copy_last_output`, `core.copy_last_command`, and `core.rerun_last_command` (available in both full and `--no-default-features` Core builds and registered in the Command Palette with conflict-free defaults: `Cmd+Up`/`Cmd+Down`/`Cmd+Alt+A` on macOS, `Ctrl+Alt+Up`/`Ctrl+Alt+Down`/`Ctrl+Alt+A` on Windows/Linux). Re-running commands via `core.rerun_last_command` or the new Command-Block overlay **Rerun** button automatically passes through the Environment Isolation command guard (PROD/STAGING confirmation & blocking) and skips alternate-screen TUI apps.
- **Scrollbar & Minimap Prompt Mark Ticks (`pawsh-app`, `pawsh.minimap`)**: Added exit-status-colored OSC 133 prompt tick markers along the terminal scrollbar and in the Minimap plugin (with a configurable Settings toggle, High-Contrast theme support, and incremental cache reuse).

## [1.8.1] - 2026-12-26

### Highlights

Delivers Phase 1 security, reliability, input, and UI readability hardening across the workspace: validates and substitutes SSH X11 forwarding cookies with `ForwardX11Trusted` and `ForwardX11Timeout` enforcement, guards VNC cleartext password fallbacks behind TLS VeNCrypt preference and a timed confirmation modal, automatically redacts secrets before outbound AI requests with a shared `SecretRedactor`, protects `config.toml` from silent loss via atomic backups and read-only recovery mode, adds macOS Option-as-Alt and non-US keyboard layout support, removes SFTP mutex contention with configurable per-request timeouts and non-blocking filesystem I/O, surfaces silent failures across Recorder, SSH, RDP, Cloud Sync, and the terminal worker, wires motion-aware `terminal.visual_bell` after auditing all 80 `AppConfig` keys, and fixes tab/segmented control hover text readability across all 14 built-in Light, Dark, and WCAG AAA High-Contrast themes.

### Added

- **Motion-Aware Visual Bell & Dead Config Audit (`pawsh-config`, `pawsh-app`)**: Wired `terminal.visual_bell` end-to-end with a zero-reflow, pane-isolated visual bell perimeter highlight driven by `MotionPolicy` (smooth monotonic ease-out pulse with zero idle redraw churn once complete, non-flickering static border hold under Reduced Motion / `MotionPreset::Off`, WCAG AAA zero-wash high-contrast perimeter borders across all 4 High-Contrast themes, `ui_rem`/`DensityMetrics` scaling, and full `--no-default-features` Core support), added a bilingual (`en` + `zh-CN`) **Preferences → Terminal → Bell** toggle and search indexing, and audited all 80 `AppConfig` fields confirming zero remaining dead `config.toml` keys.
- **macOS Option-as-Alt & Non-US Keyboard Layouts (`pawsh-config`, `pawsh-app`)**: Added configurable `terminal.option_as_alt` (`none` / `left` / `right` / `both`, default `none`) preserving native `@`, `€`, `{`, `}`, `[`, `]`, `\`, `|`, `~`, and dead-key accents on German (QWERTZ), French (AZERTY), Swedish/Nordic, and Japanese (JIS) keyboards while supporting hardware Left/Right Option Meta/Alt escape sequences. Removed US-QWERTY assumptions for shifted printable keys without regressing Kitty Keyboard Protocol encodings, and added **Preferences → Terminal → Keyboard** controls plus Command Palette switching actions.
- **AI Assistant Secret Redaction (`pawsh-core`, `pawsh.ai`, `pawsh.recorder`)**: Extracted shared `SecretRedactor` into `pawsh-core` (reused by Session Recorder) to automatically scrub AWS keys, JWTs, passwords/tokens (CLI/JSON/YAML), PEM private keys, GitHub/GitLab/Slack/API tokens, HTTP `Authorization` headers, and database credentials before any outbound AI request, with a live redaction counter badge, collapsible **"Preview what will be sent"** payload disclosure, and persisted allowlist/denylist regex rules in AI Preferences.

### Fixed

- **Tab & Segmented Control Hover Readability (`pawsh-components`, `pawsh-ui`, `pawsh-app`, `pawsh.tabs`)**: Fixed an alpha-replacement bug (`Hsla::alpha`) in `SegmentedControl` and matching OOBE/titlebar translucent-token hover overrides that rendered opaque bright-white hover fills in Dark themes and dark-charcoal hover fills in Light themes, making hovered tab labels unreadable (e.g., Preferences → Motion live preview). Added WCAG-verified hover, pressed, and selected color resolution across `SegmentedControl`, `SegmentedOption`, `TabPill`, `NavRailItem`, and Tabs sidebar rows (`>= 4.5:1` across all standard Dark & Light themes and `>= 7.0:1` WCAG AAA across all 4 High-Contrast themes), plus zero-frame hover styling under `LowEnd`/`Minimal`/`Off` motion modes.
- **Surface Silent Failures Across Recorder, SSH, RDP, Cloud Sync & Terminal Worker (`pawsh-term`, `pawsh-ssh`, `pawsh.recorder`, `pawsh.ssh`, `pawsh.rdp`, `pawsh.cloud_sync`)**: Replaced silent failure swallowing across five subsystems with explicit, actionable error surfacing and safe resource bounds: session recorder/auto-logger write and flush I/O failures now stop cleanly and show a bilingual (`en` + `zh-CN`) error toast plus a red `REC ERR`/`LOG ERR` status indicator; SSH interactive channel requests (`agent_forward`, X11, `set_env`, PTY, shell) now send `want_reply=true` and surface server denials of explicit requests and OS keychain save failures as a dismissible bilingual terminal-top warning banner and toast; SSH and RDP interactive prompts (including the RDP TOFU certificate prompt, migrated off blocking `std::sync::mpsc::recv` to async `tokio::sync::oneshot` with fingerprint-pinned TLS reconnect) now enforce timeouts and cancellation with automatic cleanup; Cloud Sync now checks WebDAV `MKCOL` responses (`201`/`405` accepted, `401`/`403`/`409`/`5xx` surfaced) and rejects corrupted config, history, and remote sync envelopes instead of silently defaulting or overwriting; and the terminal worker command channel is now bounded with non-blocking 16 KiB chunked backpressure and strict FIFO ordering for multi-megabyte pastes.
- **SFTP Concurrency, Per-Request Timeouts & Non-Blocking Filesystem I/O (`pawsh-ssh`, `pawsh.sftp`)**: Removed the outer `Mutex<SftpClient>` bottleneck in favor of lock-free shared `Arc<SftpClient>` multiplexing (with `&self` channel reopen and zero locks held across network I/O or transfer conflict prompts) so directory browsing and file metadata queries stay responsive during large transfers. Added configurable per-request SFTP timeouts (`SftpError::Timeout`, default 30s, 5–300s in the new bilingual **Preferences → SFTP** tab with live propagation to active connections and leak-free pending-request cleanup), and offloaded all synchronous `std::fs` operations in the SFTP plugin to `tokio::fs` / `spawn_blocking`.
- **Config Loss Protection & Read-Only Recovery Mode (`pawsh-config`, `pawsh-app`)**: Prevented malformed `config.toml` files from being silently overwritten on startup or hot-reload by atomically backing up broken files to `config.toml.broken-<UTC>` (retaining the latest 5 backups), keeping the last-known-good configuration active on invalid hot-reload edits, refusing `save_config` writes while in read-only recovery mode, and surfacing a persistent bilingual (`en`/`zh-CN`) workbench recovery banner with TOML error line/column diagnostics plus non-blocking **Open file**, **Reload**, and **Reset to defaults** actions.
- **SSH X11 Forwarding Cookie Validation, Substitution & Timeout Enforcement (`pawsh-ssh`)**: Validated incoming forwarded X11 connection-setup packets in both big-endian (`'B'`) and little-endian (`'l'`) byte orders with strict length limits and read timeouts, rejecting non-`MIT-MAGIC-COOKIE-1` or mismatched cookies via constant-time comparison before dialing the local X11 server. Added a pure-Rust binary `.Xauthority` parser with timed `xauth list` fallback to substitute the real local cookie (zeroizing sensitive buffers and preserving 4-byte padding), honored `ForwardX11Trusted` via isolated `xauth generate ... untrusted timeout <N>` (warning and falling back to the real cookie when unavailable), and enforced `ForwardX11Timeout` expiry (default 20 min untrusted, `0` disables) including `~/.ssh/config` parsing.
- **VNC TLS VeNCrypt Preference & Cleartext-Auth Guard (`pawsh.vnc`)**: Prioritized encrypted VeNCrypt TLS subtypes (`X509Vnc`/`X509Plain`/`X509None` over `TLSVnc`/`TLSPlain`/`TLSNone`) ahead of unencrypted fallbacks in `Auto` mode, added a per-profile `allow_insecure_auth` toggle (default off, backward-compatible with existing profiles), and gated unencrypted `VncAuth` / `VeNCrypt Plain` connections behind a timed bilingual confirmation modal before any credentials are transmitted.

## [1.8.0] - 2026-12-26

### Highlights

Introduces **Comfortable vs Compact UI Density** across the entire design system, adds cross-platform **OS High Contrast** detection with 4 curated **WCAG AAA High Contrast** built-in themes, delivers major GPU/VRAM/CPU efficiency wins across acrylic backdrops, incremental minimap sampling, motion controllers, and telemetry hysteresis, and completes a sweeping architecture modularization and shared-primitive deduplication pass (`-20k` net lines).

### Added

- **Comfortable vs Compact UI Density (`pawsh-config`, `pawsh-components`, `pawsh-ui`, `pawsh-app`, built-in plugins)**: Added `UiDensity` (`Comfortable` / `Compact`) in **Preferences → Workspace & Window → Interface Scaling & Density** plus Command Palette actions (`Toggle Compact UI Density`, `Switch to Comfortable UI`, `Switch to Compact UI`) that sync live across windows. Backed by precomputed `const DensityMetrics` token sheets (`pawsh-components/src/density.rs`) that compose orthogonally with `UiScale` (`pawsh-components/src/scale.rs`) across titlebars, tabs, status bars, sidebars, settings modals, drawers, popovers, and plugin UIs.
- **OS High Contrast Detection & 4 Built-in WCAG AAA High Contrast Themes (`pawsh-core`, `pawsh-ui`, `pawsh-app`, `pawsh.themes`, `pawsh.window_effects`)**: Added event-driven cross-platform OS High Contrast monitoring (`crates/pawsh-ui/src/system_high_contrast.rs`: Windows `SPI_GETHIGHCONTRAST` + `GetSysColor` + Win32/registry listener with 0% idle CPU, macOS AppKit `accessibilityDisplayShouldIncreaseContrast`, and Linux XDG Desktop Portal / GNOME `gsettings` / KDE `kdeglobals`). Added 4 curated WCAG AAA built-in themes (`High Contrast Dark`, `High Contrast Light`, `High Contrast Amber`, `High Contrast Desert`, expanding built-in themes to 14), **Auto-Apply System High Contrast** preferences and toggle command (`pawsh.themes.toggle_auto_high_contrast`), a `Contrast` filter chip, automatic High Contrast seeding in OOBE, and automatic blur/acrylic/system-accent suppression under High Contrast.
- **Shared Core Primitives, Form Helpers & Criterion Benchmarks (`pawsh-core`, `pawsh-plugin-api`, `pawsh-components`, `pawsh-motion`, `pawsh-ui`)**: Centralized crash-safe atomic file writes (using Win32 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on Windows) and tilde expansion (`pawsh_core::fs`), byte/rate/duration/UTF-8 formatters (`pawsh_core::fmt`), canonical Hex+ASCII dump & Hex Send parser (`pawsh_core::hex_dump`), numeric clamping (`pawsh_core::num`), UTC epoch/calendar math (`pawsh_core::time`), single-pass split-tree mutation reporting (`resize_pane_with_path`, `equalize_with_changes`), `PluginActions` action builders, shared `FormField`/`FormKeyDispatch` form helpers, and new Criterion benchmarks (`acrylic_bench`, `motion_bench`, `theme_bench`).

### Changed

- **GPU/VRAM Backdrop Quality Tiers, Incremental Minimap & Idle-Wakeup Reduction (`Cargo.toml`, `pawsh-components`, `pawsh-motion`, `pawsh-term`, `pawsh-app`, `pawsh.telemetry`, `pawsh.minimap`)**: Added `BackdropQualityTier` (`Full` / `BalancedLite` / `Flat`) with a 43× smaller `256×256` micro-grain texture (256 KiB), 4× downscaled backdrop blur (`max 320×200`), 150 ms resize/overlay throttle, cursor-blink-invariant `content_fingerprint`, hardware `sqrt` sRGB conversion, zero inset SDF shadows on cards/docked panels, and `[profile.release.package.pawsh-components] opt-level = 3`. Upgraded minimap sampling to phase-stable `O(dirty_rows)` incremental bucket reuse with lock-free worker-side `ArcSwap` publication, added cached durations and same-timestamp short-circuiting to motion controllers, and added quantized display-bucket hysteresis (`TelemetrySnapshot::display_changed`) to eliminate idle telemetry redraw chatter.
- **Workbench, Terminal Pane & Component Modularization (`pawsh-app`, `pawsh-components`, `pawsh-ui`, built-in plugins)**: Decomposed monolithic `workbench/mod.rs`, `workbench/actions.rs`, `terminal_pane/mod.rs`, and `pawsh-components/src/lib.rs` tests into focused submodules, removed deprecated `pawsh-ui/src/widgets.rs`, and migrated all built-in plugins to shared `pawsh_core`, `PluginActions`, `FormField`, and `DensityMetrics` APIs.

### Fixed

- **Stale OSC 9;4 Progress Cleanup on Disconnect/Reconnect (`pawsh-term`)**: Cleared stale OSC 9;4 progress indicators whenever a session transport disconnects, exits, or hot-swaps so parked and reconnected tabs never retain outdated progress bars.

## [1.7.12] - 2026-12-25

### Highlights

Adds a zero-allocation native OS crash handler and standalone Rust panic crash reports with expanded operational logging across transports, plugins, and workbench lifecycles, fixes UTF-8 byte-slicing and nested motion-state panics (including non-ASCII Windows SSH key paths), and completes a comprehensive UI-scaling layout pass across all modals, popovers, drawers, and settings tabs.

### Added

- **Native OS Crash Handler & Standalone Panic Crash Reports (`pawsh-core`, `pawsh-app`)**: Added `crash_handler` with lock-free, allocation-free double-buffered native crash capture (`SetUnhandledExceptionFilter` + `RtlCaptureStackBackTrace` on Windows; async-signal-safe `sigaction` for `SIGSEGV`/`SIGABRT`/`SIGBUS`/`SIGFPE`/`SIGILL` on Unix), standalone `pawsh-crash-*.log` panic reports with captured backtraces and automatic retention pruning (`DEFAULT_MAX_CRASH_FILES`), an emergency synchronous write fallback when the background writer is unavailable or disabled, and startup detection of prior crash reports.
- **Expanded Operational Diagnostics & Live Log Rotation (`pawsh-core`, `pawsh-config`, `pawsh-plugin-api`, `pawsh-plugin-runtime`, `pawsh-term`, `pawsh-ssh`, `pawsh-app`, plugins)**: Added `IsolatedPanicGuard` so caught plugin panics log their exact panic payload (`extract_panic_payload`) without emitting false fatal crash reports, wired live log-rotation size/retention updates (`LogGuard::update_rotation`) and `PAWSH_LOG` / `stderr_enabled` overrides, logged file/line/thread-ID metadata and shutdown telemetry summaries (`log_shutdown_summary`), and added structured lifecycle/error tracing across PTY/SSH/RDP/VNC/Mosh/Mux/Serial/Telnet/Container transports, SFTP/SCP transfers, AI requests, Cloud Sync, IPC, updater, and workbench sessions.

### Fixed

- **UTF-8 Slicing, Nested Motion State & SSH Config Sync Panics (`pawsh-core`, `pawsh-motion`, `pawsh-ssh`, `pawsh-plugin-ssh`, `pawsh-app`)**: Fixed `RgbColor::from_hex` and `parse_ssh_command` (`-o ProxyJump`) so multi-byte UTF-8 inputs never panic on byte slices, exited `window.with_element_state` before child rendering in `MotionValueElement::request_layout` to prevent re-entrant element-state borrow panics on nested animations, fixed Windows case-insensitive home-prefix stripping in `format_ssh_path` for non-ASCII paths (e.g. `D:\工作\密钥\id_ed25519`), fixed multi-alias `Host` block splitting when removing an earlier duplicate block shifts indices or leaves only wildcard patterns, and added full-lifecycle SSH host-editor GPUI regression tests.
- **Modal Width Collapse & Cross-App UI Scaling Layout Audit (`pawsh-components`, `pawsh-app`, built-in plugins)**: Fixed `Modal` collapsing narrower than its requested width under presence/enter motion and focus traps by applying motion directly to the card, added viewport-aware UI-scale clamping to `Modal` and `Popover`, fixed local-profiles popover double-scaling, converted modal/drawer/popover/toolbar/settings dimensions and responsive wrap rows to `ui_rem` across Core and all built-in plugins (including RDP, VNC, SSH, SFTP, Serial, Telnet, AI, Cloud Sync, Snippets, Triggers, Search, and Desktop Pane), and expanded `ui_layout_audit` coverage across themes, locales, and UI scales (`1.0x`/`1.5x`).

## [1.7.11] - 2026-12-25

### Highlights

Adds a fast, bilingual global search bar inside **Preferences** indexing every Core tab, keybinding, plugin, and configurable setting, plus configurable starting working folders for new local terminal sessions with an integrated titlebar folder picker and split-folder commands.

### Added

- **Global Bilingual Preferences Search (`pawsh-core`, `pawsh-plugin-api`, `pawsh-ui`, `pawsh-app`, 29 built-in plugins)**: Added a two-level cached search engine and search bar inside **Preferences** indexing all 5 Core tabs (sections, controls, presets, dynamic font chains, local profiles, keybindings, plugins, and build/release info), structured `SettingsSearchItem` descriptors across all 29 configurable built-in plugins, and an automatic owner-scoped i18n key fallback (`I18nSnapshot::keys_for_owner`) for external and future plugins. Includes scope filter chips (`All`, `Settings`, `Keybindings`, `Plugins`), UTF-8/CJK-safe match highlighting, keyboard navigation, jump-to-section scroll and highlight banners, and a "Back to results" workflow.
- **Configurable New Session Working Folder & Titlebar Folder Picker (`pawsh-config`, `pawsh-app`)**: Added `NewSessionWorkingDirMode` (`Default`, `Current`, `Custom`, `Ask`) and `default_working_dir` (with `~` expansion) in **Preferences → Terminal → New Session Working Folder** with custom path input, native OS folder picker (`Browse…`), validation, and reset controls. Added a **Working Folder** selector inside the titlebar local-profiles popover (`Default`, `Current`, `Browse…`, `Reset to Default Folder`) and two new commands: **Open Folder in Split Pane…** (`core.open_folder_split`) and **New Local Tab in Current Folder** (`core.new_tab_in_current_folder`).

## [1.7.10] - 2026-12-25

### Highlights

Adds overall UI scaling (`75%–200%`) independent of terminal font size, lets users pin individual Command Palette commands to the top bar, and fixes Linux default-terminal execution for `.desktop` applications with `Terminal=true`.

### Added

- **Overall UI Scaling (`pawsh-config`, `pawsh-components`, `pawsh-ui`, `pawsh-app`, plugins)** (#11): Added a `75%–200%` interface scaling control in **Preferences → Workspace & Window → Interface Scaling** (slider, percentage readout, reset button, and `85%–200%` preset chips) plus Command Palette commands (`Increase UI Scale`, `Decrease UI Scale`, `Reset UI Scale (100%)`). Scales typography, controls, status bar, settings modal, titlebar, sidebars, tooltips, overlays, and command block collapse/copy action pills via `rem` sizing independently of the terminal font size and syncs live across windows.
- **Pin Command Palette Commands to Top Bar (`pawsh.command_palette`)** (#13): Added a Pin/Unpin icon button on pinnable command rows in the Command Palette (up to 16 pinned commands, with semantic plugin-icon fallbacks via `IconName::for_plugin`). Pinned commands render in the top bar (left-click to invoke, right-click to unpin), persist in `config.toml`, sync across windows, gracefully skip disabled plugins' commands without erasing saved pins, and include a `Clear Pinned Top-Bar Commands` command.

### Fixed

- **Linux Default Terminal Execution for `.desktop` `Terminal=true` Apps (`pawsh-app`, `pawsh.quick_launch`, `packaging/linux`, `scripts`)** (#12): Added standard terminal-emulator CLI execution flags (`-e`, `-x`, `--execute`, `--command`, `-T`/`--title`, `--workdir`, `-H`/`--hold`) and direct PTY command execution (with `/bin/sh -c` or `cmd.exe /C` fallback for single shell-command strings). Preserves the caller's working directory, suppresses OOBE and workspace restoration for ephemeral exec windows, auto-closes the tab/window on clean exit unless `--hold` is set, forwards exec requests over single-instance IPC, and advertises `X-TerminalArgExec`, `X-TerminalArgTitle`, `X-TerminalArgDir`, and `X-TerminalArgHold` in Linux `.desktop` entries.

## [1.7.9] - 2026-12-24

### Highlights

Introduces customizable Quake drop-down visor layouts with adaptive top/bottom chrome, click-to-move cursor along interactive shell command lines, configurable startup window sizing with automatic dimension memory, live search and category filtering in **Preferences → Plugins**, Windows Explorer Drive context menu integration with end-to-end Windows working-directory hardening, macOS 26+/27+ Liquid Glass SDK packaging, and binary-size release profile optimizations that keep hot-path crates at `opt-level = 3`.

### Added

- **Quake Visor Layout Customization & Adaptive Chrome (`pawsh-config`, `pawsh-ui`, `pawsh-app`, `pawsh.status_bar`, `pawsh.tabs`, `pawsh.themes`, `pawsh.window_effects`)**: Added one-click Quake layout presets (`Standard`, `Bottom Tabs`, `Minimal`, `Zen`), swappable top/bottom tab bar and status bar, compact bar heights, tab bar modes (`Always` / `2+ Tabs` / `Hidden`), status bar modes (`Full` / `Minimal` / `Hidden`), toggles to hide window controls, toolbar actions, sidebars, and accessory bars, cross-span width, edge margin, and monitor targeting, adaptive popover/context-menu/tab-drag anchoring and backdrop blur geometry, plus five new Quake commands (`Swap Tab Bar & Status Bar`, `Toggle Compact Bars`, `Toggle Zen Layout`, `Cycle Screen Edge`, `Toggle Keep Visor Open`).
- **Click-to-Move Cursor (`pawsh-config`, `pawsh-term`, `pawsh-app`)**: Click or `Alt`/`Option+Click` along the active shell command line to move the cursor cleanly to the target character—supporting OSC 133 and heuristic prompt detection, wide CJK/emoji cells, soft-wrapped multi-row commands, DECCKM/Kitty arrow-key encoding, `Alt+Click` 2D navigation in non-mouse-reporting alternate-screen editors, and a **Preferences → Terminal** mode selector (`Off` / `Alt+Click` / `Click`).
- **Configurable Startup Window Size (`pawsh-config`, `pawsh-ui`, `pawsh-app`)**: Added `WindowStartupSizeMode` (`Remember Last`, `Custom`, `Maximized`), custom logical width/height inputs and curated presets in **Preferences → Workspace & Window**, automatic memorization of last window dimensions and maximized state across sessions, and cascaded/tear-off default sizing.
- **Preferences → Plugins Search & Category Filtering (`pawsh-app`)**: Added live multi-token bilingual search (matching localized names, descriptions, plugin IDs, and categories), grouped category filter chips (`All`, `Appearance`, `Productivity`, `Remote & Transports`, `Workspace`) with active/total counters, an empty-state reset button, and stable plugin element ID hashing so filtering never swaps animation state.
- **Windows Explorer Drive Context Menu (`packaging/windows/pawsh.iss`, `scripts/test_package_manifests.py`)**: Added the `Software\Classes\Drive\shell\Pawsh` Windows Explorer drive-icon context menu entry so users can open Pawsh directly at drive roots (`C:\`, `E:\`, etc.).

### Fixed

- **Windows Working-Directory Path Hardening (`pawsh-term`, `pawsh-app`)**: Fixed the Windows Explorer `"%V"` drive-root quoting bug via `sanitize_cli_cwd_arg`, absolutized relative IPC working directories (`absolutize_ipc_cwd`), stripped conflicting shell profile CWD flags (`wsl.exe --cd`, `pwsh -WorkingDirectory`), stripped Windows verbatim `\\?\` prefixes in `LocalPtyTransport` and `VSCMD_START_DIR`, and added Windows ConPTY `cmd.exe`/`powershell.exe` regression tests.

### Changed

- **macOS Liquid Glass SDK Packaging & Chrome Refinement (`.github/workflows/`, `scripts/bundle-macos.sh`, `pawsh-ui`, `pawsh-app`)**: Upgraded macOS CI/release runners to `xcode-27` (`macos-arm64`) and `macos-26-intel` (`macos-x86_64`) with `MACOSX_DEPLOYMENT_TARGET=14.0` and `vtool -show-build` SDK verification, expanded `MACOS_TRAFFIC_LIGHT_INSET` to `86 pt` for macOS 26+/27+ Liquid Glass traffic lights, and aligned OOBE traffic-light positioning.
- **Release Binary Size Optimization (`Cargo.toml`)**: Switched `[profile.release]` to `opt-level = "s"` with `lto = "fat"` and `debug = false` while pinning 11 hot workspace crates and 17 hot rendering, terminal, search, decoding, and crypto dependencies to `opt-level = 3` (preserving `panic = "unwind"` for plugin fault isolation), substantially shrinking installer and archive sizes without sacrificing runtime performance.

## [1.7.8] - 2026-12-24

### Highlights

Restores toggle switching, click bubbling, spring animations, and proper pointer/default cursors across all `ToggleRow` switches, passive OOBE plugin toggles, and standalone `Switch` controls, fixes passive `Chip` click/cursor interference, and adapts the Preferences nav-rail layout audit test for core-only (`--no-default-features`) builds.

### Fixed

- **Toggle Switching, Animation & Cursor Styles (`pawsh-components`, `pawsh-app`)**: Replaced `gpui_kit::component::switch::Switch` in `Switch::render` with Pawsh's native animated switch built on `pawsh_motion` and `gpui_kit::base::Switch`. Passive switches (used by `ToggleRow` and OOBE plugin cards) no longer delegate `!interactive` to `disabled(true)`, restoring parent click bubbling, full enabled visuals, smooth knob animation, and `PointingHand` cursor (instead of `OperationNotAllowed` stop cursor). Hardened `ToggleRow::render` with `Role::Switch`, `aria_toggled`, `aria_label`, `.cursor_default()` when disabled, and `.a11y_disabled(disabled)`.
- **Standalone Switch Cursor & Keyboard Focus (`pawsh-components`)**: Standalone enabled `Switch` controls now show a pointer cursor, disabled switches show the default arrow cursor (never `OperationNotAllowed`), parent focus is preserved on mouse down when no explicit `focus_handle` is provided, and explicit `focus_handle` instances are wired via `.track_focus(...)` so `Space`/`Enter` toggling works reliably.
- **Passive Display Chip Click & Cursor Behavior (`pawsh-components`)**: Updated `Chip::render` so non-interactive, non-disabled display chips (`on_click: None`, `!disabled`) render a plain visual container with matching `ControlSize` height instead of a disabled `gpui_kit` button that blocks parent clicks, overrides parent cursors, and reports `a11y_disabled(true)`.
- **Core-Only Nav-Rail Layout Audit Test (`pawsh-app`)**: Updated `ui_layout_audit::preferences_nav_rail_items_never_shrink_duplicate_or_overlap` to adjust its scroll viewport height and minimum tab assertion when compiled with `--no-default-features`.

## [1.7.7] - 2026-12-24

### Highlights

Adds configurable custom application log directories with live switching (#5), fixes hot-enabled plugin settings input focus loss across all built-in plugins (#6), hides disabled plugin toolbar/drawer chrome immediately with Settings navigation-rail layout hardening (#7), preserves Cloud Sync provider credentials across vault lock/unlock in both disk and memory-only modes with clearer vault UX (#8), and overhauls the AI Terminal Assistant into a non-blocking right-docked drawer with reliable reasoning-model parsing and immediate terminal focus handoff (#9).

### Added

- **Custom Application Log Directory with Live Switching (`pawsh-config`, `pawsh-core`, `pawsh-app`, #5)**: Added backward-compatible `logging.log_dir` configuration (supporting `~` expansion, relative paths under the config root, and automatic fallback to the platform default directory), write-probe directory validation, live file-logger re-pointing via `LogGuard::switch_dir` without restarting, and a Settings → Application Logs UI featuring an editable monospace path input, native OS folder picker (`Browse…`), conditional `Reset to Default` action with a `Custom` badge, dynamic `Open Log Directory`, and bilingual status/error feedback.

### Fixed

- **Hot-Enabled Plugin Settings Input Focus Loss (`pawsh-components`, `pawsh-app`, `pawsh.ai`, #6)**: Prevented `Switch`, `Button`, `IconButton`, `SplitButton`, and `Chip` controls from stealing GPUI window focus when `focus_handle` is `None`, and added `PawshWorkbench::ensure_workbench_focus` (respecting active `gpui-component` dialogs/sheets) plus `PluginWindowView` focus restoration so hot-enabling any plugin in Preferences → Plugins immediately accepts keyboard and IME input without restarting; also fixed AI input paste handling, provider-switch field flushing, and unsaved API key auto-saving on connection test.
- **Disabled Plugin Toolbar, Drawer & Chrome Visibility (`pawsh-ui`, `pawsh-components`, `pawsh-app`, `pawsh.ssh`, `pawsh.containers`, `pawsh.command_palette`, `pawsh.notifications`, #7)**: Propagated zero-allocation cached plugin descriptors through `WorkspaceRenderView::is_plugin_active`, immediately closed open plugin tabs, standalone windows, overlays, popovers, and drawers on live deactivation, gated SSH sidebar `SFTP`/`Tunnels` icons and hover pills cleanly (with zero empty gaps when disabled), and gated `pawsh.split_panes`, `pawsh.search`, and `pawsh.command_blocks` triggers across sidebars, titlebar popovers, Command Palette, terminal context menus, and Notifications settings. Also hardened Preferences left navigation-rail layout by adding missing `.flex_shrink_0()` constraints to `NavGroupHeader`, `NavRailItem`, and nav sections.
- **Cloud Sync Vault Credential Preservation & UX (`pawsh.cloud_sync`, #8)**: Persisted `credentials.enc` across vault lock, pull, push, connection test, remember-toggle, and team actions in disk mode, and introduced AES-256-GCM + Argon2id in-memory session sealing (`sealed_session_secrets`) in memory-only mode so locking zeroizes plaintext RAM (with zero disk writes) while unlocking cleanly restores S3, WebDAV, GitHub Gist, and team credentials. Redesigned vault status indicators with a persistent Locked/Unlocked badge, clean locked vs. unlocked encryption sections, zero fake bullet placeholders, honest per-secret badges, restored `Remember Encrypted Credentials` subtitle, and clearer bilingual validation errors.
- **AI Assistant Command Insertion & Reasoning-Model Parsing (`pawsh.ai`, #9)**: Tracked active session and pane context continuously with a missing-session guard, made `Insert` send sanitized command bytes (without trailing CR/LF) while immediately blurring AI input and restoring focus to the active terminal pane (`HostAction::FocusPane`), and hardened OpenAI-compatible and Gemini response parsing (`reasoning_content`, `<think>` stripping, multimodal content arrays, balanced JSON extraction, and `thought` part filtering).

### Changed

- **AI Assistant Non-Blocking Docked Drawer & Onboarding UX (`pawsh.ai`, #9)**: Added a right-aligned titlebar Sparkles toggle button (auto-hidden when `pawsh.ai` is disabled), moved the AI workspace into a non-blocking right-docked `DrawerContainer` alongside the active terminal, auto-closed Preferences when launching the AI Assistant from Settings, and added shortcut badges, a one-click API key setup banner, per-mode onboarding guides, clickable quick-start examples, and complete bilingual (`en`/`zh-CN`) localization.

## [1.7.6] - 2026-12-23

### Highlights

Introduces cross-platform Quake drop-down visor mode with pure-Rust OS global hotkeys, nested remote session environment isolation with `RemoteOnly` smart triggers and alt-screen TUI suppression, full macOS TCC permission localization and Hardened Runtime entitlements, animated hosted terminal context menus, automated Homebrew Cask and Winget release publishing workflows, and streamlined bilingual UI copy across Core and built-in plugins.

### Added

- **Cross-Platform Quake Drop-Down Visor & OS Global Hotkeys (`pawsh-app`)**: Added pure-Rust OS-level global hotkey registration (`Win32 RegisterHotKey`, macOS Carbon `RegisterEventHotKey`, Linux X11 runtime-loaded `libX11` `XGrabKey`), deferred cross-platform visor geometry and Z-order management (`Windows`/`macOS`/`X11`/`Wayland`), monitor targeting, blur grace & toggle debouncing, titlebar exit button (`core.exit_quake_mode`), Dock/relaunch wake handling, and `pawsh cli toggle-quake`.
- **Nested Remote Session Isolation & Smart Trigger Scoping (`pawsh-core`, `pawsh-plugin-api`, `pawsh-ui`, `pawsh.env_isolation`, `pawsh.triggers`, `pawsh-app`)**: Added flag-aware `parse_interactive_remote_command` (`ssh`, `mosh`, `telnet`, `kubectl`, `docker`, `podman`), `HostEvent::SessionRunningCommandChanged`, session-scoped `resolve_environment_style_for_session` + `EnvironmentStylePolicy`, a nested-remote detection toggle, `TriggerScope::RemoteOnly`, and `in_alt_screen` TUI output suppression so production banners are detected only in remote sessions without leaking across local tabs.
- **macOS TCC Declarations, Localizations & Hardened Runtime Entitlements (`assets/icons/macos/`, `scripts/bundle-macos.sh`)**: Added 32 `NS*UsageDescription` keys for child processes in `Info.plist`, bilingual `en.lproj`/`zh-Hans.lproj` `InfoPlist.strings`, Hardened Runtime `entitlements.plist`, automated `.lproj`/entitlements bundling with `plutil -lint` checks in `bundle-macos.sh`, and unit tests in `scripts/tests/test_macos_bundle.py`.
- **Automated Homebrew Cask & Winget Release Publishing (`.github/workflows/release.yml`, `scripts/`)**: Added `Publish Homebrew Cask` (with dual-arch Ruby Cask DSL validation on `ubuntu-24.04`) and `Publish Winget Manifest` release pipeline stages alongside updated bilingual README installation guides and manifest tests.

### Changed

- **Animated Popover Presence & Hosted Context Menus (`pawsh-motion`, `pawsh-app`)**: Added `PresenceController::for_popover` and `PresenceSlot::for_popover`, flip-aware anchor edges, and workbench-hosted terminal right-click context menus rendered above pane overlays and scrollback minimaps.
- **Streamlined Bilingual UI & Copy (`pawsh-core`, `pawsh-ui`, `pawsh-app`, `plugins/*`)**: Tightened and simplified labels, descriptions, subtitles, and redundant hints across Core Preferences, OOBE, Desktop live-controls drawer, Command Guard, and all built-in plugins in English and Simplified Chinese.

## [1.7.2] - 2026-12-23

### Highlights

Fixes a GPUI `prepaint`/`paint` crash (`0xC0000409` fast-fail on Windows) triggered when hovering tab rows in the left Tab Tree sidebar (#4), alongside macOS strict clippy compatibility and Unix test path fixes in `pawsh-plugin-quick-launch`.

### Fixed

- **Tab Tree Sidebar Row Hover Crash (`pawsh.tabs`, #4)**: Replaced `.hidden().group_hover(..., Styled::flex)` on sidebar tab row action buttons with floating `.invisible().group_hover(..., Styled::visible)` action pills—eliminating the GPUI 0.3 `"must call prepaint before paint"` panic on child `IconButton`s when hovering a tab row—and added a headless GPUI regression test covering hover sweeps over pinned, grouped, and ungrouped sidebar tab rows.
- **Quick Launch Cross-Platform Build & Test Hygiene (`pawsh.quick_launch`, `.gitignore`)**: Properly `cfg`-gated Windows/Linux background sync statics (`OS_MENU_SYNC_LOCK`, `OS_MENU_SYNC_GEN`) on macOS for strict clippy, aligned Unix test path casing, removed tracked `.pyc` artifacts, and ignored Python bytecode in `.gitignore`.

## [1.7.1] - 2026-12-23

### Highlights

Hotfix release superseding the withdrawn `v1.7.0` release: fixes an immediate Windows startup freeze and heap-corruption crash (`0xC0000374`) in `pawsh-plugin-quick-launch`'s Win32 Taskbar Jump List publisher caused by manually constructing a `PROPVARIANT` (`VT_LPWSTR`) backed by a Rust `Vec<u16>` while `windows 0.101.0`'s `Drop` calls `PropVariantClear`/`CoTaskMemFree`. Includes all `1.7.0` features—pure-Rust **VNC (`pawsh.vnc`)** and **RDP (`pawsh.rdp`)** remote desktop plugins, GPU tile-atlas **Desktop Pane**, cross-platform **Quick Launch (`pawsh.quick_launch`)**, Recent Workspaces, and multiplexed **SSH remote shell CWD probing** with live bound **SFTP sync**.

### Fixed

- **Windows Jump List Startup Heap-Corruption Crash (`pawsh.quick_launch`)**: Replaced manual `VT_LPWSTR` `PROPVARIANT` construction in `create_shell_link` with OLE-owned `PROPVARIANT::from(spec.title.as_str())`, isolated Windows COM STA Jump List synchronization onto a dedicated short-lived OS thread instead of GPUI's shared Windows threadpool, and added a Windows `IShellLinkW` / `IPropertyStore` `PKEY_TITLE` roundtrip regression test.

## [1.7.0] - 2026-12-23

### Highlights

Expands Pawsh into a graphical remote desktop workstation with two new pure-Rust plugins—**VNC (`pawsh.vnc`, RFB 3.8)** and **RDP (`pawsh.rdp`, IronRDP 0.19)**—rendered inside a GPU tile-atlas **Desktop Pane** with live scaling, clipboard sync, special key combos, and telemetry; adds the cross-platform **Quick Launch (`pawsh.quick_launch`)** plugin integrating OS taskbar Jump Lists (Windows), Dock menus & Recent Documents (macOS), and XDG `.desktop` quicklists (Linux) backed by a persistent Recent Workspaces store; and adds read-only multiplexed **SSH remote shell CWD probing** with live bound **SFTP directory & CWD synchronization**.

### Added

- **Pure-Rust VNC Remote Desktop Plugin (`pawsh.vnc`, `pawsh-core`, `pawsh-app`)**: Added an RFB 3.8 client with ZRLE, Tight/JPEG (`zune-jpeg`), TLS/VeNCrypt (`rustls` + `ring`), DES auth, damage-rect tracking, cursor shapes, X11 keysym mapping, Quick Connect integration (`vnc://` / `vncs://`), live config controls, and Criterion decode benchmarks.
- **Pure-Rust RDP Remote Desktop Plugin (`pawsh.rdp`, `pawsh-core`, `pawsh-app`)**: Added a modular IronRDP 0.19 client (`rustls` + `ring`, zero OpenSSL/CMake) supporting EGFX graphics pipeline, CLIPRDR clipboard sharing, Display Control dynamic resize, NLA/TLS known-host verification, connect/prompt modals, live runtime quality/DPI/FPS controls, Settings tab, Quick Connect (`rdp://`), and decode benchmarks.
- **GPU Tile-Atlas Graphical Desktop Pane (`pawsh-core`, `pawsh-plugin-api`, `pawsh-ui`, `pawsh-app`)**: Added `pawsh_core::desktop` framebuffer/input/capability contracts and `pawsh-app`'s `desktop_pane` renderer (`tiles.rs`, `input.rs`, `toolbar.rs`) with `UpdateDesktopLiveSettings` host actions, full bilingual `en`/`zh-CN` UI, and workbench tab/pane integration.
- **Cross-Platform OS Quick Launch & Recent Workspaces (`pawsh.quick_launch`, `pawsh-config`, `pawsh-app`, `packaging/`)**: Added `RecentWorkspacesStore` (`recent_workspaces.json`) and `pawsh-plugin-quick-launch` syncing recent & pinned directories/sessions to Windows `ICustomDestinationList` Jump Lists (`AppUserModelID`), macOS Dock right-click menu & `CFBundleDocumentTypes` folder viewer, and Linux XDG `.desktop` quicklist actions (`--new-instance` / `--open-history` CLI & `DispatchCliFlags` IPC forwarding).
- **SSH Multiplexed Remote Shell CWD Probing & Live Bound SFTP Sync (`pawsh-ssh`, `pawsh.sftp`)**: Added read-only `LiveSshSession::probe_shell_cwd` (`REMOTE_SHELL_CWD_PROBE_CMD` supporting Linux `/proc` and macOS/BSD `ps`+`lsof` with zero PTY pollution) and upgraded bound SFTP panes with live background CWD/directory watching, prompt CWD hint observation, reconnect re-sync, and deterministic sync tests.

### Fixed

- **Cross-Platform IntelliSense & Linux Popover Cursor (`pawsh.intellisense`, `pawsh-app`)**: Resolved Unix backslash path completion edge cases and the Linux popover cursor occlusion test.

## [1.6.1] - 2026-12-23

### Highlights

Hardens end-to-end UTF-8 locale, pager (`less`, `git diff`, `git log`), and TrueColor propagation across local PTYs, Windows WSL (`WSLENV`), SSH interactive & exec PTY channels, Docker/Podman/Kubernetes container shells, Mosh, and `tmux -u -CC` so CJK and non-ASCII text renders directly without `<XX>` byte-escaping everywhere; also resolves Unix/macOS strict lint findings and updates GitHub Actions workflow actions to their latest stable versions.

### Added

- **UTF-8 `LESSCHARSET` Validation & Windows `WSLENV` Merging (`pawsh-core`, `pawsh-term`, `pawsh.containers`, `pawsh.mosh`, `pawsh.mux`)**: Added `is_utf8_lesscharset` and `merge_wslenv_entries`, normalized inherited non-UTF-8 `LESSCHARSET` values (such as `dos`/`ascii`/`latin1`) to `utf-8`, forwarded `LESSCHARSET/u` and `COLORTERM/u` via Windows `WSLENV` without duplicating existing entries, and added Windows ConPTY `git log` / `git diff` UTF-8 paging regression tests.
- **SSH PTY UTF-8 Environment Defaults & Sanitization (`pawsh-ssh`)**: Added `resolve_ssh_pty_env_vars` and `resolve_process_pty_env_vars` to inject safe `LANG`, `LESSCHARSET=utf-8`, and `COLORTERM=truecolor` defaults on interactive shells and PTY `SshExecTransport` channels (strictly preserving explicit `SetEnv` overrides and `SendEnv -PATTERN` negations) while dropping non-UTF-8 `LANG`/`LC_ALL`/`LC_CTYPE`/`LESSCHARSET` values forwarded via `SendEnv`.

### Fixed

- **Container Shell UTF-8 Bootstrap & `tmux -u` Control Mode (`pawsh.containers`, `pawsh.mux`)**: Passed `-e TERM=xterm-256color`, `-e COLORTERM=truecolor`, and `-e LESSCHARSET=utf-8` on `docker`/`podman` exec commands and prepended a POSIX `/bin/sh` UTF-8 locale bootstrap (`CONTAINER_UTF8_BOOTSTRAP`) before `exec`-ing container/Kubernetes shells (auto-selecting an installed UTF-8 locale on minimal `C`/`POSIX` images); updated `tmux` control mode to pass `-u -CC` and forward `LANG`/`LC_*`/`LESSCHARSET`/`COLORTERM` over SSH.
- **Unix/macOS Lint Compliance & CI Workflow Updates (`workspace`, `.github/workflows/`)**: Resolved Unix and macOS rustc/clippy lint issues in `pawsh-app`, `pawsh-ssh`, `pawsh-term`, and `pawsh-ui`, and updated GitHub Actions workflow steps to their latest stable versions.

## [1.6.0] - 2026-12-22

### Highlights

Refines the unified Connections sidebar with a compact multi-protocol **Filter by Type** popover, quieter homogeneous badge suppression, and cleaner container/Mosh subtitles; upgrades interactive UI components with border-only outline focus rings, overlay pointer/cursor occlusion with native Win32 cursor refresh, `:focus-visible` dialog rings, and a native spring-animated `Checkbox`; fixes Windows container binary resolution so Docker Desktop PE executables and `.cmd`/`.bat` shims launch cleanly without `ERROR_BAD_EXE_FORMAT`; adds status-bar CPU model display, localized Mux/tmux quick-connect entries, strict workspace-wide Rust & Clippy lint enforcement across all 41 crates, and streamlined bilingual READMEs with refreshed screenshots.

### Added

- **Compact Connections Type-Filter Popover & Smart Sidebar Cleanup (`pawsh.ssh`, `pawsh-app`)**: Replaced bulky sidebar filter controls with the `OVERLAY_TYPE_FILTER_MENU` ("Filter by Type") popover, suppressed repetitive homogeneous per-row badges (`is_section_badge_homogeneous` / `should_show_sidebar_badge`), cleaned trailing container ID hashes and default Mosh UDP port ranges from subtitles (`format_sidebar_entry_subtitle`), added bilingual i18n keys, and added the narrow-width/bilingual `connections_sidebar_renders_cleanly_across_locales_themes_and_narrow_widths` layout audit test.
- **Outline Focus Rings, Overlay Cursor Occlusion & Native Animated `Checkbox` (`pawsh-components`, `pawsh-app`)**: Added border-only concentric `focus_ring_overlay` / `apply_outline_focus_ring` (eliminating `BoxShadow` bleed on translucent controls), added `.interactive(bool)` occlusion on `Modal`, `Popover`, and `Toast` that automatically releases on exit, wired workbench overlay occlusion plus `refresh_native_cursor_if_hovered` (Win32 `WM_SETCURSOR` refresh) so overlays never leak the terminal I-beam cursor, rebuilt `Checkbox` with native spring motion and `:focus-visible` behavior, and added GPUI interaction tests.
- **Status-Bar CPU Model & Core Count Display (`pawsh.telemetry`)**: Added `format_cpu_model_label` and `status_bar_has_visible_ready_metric` so the status bar renders compacted CPU model names (with localized core counts in `Detailed` style) even when only CPU model telemetry is enabled.
- **Strict Workspace Rust & Clippy Lint Suite (`Cargo.toml`, `clippy.toml`, all 41 crates)**: Enabled `clippy::suspicious = "deny"` and comprehensive safety/FFI/unsafe soundness, numeric cast, panic/error-handling, concurrency/drop, nursery performance, `allow_attributes_without_reason`, and `tests_outside_test_module` lints across the entire workspace.

### Changed

- **Compact List Rows & Dialog `:focus-visible` Polish (`pawsh-components`, `pawsh-app`)**: Refined compact `ListRow` typography/padding and matched CSS `:focus-visible` in confirmation dialogs so mouse-opened modals do not draw an unprompted keyboard focus ring.
- **Localized Mux Quick-Connect Entries (`pawsh.mux`)**: Added localized `en` / `zh-CN` titles and subtitles for default `tmux -CC (main)` and `Pawsh Mux (main)` quick-connect entries.
- **Bilingual READMEs & Refreshed Visual Tour (`README.md`, `README_CN.md`, `assets/screenshots/`)**: Streamlined both READMEs and refreshed all product screenshots, adding a new `split-intellisense.png` showcase.

### Fixed

- **Windows Container Binary & Batch-Shim Resolution (`pawsh.containers`)**: Resolved local binaries on Windows using filtered `PATHEXT` (preferring native `.exe`/`.com` PE `MZ` binaries over extensionless POSIX shell shims like Docker Desktop's WSL2/Git-Bash `docker` wrapper) and routed `.cmd`/`.bat` shims through `COMSPEC` (`cmd.exe /D /C call`), fixing `ERROR_BAD_EXE_FORMAT` (`os error 193`) on Windows with unit and PTY spawn tests.
- **Workspace-Wide Numeric Cast, `unsafe` Safety Documentation & Test Hygiene (`workspace`)**: Replaced unchecked truncating/signedness casts with checked or clamped conversions, documented every `unsafe` block and `#[allow(...)]` attribute with explicit `// SAFETY:` comments and `reason = "..."`, and grouped integration tests into `mod tests` modules across all 41 crates.

## [1.5.0] - 2026-12-22

### Highlights

Introduces **IntelliSense v2** with a dialect-aware command-line parser, OS/distro/`$PATH`-filtered modular CLI specification catalogs, async local & remote environment probing, and an upgraded completion popup; adds **cross-window tab drag-and-drop & tear-off** with live OS hit-testing, drop overlays, and multi-display window placement; adds configurable **Active Sessions display placement** (`Top Tab Bar`, `Left Sidebar`, or `Both`) with full grouping and context-menu integration; and unifies all 32 built-in plugins and UI controls onto an expanded Lucide SVG icon catalog.

### Added

- **IntelliSense v2 Engine (`pawsh.intellisense`, `pawsh-term`, `pawsh-app`)**: Replaced the monolithic specs/paths modules with a dialect-aware parser (`parser.rs`), strict OS/distro/`$PATH` session capability discovery (`env.rs`), five platform-tagged CLI spec catalogs (`shells`, `core_unix`, `dev_tools`, `cloud_ops`, `platform_pkg`), dynamic & local/remote path providers (`paths/`), post-cursor line awareness (`line_after_cursor`), OS process CWD caching (`working_directory`), resolved shell detection (`resolved_shell_program`), `pane_in_mode` suppression (e.g. `tmux` copy-mode), end-of-line right-arrow acceptance, and strict local/remote/WSL isolation.
- **Cross-Window Tab Drag-and-Drop & Tear-Off (`pawsh-app`, `pawsh-plugin-api`, `pawsh-ui`, `pawsh.tabs`)**: Added `workbench/window_drag.rs` and extended `WorkspaceHub` / `TabOrganizationProvider` with live cross-window Z-order hit-testing, tab-strip slot resolution, drop-target overlays, tear-off to new windows anchored under the cursor on the target monitor (`pawsh_window_options_on_display`), cascaded new-window placement, and live session transfer without terminating workers.
- **Active Sessions Display Modes (`pawsh-config`, `pawsh-ui`, `pawsh-app`, `pawsh.tabs`, `pawsh.ssh`)**: Added `ActiveSessionsDisplay` (`TopTab`, `LeftList`, `Both`) exposed in Workspace and Tabs settings, enabling active sessions (with tab groups, pins, drag-and-drop, and context menus) in the top tab bar, left sidebar, or both, with Core fallback safety and integration tests.
- **Expanded Uniform Lucide Icon Catalog (`pawsh-ui`, `pawsh-components`, all 31 plugins)**: Expanded `IconName` with uniform Lucide stroke SVGs and `IconName::for_plugin` mapping all 32 built-in plugins to unique canonical icons, backed by SVG well-formedness and uniqueness tests, plus custom-variant `Button` rendering polish.

### Changed

- **Multi-Row Wrapped Prompt & CWD Extraction (`pawsh-term`, `pawsh-app`)**: Walks backward across soft-wrapped (`WRAPLINE`) continuation rows when OSC 133 is absent, always refreshes heuristic prompt CWD hints without OSC 133 to avoid stale outer-shell CWDs, and preserves `line_after_cursor` while ignoring right-aligned `RPROMPT` text.
- **Left Sidebar & Tab Organization (`pawsh.ssh`, `pawsh.tabs`, `pawsh-app`)**: Integrated active sessions, group collapse/context menus, and `Move to Window` actions seamlessly across the left sidebar and top tab strip.

## [1.4.0] - 2026-12-22

### Highlights

Unifies the left sidebar into a live multi-protocol Connections hub with protocol filter chips, collapsible provider sections, and a dynamic `+` New Connection submenu across SSH, Telnet/Raw TCP, Serial, Mosh, Containers/Kubernetes, Mux, and external plugins; adds end-to-end UTF-8 PTY locale & SSH `IUTF8` handling so editors (`vim`, `nano`) and pagers (`less`, `git log`) render CJK and non-ASCII text cleanly; upgrades remote subshell/prompt detection and remote IntelliSense CWD/history tracking; and migrates UI rendering to `gpui-kit 1.1.0` with cross-platform CI stability fixes.

### Added

- **Unified Multi-Protocol Connections Sidebar (`pawsh-plugin-api`, `pawsh-plugin-runtime`, `pawsh.ssh`, `pawsh.telnet`, `pawsh.serial`, `pawsh.mosh`, `pawsh.containers`, `pawsh.mux`)**: Extended `QuickConnectProvider` with `ConnectionProviderMeta`, `ConnectionCreateAction`, `provider_meta()`, and `create_actions()`; upgraded the sidebar with dynamic protocol filter chips (`All` + enabled providers), collapsible provider sections with refresh/create actions, a `+` New Connection popover menu reflecting live plugin toggles, direct multi-protocol target resolution, responsive sidebar width clamping, and end-to-end integration tests.
- **End-to-End UTF-8 PTY Locale & Pager Planning (`pawsh-core`, `pawsh-term`, `pawsh.containers`, `pawsh.mosh`, `pawsh.mux`)**: Added `plan_utf8_pty_locale_env`, `is_valid_utf8_locale`, and `is_bare_utf8_locale` to normalize `LANG`/`LC_*` and inject `LESSCHARSET=utf-8` across local PTYs, Container PTYs, Mosh, tmux-CC, and Mux daemons so CJK/UTF-8 text renders directly in `vim` and `less` without byte-escaping.
- **Interactive Remote Subshell & Multiline Prompt Detection (`pawsh-term`, `pawsh-app`)**: Added `is_interactive_remote_command`, `is_interactive_subshell_command`, and `SessionWorkerHandle::is_running_remote_command`, plus multiline prompt header and bracketed/Nerd-Font POSIX CWD extraction so prompts inside nested `ssh`, `docker exec`, `kubectl exec`, `sudo -i`, and `tmux` sessions are recognized without leaking the outer local CWD.

### Changed

- **Remote IntelliSense CWD & History Tracking (`pawsh.intellisense`, `pawsh-app`)**: Preloads remote shell history across all connected SSH sessions, falls back to initial login `$HOME` (`~`) on servers without OSC 7 until a directory-changing command (`cd`/`pushd`/`popd`) runs, infers `$HOME` from `~/...` SFTP listings, and falls back to validated POSIX prompt CWD hints when OSC 7 is absent.
- **GPUI Kit & CI Infrastructure (`workspace`, `.github/workflows/ci.yml`)**: Migrated workspace UI crates and plugins to `gpui-kit 1.1.0` and adopted `cargo-nextest` in CI.

### Fixed

- **SSH UTF-8 PTY Mode & Locale Forwarding (`pawsh-ssh`)**: Requested `russh::Pty::IUTF8 = 1` on interactive shell and `SshExecTransport` PTY channels and added `sanitize_forwarded_locale_env` to strip non-portable bare `"UTF-8"` values forwarded via `SendEnv` while keeping explicit `SetEnv` values intact.
- **Cross-Platform Build, Lint & Test Fixes (`workspace`, `scripts/test_package_manifests.py`)**: Resolved Unix/macOS clippy and test issues, mitigated `linux-arm64` linker OOM in CI, and made `scripts/test_package_manifests.py` read the release date dynamically from `CHANGELOG.md` and coerce PyYAML date values.

## [1.3.1] - 2026-12-22

### Highlights

Fixes Wave 2 advanced terminal settings dispatch inside GPUI windows so font ligatures, OpenType font features, clipboard read policy, paste safety, and audio bell controls apply immediately to config and live terminal panes, alongside unified focus isolation, clipboard copy/paste, and config-reload synchronization for terminal settings text inputs.

### Fixed

- **Advanced Terminal Settings Dispatch (`pawsh-app`)**: Switched `TerminalAdvancedActionHandler` from `window.defer` to `cx.defer` (with warning telemetry on failure), resolving silent `"window not found"` drops when clicking advanced controls in Preferences → Terminal and ensuring live propagation to all open terminal panes.
- **Terminal Settings Text Input Focus, Re-Seeding & Clipboard (`pawsh-app`)**: Added `CoreTerminalUiState::clear_input_focus` and `sync_inputs_from_terminal`, enforced mutually exclusive focus and selection collapse across `font_input`, `font_features_input`, and `audio_bell_path_input`, re-seeded empty inputs from config on focus/selection, cleared focus when hiding or disabling controls (toggling ligatures off or switching audio bell away from Custom), normalized `font_features_input` on `SetFontFeatures`, and wired `CopySelection` / `PasteClipboard` plus config hot-reload and cloud-sync input synchronization with a headless GPUI regression test.

## [1.3.0] - 2026-12-22

### Highlights

Overhauls localization across all 41 workspace crates with compile-time validated catalogs, zero-allocation `LocalizedText`/`SharedString` bridging, ICU/CLDR plurals, multi-window scope isolation, and native macOS locale detection, alongside deep performance optimizations across the VTE/PTY engine, SFTP framing, GPU terminal renderer, backdrop blur, config watchers, and all 31 built-in plugins.

### Added

- **Compile-Time Validated i18n Architecture (`pawsh-core`, `pawsh-ui`, `pawsh-app`, `pawsh-plugin-runtime`, all 31 plugins)**: Redesigned i18n with `define_catalog!`/`assert_catalog_valid!`, zero-allocation `LocalizedText` and GPUI `SharedString` bridging, O(1) lock-free `set_locale`, batched startup registration, ICU/CLDR plural categories, multi-window `I18nScopeId` isolation, Lua/WASM external plugin i18n support, modular `pawsh-app` catalogs (`commands`, `settings`, `workbench`, `plugins_meta`), single-source plugin metadata, and native macOS locale detection (`Info.plist` `CFBundleLocalizations` + `CFLocaleCopyPreferredLanguages`).
- **Shared Glob Matcher & Core Benchmarks (`pawsh-core`)**: Added reusable `pawsh_core::glob` matching primitives and `core_perf_bench` benchmarks.

### Changed

- **Terminal & SSH Hot-Path Performance (`pawsh-term`, `pawsh-ssh`)**: Upgraded `OscScanner` to an AVX2/SSE2 single-pass SIMD scanner (with scalar `memchr` fallback on ARM64), added hidden-tab lazy snapshots, live scroll-up row rotation, lock-free metadata reads, cached async shell profile discovery, and single-snapshot Windows foreground-command polling; upgraded `pawsh-ssh` with buffered zero-extra-copy SFTP framing, pipelined transfers, throttled progress updates, allocation-free sorting, and cached `spawn_blocking` `known_hosts` loading.
- **GPU Rendering, Backdrop Blur & Startup Performance (`pawsh-app`, `pawsh-ui`, `pawsh-components`, `pawsh-config`, `pawsh-motion`)**: Added a whole-frame terminal canvas hit cache, `FxBuildHasher` LRU caches, vector glyph scratch/coalescing, direct BGRA `RenderImage` uploads, lazy `AcrylicBlurScratch` backdrop blur with sRGB LUTs, unfocused cursor blink gating, shared font bundle caching, faster CLI/single-instance startup, process-wide system accent/motion/power singletons, `Condvar` + `(mtime, len)` file watchers, and refined snippets drawer layout.
- **Plugin Host, Runtime & Built-in Plugin Efficiency (`pawsh-plugin-api`, `pawsh-plugin-runtime`, all 31 plugins)**: Migrated the observer registry to lock-free `ArcSwap` with dynamic `ObserverInterest`, added a zero-external-plugin fast path, replaced UI polling timers with event-driven `Notify` refreshes, added lazy collectors/caches and pre-compiled `pawsh.env_isolation` NFAs, and filtered `UiPlugin` event/input dispatch.

### Fixed

- Eliminated redundant zero-fill overhead on PTY reads in `pawsh-term` and tightened OOBE/snippets layout bounds in headless UI layout audit tests.

## [1.1.0] - 2026-12-21

### Highlights

Adds remote SSH Docker, Podman, and Kubernetes container discovery and multiplexed `exec`/`logs` streaming over active SSH sessions, upgrades the GPU scrollback minimap to theme-resolved multi-run syntax coloring with `RowHighlighter` integration, and standardizes Preferences, OOBE, modals, and all built-in plugins onto a calmer `SettingsGroup`/`SettingRow` layout system backed by a headless GPUI layout-invariant audit suite.

### Added

- **Remote SSH Containers & Kubernetes (`pawsh-ssh`, `pawsh-plugin-api`, `pawsh.containers`, `pawsh.ssh`)**: Added multiplexed `SshExecTransport` and `RemoteCommandRunner::create_exec_transport` so `pawsh.containers` can discover and run interactive `exec` or streaming `logs` against remote Docker, Podman, and `kubectl` targets over already-authenticated SSH sessions with zero re-authentication, POSIX-safe shell quoting, and remote binary-name normalization.
- **Multi-Run Colored GPU Minimap (`pawsh-core`, `pawsh-term`, `pawsh.minimap`)**: Added compact 8-byte `MinimapRun` segments (up to 12 horizontal color runs per bucket with bold/dim/background flags), `content_generation` cache tracking, `RowHighlighter`-aware sampling (`sample_minimap_with_highlighter`), and theme-resolved `bold_as_bright` minimap rendering.
- **Settings Layout Primitives, Globe Icon & Headless UI Layout Audit (`pawsh-components`, `pawsh-ui`, `pawsh-app`)**: Added `SettingsGroup`, `SettingRow`, compact variable-width `SegmentedControl` pill alignment, `IconName::Globe` (42 embedded icons), and `crates/pawsh-app/tests/ui_layout_audit.rs` verifying zero label squishing and valid bounds across all Core/plugin settings tabs, OOBE steps, and confirmation modals in both EN and ZH-CN.

### Changed

- Redesigned the 4-step OOBE setup window with a calmer titlebar, unified top step indicator, and side-by-side theme preview, and migrated Core Preferences (`Terminal`, `Keybindings`, `Workspace`, `Plugins`, `About`) and built-in transport, productivity, and appearance plugins to `SettingsGroup`/`SettingRow` with refined bilingual copy.
- Hardened `Modal`, `Popover`, `Toast`, `Slider`, `ToggleRow`, `CollapsibleSection`, titlebar update badge, and status bar flex truncation (`min_w(0)`), viewport height clamping, smooth scroll, and right-click/scroll event isolation.

## [1.0.0] - 2026-12-21

### Highlights

Expands Pawsh from 22 to **31 built-in toggleable plugins** plus a **pure-Rust sandboxed WASM / Lua external plugin runtime** (`crates/pawsh-plugin-runtime`), while adding Kitty/Sixel/iTerm2 inline terminal graphics, modern terminal protocols, authenticated single-instance `pawsh cli` IPC remote control, multi-protocol transports (Serial, Docker/Podman/Kubernetes, Mosh, Telnet/Raw TCP, `tmux -CC` & headless Mux), zero-knowledge Argon2id+HKDF+AEAD Credential & Team Vault sync, native platform accessibility trees, and OS/package-manager distribution.

### Added

- **9 New Built-in Toggleable Plugins (22 → 31 Total)**:
  - **Command Snippets (`pawsh.snippets`)**: Folder-organized command templates with context variables (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`, `{{date}}`, `{{time}}`), interactive `{{var|prompt|default}}` modal, fuzzy search, Insert/Execute/Broadcast modes, and cloud-sync integration.
  - **Output Triggers (`pawsh.triggers`)**: Microsecond lock-free Aho-Corasick + `RegexSet` expect-style automation supporting `SendText` (with cooldown, rate-limit, consecutive-send, and one-shot anti-loop guardrails), `Notify`, `HighlightBadge`, `OverrideEnvPreset`, and `ToggleSessionLogging`.
  - **Session Recorder (`pawsh.recorder`)**: One-click `.txt`/`.ans`/`.html` transcript export, per-host streaming auto-logging with pre-write secret redaction, and Asciinema v2 (`.cast`) recording with a built-in GPU Replay Viewer (seek bar, `0.5×–4×` speed, markers).
  - **Serial Port (`pawsh.serial`)**: Pure-Rust cross-platform `COM` / `/dev/tty*` discovery and serial transport with baud/parity/flow control, live DTR/RTS toggles, and Hex+ASCII view.
  - **Containers & Kubernetes (`pawsh.containers`)**: Background discovery and interactive `exec` / streaming `logs` transports for Docker (`docker://`), Podman (`podman://`), and Kubernetes pods (`k8s://`).
  - **Mosh (`pawsh.mosh`)**: Mobile Shell (`mosh://`) UDP roaming wrapper with Windows WSL fallback, profile manager, and built-in local predictive echo engine.
  - **Telnet & Raw TCP (`pawsh.telnet`)**: Pure-Rust RFC 854 Telnet (`telnet://`, IAC/NAWS/TTYPE/SGA/ECHO/BINARY) and Raw TCP (`tcp://`) transports with Local Echo toggle and Hex view.
  - **Terminal Multiplexer (`pawsh.mux`)**: Native iTerm2-style `tmux -CC` control-mode layout mapping (`tmux-cc://`) and pure-Rust headless persistent `pawsh-mux-server` client/server engine (`mux://`).
  - **Optional BYOK AI Assistant (`pawsh.ai` — Disabled by Default)**: Zero-overhead opt-in AI assistant supporting OpenAI, Anthropic, Google Gemini, OpenAI-compatible custom endpoints, and local Ollama, with OS Credential Store keys and strict never-auto-execute preview & `PROD`/`STAGING` confirmation guardrails.
- **Sandboxed WASM & Lua External Plugin Runtime (`crates/pawsh-plugin-runtime`)**: Pure-Rust fuel-metered WebAssembly 1.0 MVP VM and Lua AST interpreter loading `<config_dir>/plugins/external/` with capability enforcement, memory/call-depth caps, fault isolation, and pure-std mtime+SHA-256 live hot-reload (`external-plugins` Cargo feature).
- **Inline Terminal Graphics & Exact Vector Geometry**: Pure-Rust Kitty Graphics (`APC G`), Sixel (`DCS q`), and iTerm2 (`OSC 1337;File=...`) parsers with self-contained pure-Rust PNG decoding, bounded per-session LRU eviction, and scrollback-clipped GPUI `RenderImage` compositing, plus cell-aligned vector Box Drawing, Block Elements, Shades, Braille, and Powerline geometry.
- **Modern Terminal Protocols, Ligatures & Keyboard Modes**: OSC 8 + auto-detected URL/file-path clickable hyperlinks, Kitty Keyboard Protocol (`CSI u`) + `modifyOtherKeys`, VT queries (OSC 10/11/12, CSI 14t/16t/18t, policy-gated OSC 52 read), DEC Mode 2026 synchronized output, OSC 9;4 progress bar (with Windows taskbar `ITaskbarList3` progress), OSC 9/99/777 notifications, font ligatures & OpenType feature tags, Vi/Copy Mode (`Cmd/Ctrl+Shift+Space`), and Quick Select / Hints Mode (`Cmd/Ctrl+Shift+O`).
- **Single-Instance IPC & `pawsh cli` Remote Control**: Authenticated local IPC server/client powering `pawsh cli` (`new-window`, `new-tab`, `split-pane`, `send-text`, `get-text`, `list-sessions`, `focus-session`, `set-theme`) plus `--cwd` / `--working-directory` / positional `[DIR]` launch and `--reuse-instance` / `--new-instance`.
- **Ergonomics, Customization & Visual Effects**: `[keybindings]` user chord overrides & interactive **Preferences → Keybindings** editor, opt-in `workspace.json` session restoration & Reopen Closed Tab, cross-window live tab tear-off & merge, external `config.toml` & `themes/*.toml` live hot-reload, spatial split-pane navigation/resize/equalize/swap/break-to-tab, Quake drop-down visor / Always-on-Top / System Tray / Audio Bell, custom background wallpapers & GPU shader presets (`Subtle CRT`, `Soft Bloom`, `Cursor Trail`), and 5 pure-Rust community theme importers (`.itermcolors`, Alacritty TOML, Kitty `.conf`, Base16 YAML, Windows Terminal JSON).
- **Enterprise SSH, SFTP & Remote IntelliSense Upgrades**: `ProxyCommand`, conditional `Match`, OpenSSH certificates + `@cert-authority`/`@revoked`, X11 forwarding, `SetEnv`/`SendEnv`, built-in SSH Key Manager + `ssh-copy-id`, 6 competitor host importers (Termius, Tabby, MobaXterm, Xshell, PuTTY, FinalShell), SFTP Follow Terminal CWD / remote preview & edit auto-upload / resumable transfers / conflict resolution modal / drag-out download / recursive remote search / host bookmarks, and remote SSH directory & history IntelliSense.
- **Zero-Knowledge Encrypted Credential & Team Vault Sync (`pawsh.cloud_sync`)**: Argon2id + HKDF-SHA256 + AES-256-GCM / ChaCha20-Poly1305 Vault v2 envelopes for SSH credentials, key pairs, snippets & triggers, field-level conflict diff & merge UI, bounded encrypted revision history & rollback, and Shared Team Vaults (`ReadOnly` / `ReadWrite`).
- **Platform Accessibility Tree (`pawsh-ui`, `pawsh-components`, `pawsh-app`)**: Semantic `A11yTree`, deterministic `FocusTrapManager` & roving keyboard traversal, `TerminalA11yAdapter` with throttled live announcements, `A11yController` workbench & modal focus-trap wiring, additive accessible component builders, and pure-Rust native Windows UIA, macOS NSAccessibility, and Linux AT-SPI bridges.
- **OS Context Menus & Package Manager Distribution**: Bilingual Windows Explorer context menu (`pawsh.iss`), macOS Finder Quick Action (`install-finder-service.sh`), Linux Nautilus/Dolphin/Thunar installer (`install-context-menu.sh`), and automated release manifests for Homebrew Cask, Winget, Scoop, AUR, and Flatpak.

### Changed

- Expanded workspace to 41 pure-Rust crates (10 `crates/*` crates + 31 Layer-3 plugins) while preserving strict 5-layer acyclicity, zero new C/OpenSSL/libssh2/CMake dependencies, and zero-overhead `--no-default-features` / `--no-plugins` microkernel isolation.
- Integrated `SnippetProvider` fuzzy search into `pawsh.command_palette` and added an optional "Explain & Fix" action pill on failed OSC 133 blocks in `pawsh.command_blocks` when `pawsh.ai` is enabled.
- Wired non-blocking `SessionObserverBridge` (`ObserverHub` ↔ `TerminalOutputObserverRegistry`) to stream live output to active observer plugins with zero subscriptions when unused.
- Synchronized `README.md`, `README_CN.md`, and `docs/architecture.md` to full bilingual parity across all 31 built-in plugins and the external WASM/Lua runtime.

### Fixed

- Resolved all default Windows/Linux keyboard shortcut collisions across Core and all 31 built-in plugins (`pawsh.sftp` → `Ctrl+Alt+E`, `pawsh.broadcast` → `Ctrl+Alt+B`, `pawsh.tabs` sidebar → `Alt+Shift+B`, `core.reopen_closed_tab` → `Alt+Shift+T`, `pawsh.containers` → `Ctrl+Alt+D`), verified by automated cross-platform zero-conflict tests.
- Enforced Win32 `NOTIFYICONDATAW` V1 struct sizing for System Tray compatibility and fixed `KeyEvent` command-line tracker sync, Vi mode shifted punctuation handling, and inline paste-guard editing.

### Security

- Added multi-line paste safety confirmation modal and `PROD`/`STAGING` dangerous-command interception guard (`ON_COMMAND_INTERCEPT`) to prevent accidental destructive execution.
- Added policy-gated OSC 52 clipboard read (`Disabled` / `Prompt` / `Allow`), strict URI scheme allowlist + direct-argv hyperlink opening (zero shell interpolation), and direct-argv injection validation across `pawsh.containers` and `pawsh.mosh`.
- Enforced pre-write secret redaction in `pawsh.recorder` (AWS keys, Bearer/JWT tokens, GitHub/GitLab PATs, key/value secrets, multi-line PEM private keys), decompression-bomb bounds in inline graphics decoders, authenticated `0600`/user-scoped local IPC with constant-time 256-bit token verification, fuel/memory/capability sandboxing in `pawsh-plugin-runtime`, and opt-in OS-Keychain-only API key handling in `pawsh.ai`.

## [0.5.0] - 2026-12-21

### Highlights

Introduces bilingual release notes embedded into the About tab and release manifests, migrates drag-and-drop transfers to pipelined recursive SFTP, upgrades IntelliSense to an async non-blocking completion engine with prompt-derived CWD path resolution, and polishes UI craft with hover motion transitions, linear-light vibrant backdrop blur, and authoritative WinRT/XDG system accent tracking.

### Added

- **Embedded Bilingual Release Notes & Manifest Archive**: `CHANGELOG.md` / `CHANGELOG_CN.md` extraction (`scripts/extract-release-notes.py`), build-time What's New notes in the About tab (`build.rs` + `release_notes.rs`), localized GitHub Release notes, `release-notes.json` archive, and website notification hook.
- **Pipelined Recursive SFTP Multi-Path Uploads**: Added `SftpClient::upload_paths` and `SftpTransferSummary` in `pawsh-ssh`, migrating `pawsh.scp` drag-and-drop file and folder uploads to pipelined SFTP.
- **Async IntelliSense Engine (`pawsh.intellisense`)**: Non-blocking completion worker with lock-free `PromptSnapshot` CWD hints from `pawsh-term`, chained completions after accept, richer command specs, and improved history/path scoring.
- **Hover Motion & Vibrant Acrylic Blur**: Added `HoverMotionElement` in `pawsh-motion` and linear-light dual-scale `build_vibrant_backdrop_image_padded` (`1/2`-scale adaptive-throttled blur) across `pawsh-components`, `pawsh-app`, and built-in plugins.
- **Authoritative System Accent Tracking**: WinRT `UISettings::GetColorValue(Accent)` + live `ColorValuesChanged`/Win32/registry listener on Windows and XDG Desktop Portal accent detection on Linux.

### Changed

- Upgraded `TerminalCanvasCache` row slots to `Arc::ptr_eq` immutable row identity checks for lower idle/partial-frame overhead, and added OSC 133 `clear-all` active prompt invalidation.
- Regenerated full-bleed Windows `.ico` / `256x256` icon assets and added `--target` filtering to `scripts/generate-icons.py`.
- Polished titlebar, plugin windows, OOBE, terminal settings, and built-in plugin hover transitions.

## [0.4.0] - 2026-12-21

### Highlights

Expanded from 16 to **22 built-in toggleable plugins** with Chrome-like tab groups and a tree sidebar, SIMD console search, a GPU scrollback minimap, zero-knowledge encrypted cloud sync, native OS command notifications, and an interactive shortcuts HUD.

### Added

- **Tab Groups & Tree Sidebar (`pawsh.tabs`)**: Collapsible colored tab groups, pinned tabs, spring drag-and-drop reordering, right-click context menus, per-session watermarks, unread badges, and a left tab-tree sidebar.
- **Console Search (`pawsh.search`)**: Incremental SIMD scrollback search with viewport match highlights, regex, whole-word matching, and match navigation.
- **Scrollbar & Minimap (`pawsh.minimap`)**: GPU-painted strided scrollback minimap with search match markers.
- **Command Notifications (`pawsh.notifications`)**: Native desktop notifications when long-running commands finish, with duration thresholds, exit-code filters, and click-to-focus.
- **Settings Cloud Sync (`pawsh.cloud_sync`)**: Zero-knowledge end-to-end encrypted configuration sync via GitHub Gist, WebDAV, S3-compatible storage, or a local synced folder.
- **Shortcuts Cheat Sheet HUD (`pawsh.shortcuts_hud`)**: Modifier-hold frosted overlay previewing active Core and plugin keyboard shortcuts.
- **Close Confirmation & Live Command Titles**: Confirmation modal when closing windows with active local or SSH sessions, plus real-time running command titles in tabs and window chrome.

### Changed

- Interactive `TextEditState` inputs and expanded UI extension hooks across `pawsh-motion`, `pawsh-components`, `pawsh-ui`, and built-in plugins.
- Terminal engine (`pawsh-term`) upgrades for strided scrollback minimap, incremental search, selection, and PTY/OSC 133 handling.
- Upgraded SSH, SFTP, SCP, Tunnels, Telemetry, IntelliSense, Command Blocks, Highlighter, Broadcast, and Environment Isolation plugins.

## [0.3.0] - 2026-12-20

### Added

- **IME Composition (`EntityInputHandler`)**: Native CJK and multi-language Input Method Editor support across terminal panes and UI inputs.
- **Sub-Pixel Smooth Scrolling**: Policy-aware smooth scroll physics for terminal viewports (with overscan row) and UI scroll containers, plus toggle and command in `pawsh.motion`.
- **Linux CJK Font Resolver**: Static CJK font fallback prioritization and Linux UI font resolution.

### Changed

- Padded acrylic backdrop blur and equal-height card flex layouts in `pawsh-components`.
- Disabled built-in auto-updater on Linux installations (`.deb`, `.rpm`, AppImage, tarball) so system package managers own updates.

## [0.2.0] - 2026-12-20

### Added

- **Built-in GitHub Releases Auto-Updater**: Background update checks, Stable/Prerelease channels, mandatory SHA-256 verification, in-place restart on Windows and macOS, and unified **About** preferences tab.
- **`pawsh-components` & `pawsh-motion` Crates**: Standalone GPUI 0.3 component library, acrylic surface primitives, spring/easing motion engine with `reduce_motion` support, and interactive Motion preferences tab.
- **Managed OSC 133 Shell Auto-Config**: Automatic shell integration setup in `pawsh.command_blocks`.

### Changed

- Migrated all 16 built-in plugins and live workspace backdrop blur to `pawsh-components`, `pawsh-motion`, and `sysinfo 0.40`.
- Added Windows GUI PE subsystem verification to `scripts/package-windows.ps1`.

## [0.1.0] - 2026-12-20

### Added

- **Core GPU Terminal Engine**: Cross-platform Rust + GPUI 0.3 terminal with two-tier GPU glyph canvas (`AsciiDirect` + cached `Shaped` CJK/Emoji/Nerd Font shaper), off-thread VTE/PTY worker (`alacritty_terminal` + `portable-pty`), OSC 133/OSC 7 tracking, and multi-font fallback chain.
- **Universal 16-Plugin Microkernel**: Fault-isolated `PluginHost` with live toggling, `--no-plugins` / `--no-default-features` pure Core mode, OOBE guided setup wizard, multi-window `WorkspaceHub`, and bilingual `en` / `zh-CN` localization.
- **Pure-Rust SSH Suite**: `russh 0.66` (`ring`) SSH client, OS credential vault (Apple Keychain, Windows Hello, Linux Secret Service), SSH Agent & FIDO2/YubiKey prompts, `ProxyJump` & HTTP/SOCKS5 proxies, SFTP v3 dual-pane browser, drag-and-drop transfer, `-L`/`-R`/`-D` port-forwarding tunnels, and real-time system telemetry.
- **Productivity & Appearance Plugins**: Command Palette & Quick Connect, recursive Split Panes, multi-window Command Broadcast, OSC 133 Command Blocks, IntelliSense completion, SIMD Output Highlighting, 10 Light/Dark themes + 32-slot Color Studio, Acrylic Window Effects, Visual Environment Isolation, and Status Bar.
- **6-Target CI/CD & Packaging**: Multi-format builds for macOS (`arm64`/`x86_64` `.dmg`), Windows (`x86_64`/`arm64` `.exe` & `.zip`), and Linux (`x86_64`/`arm64` `.AppImage`, `.deb`, `.rpm`, `.tar.gz`) with `SHA256SUMS.txt` and `release-manifest.json`.
