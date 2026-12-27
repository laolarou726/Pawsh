# Pawsh External Plugin Developer Guide (API v2)

Pawsh includes a **100% pure-Rust, sandboxed external plugin platform** supporting both full-spec **WebAssembly (`.wasm`)** plugins (executed via `wasmi` 2.0) and zero-build **Lua (`.lua`)** plugins, governed by explicit user-approved **Capabilities & Permissions**, optional **Ed25519 package signing**, live **hot-reload**, and an in-app **External Plugin Browser** in **Preferences → Plugins**.

---

## 1. Architecture & Security Model

Every external plugin lives in its own directory under `<pawsh_config_dir>/plugins/external/<plugin_dir>/` containing a `plugin.toml` manifest and its `.wasm` or `.lua` entrypoint.

| Layer | Security Guarantee |
|---|---|
| **Zero C / CMake / OpenSSL** | Both `wasmi` 2.0 (WASM) and Pawsh's Lua VM are 100% pure Rust. No C toolchains, no OpenSSL, and no native shared libraries (`.dll`/`.so`/`.dylib`) are loaded into Pawsh. |
| **Instruction Fuel Metering** | Every WASM and Lua invocation starts with a finite fuel budget (`max_fuel`, default `500,000`, hard ceiling `10,000,000`). Infinite loops trap cleanly as `RuntimeError::FuelExhausted` without freezing the GPUI UI thread. |
| **Memory & Table Limits** | `wasmi::StoreLimits` caps linear memory growth (`max_memory_pages`, default 16 pages = `1 MiB`, hard ceiling 64 pages = `4 MiB`), table elements (`4,096`), instances (`2`), and call recursion depth (`max_call_depth`, hard ceiling `128`). |
| **Fault & Panic Isolation** | Every load, command invocation, and session event dispatch runs inside `std::panic::catch_unwind`. A faulting or capability-violating plugin transitions to `Faulted` while all other plugins and terminal sessions continue uninterrupted. |
| **Explicit Permissions** | Users review and approve every requested capability, network domain, and readable directory before activation, and can toggle individual permissions live in **Preferences → Plugins**. |
| **Env-Isolation Safety** | `TERMINAL_WRITE` never bypasses Pawsh's environment-isolation protection (`PROD` / `STAGING` sessions reject automated plugin writes). `TERMINAL_READ` enforces line caps (`200` lines) and secret redaction. |

---

## 2. Runtime Engines

### 2.1 WebAssembly Runtime (`wasmi` 2.0)

Pawsh uses pure-Rust **`wasmi` 2.0** (`default-features = false, features = ["stable", "std", "validate", "auto-dispatch"]`) with:
- **`Config::consume_fuel(true)`** & **`CompilationMode::Eager`** so deterministic per-call fuel metering never varies between cold and warm calls.
- **`StoreLimitsBuilder`** with `trap_on_grow_failure(true)` enforcing hard byte caps on linear memory and element caps on tables.
- Full WebAssembly 2.0 spec support (`multi-value`, `bulk-memory`, `mutable-global`, `sign-extension`, `saturating-float-to-int`, `reference-types`, `tail-call`), allowing ordinary `rustc --target wasm32-unknown-unknown`, `clang --target=wasm32`, and `tinygo build -target=wasm-unknown` binaries to load and execute out of the box.

### 2.2 Lua Runtime Engineering Evaluation (`piccolo` vs `mlua` vs Hardened `lua_vm`)

We evaluated three options for Pawsh's embedded Lua runtime:

| Candidate | Pure Rust? | Stdlib Completeness | `Send + Sync` Host Storage | Fuel & Memory Bounds | Verdict |
|---|---|---|---|---|---|
| **`mlua`** (Lua 5.4 / Luau) | **No** (bundles C Lua 5.4 or C++ Luau via `cc`/`cmake`) | Complete | Yes (with `send`) | Instruction hook | **Rejected** — violates Pawsh's strict Zero-C / Zero-CMake policy across all 6 CI targets. |
| **`piccolo` 0.3.3** | Yes (`gc-arena` + `hashbrown::raw` unsafe internals) | **Incomplete** — per `piccolo`'s own `COMPATIBILITY.md`, `tonumber`, `string.find`, `string.format`, `string.gsub`, `string.rep`, `table.insert`, `table.remove`, `table.concat`, and `table.sort` are unimplemented | **No** (`gc_arena::Arena` is `!Send + !Sync`) | Yes (`Executor::step`) | **Deferred** — experimental pre-1.0 API churn, missing essential Lua stdlib functions needed by real plugins, and `!Send` arena incompatible with `Arc<RwLock<HostInner>>`. |
| **Hardened `pawsh-plugin-runtime::lua_vm`** | **Yes (100% safe Rust, zero `unsafe`)** | Complete plugin stdlib (`tonumber`, `string.*`, `table.*`, `math.*`, `json.*`, `pairs`/`ipairs`, closures, zero `os`/`io`/`package`/`debug`) | **Yes (`Send + Sync`)** | Exact instruction fuel, `max_call_depth`, `max_table_entries`, `max_string_bytes`, non-bypassable `pcall` | **Adopted** — modularized into `< 1,150`-line submodules (`lexer`, `parser`, `eval`, `builtins`, `mod`) with 100% parity across all P6.1 host capabilities. |

---

## 3. Manifest Format (`plugin.toml`, API v2)

```toml
id = "com.example.my_plugin"
name = "My Awesome Plugin"
version = "1.0.0"
api_version = 2
min_pawsh_version = "1.10.0"
description = "Concise one-line description shown in Preferences -> Plugins"
author = "Your Name"
category = "utility"          # transport | layout | appearance | chrome | navigation | utility
runtime = "wasm"              # "wasm" or "lua" (optional; inferred from entry extension)
entry = "plugin.wasm"         # relative path inside plugin dir; ".." is strictly rejected
capabilities = [
    "COMMAND_PALETTE",
    "STATUS_BAR",
    "SESSION_EVENTS",
    "DECLARATIVE_UI",
]
max_fuel = 500000             # clamped to [1_000, 10_000_000]
max_memory_pages = 16         # clamped to [1, 64] (64 KiB each -> max 4 MiB)

[permissions]
allowed_domains = ["api.github.com", "*.example.com"]
allowed_paths = ["~/.config/my-tool"]
```

### Compatibility Checks
- **`api_version`**: Must equal `2`. Incompatible manifests are rejected at both install and load time with a localized compatibility error.
- **`min_pawsh_version`**: Validated via `semver::Version`. If the running Pawsh version is older than `min_pawsh_version`, installation and activation are blocked cleanly.

---

## 4. Capabilities & Permissions Reference

Every capability below is **opt-in**, declared in `plugin.toml`, approved by the user in the **Install & Permission Approval Modal**, and live-toggleable in **Preferences → Plugins**:

| Capability | Risk | Host APIs Unlocked | Security Enforcement |
|---|---|---|---|
| `COMMAND_PALETTE` | Low | `register_command` | Commands appear in Command Palette and execute inside isolated fuel/panic boundaries. |
| `STATUS_BAR` | Low | `set_status_segment` | Contributes left/right status bar pills with label, icon, tone, tooltip, and click command. |
| `DECLARATIVE_UI` | Low | `set_declarative_panel` / `pawsh.set_panel` | Validated node tree (max depth 8, max 256 nodes, max 4 KiB text) rendered natively in GPUI using Pawsh design tokens, `DensityMetrics`, `ui_rem`, and all 4 High-Contrast themes. |
| `SESSION_EVENTS` | Moderate | `on_session_event` | Receives `session_opened`, `session_closed`, `session_focused`, `session_title_changed`, `session_bell`, `cwd_changed`, `command_finished`. |
| `TERMINAL_READ` | Moderate | `terminal_read_scrollback` / `pawsh.terminal_read` | Capped at 200 recent lines per call with secret redaction enforced. |
| `TERMINAL_WRITE` | High | `terminal_write` / `pawsh.terminal_write` | Capped at 4 KiB per call; **blocked on `PROD` / `STAGING` env-isolated sessions**. |
| `NETWORK_IO` | High | `http_request` / `pawsh.http_request` | Pure-Rust `reqwest` (`rustls` + `ring`), **HTTPS-only**, strict domain allow-list (`exact` or `*.subdomain`), `Policy::none()` per-hop redirect allow-list check (blocks SSRF), 10s timeout, 2 MiB response cap, executed off the UI thread. |
| `FILESYSTEM_READ` | High | `fs_read_file` / `pawsh.fs_read` | Canonicalized directory jail rejecting `../`, NUL bytes, non-regular files, and **symlink escapes** outside approved roots; 2 MiB file size cap. |

Additional optional capabilities: `KEYBINDINGS`, `ROW_HIGHLIGHTER`, `QUICK_CONNECT`, `SETTINGS_UI`, `OVERLAY_UI`.

---

## 5. WIT Contract & Stable Linear-Memory WASM ABI

The formal WIT interface lives in [`crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit`](../crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit). Any compiler targeting `wasm32` (Rust, C/Clang, TinyGo, Zig, AssemblyScript) can implement the linear-memory ABI directly:

### Required & Optional Guest Exports
- `memory` (exported linear memory)
- `pawsh_plugin_abi_version() -> i32` — must return `2`
- `pawsh_alloc(size: i32) -> i32` — allocate `size` bytes for host-to-guest UTF-8 JSON transfers
- `pawsh_dealloc(ptr: i32, size: i32)` — release host-allocated guest buffers
- `pawsh_init() -> i32` — called once on activation (`0` = success)
- `pawsh_handle_event(ptr: i32, len: i32) -> i32` — receives serialized `SessionEvent` JSON
- `pawsh_command(cmd_ptr: i32, cmd_len: i32, args_ptr: i32, args_len: i32) -> i32` — command dispatch
- `pawsh_render_panel(panel_ptr: i32, panel_len: i32) -> i32` — declarative panel refresh hook

### `"pawsh"` Host Imports
All write-back imports return `>= 0` (bytes written) on success, or `-required_len` if the guest buffer is too small so guests can resize and retry cleanly:
- `log(level: i32, ptr: i32, len: i32) -> i32`
- `register_command(ptr, len) -> i32`, `register_keybinding(ptr, len) -> i32`
- `set_status_segment(ptr, len) -> i32`, `add_highlight_rule(ptr, len) -> i32`
- `register_quick_connect(ptr, len) -> i32`, `on_session_event(ptr, len) -> i32`
- `define_setting(ptr, len) -> i32`, `emit_toast(ptr, len) -> i32`
- `set_declarative_panel(ptr, len) -> i32`
- `terminal_read_scrollback(req_ptr, req_len, dst_ptr, max_len) -> i32`
- `terminal_write(req_ptr, req_len) -> i32`
- `http_request(req_ptr, req_len, dst_ptr, max_len) -> i32`
- `fs_read_file(req_ptr, req_len, dst_ptr, max_len) -> i32`
- `read_event_json(dst_ptr, max_len) -> i32`, `write_result_json(ptr, len) -> i32`
- `i18n_locale(dst_ptr, max_len) -> i32`, `i18n_t(key_ptr, key_len, dst_ptr, max_len) -> i32`, `i18n_register(ptr, len) -> i32`
- `kv_get(key_ptr, key_len, dst_ptr, max_len) -> i32`, `kv_set(key_ptr, key_len, val_ptr, val_len) -> i32`

---

## 6. Quick Start with `pawsh-plugin-sdk` & `cargo-generate`

Scaffold a new Rust WASM plugin in seconds:

```bash
cargo install cargo-generate
cargo generate --path templates/pawsh-plugin-template --name my-plugin
cd my-plugin
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/my_plugin.wasm plugin.wasm
```

Implement `PawshGuestPlugin` and invoke `export_plugin!(MyPlugin);` — the SDK handles linear-memory allocation, UTF-8 decoding, JSON serialization, buffer-retry reads, and native host stubs for `cargo test`.

---

## 7. Example Plugins

Three complete, ready-to-study plugins ship under `examples/plugins/`:

1. **[`examples/plugins/rust-wasm-uptime/`](../examples/plugins/rust-wasm-uptime/)** — Rust WASM plugin using `pawsh-plugin-sdk`, tracking active sessions and completed/failed commands with a live Status Bar badge, Command Palette actions, and a Declarative UI dashboard drawer.
2. **[`examples/plugins/lua-quick-notes/`](../examples/plugins/lua-quick-notes/)** — Zero-build sandboxed Lua plugin implementing a per-context scratchpad drawer (`form`, `list`, `badge`, `button`), 4 Command Palette commands, status bar counter, toasts, and `session_opened` / `cwd_changed` hooks.
3. **[`examples/plugins/tinygo-env-badge/`](../examples/plugins/tinygo-env-badge/)** — Polyglot TinyGo WebAssembly plugin (`tinygo build -target=wasm-unknown`) implementing the linear-memory ABI directly via `//go:wasmimport pawsh ...` and `//export pawsh_*` to display color-coded `PROD` / `STAGING` / `DEV` environment badges.

---

## 8. Optional Ed25519 Package Signing

Pawsh verifies optional **Ed25519** signatures (`ring::signature::ED25519`) over the domain-separated canonical SHA-256 digest:

```text
SHA-256(
  "pawsh-plugin-sig-v2\0"
  || le64(len(id))                || id
  || le64(len(version))           || version
  || le32(api_version)
  || le64(len(min_pawsh_version)) || min_pawsh_version
  || le64(len(sorted_caps))       || [le64(len(c)) || c ...]
  || le64(len(sorted_domains))    || [le64(len(d)) || d ...]
  || le64(len(sorted_paths))      || [le64(len(p)) || p ...]
  || le64(len(entry))             || entry
  || le64(len(bytes))             || entrypoint_bytes
)
```

Attach the signature either inline in `plugin.toml` (`[signature]`) or in a detached `plugin.sig` file:

```toml
[signature]
key_id = "pawsh-community-2026"
public_key_hex = "<64-char-hex-ed25519-public-key>"
signature = "<128-char-hex-or-base64-ed25519-signature>"
```

- **Verified Signature**: Matches a trusted key in Pawsh's keyring → green **Verified Signature** badge in the approval modal.
- **Unsigned**: No signature present → warning **Unsigned** badge; users may still approve installation explicitly.
- **Invalid / Tampered**: Corrupted or mismatched signature → **hard rejected** before extraction or execution.

---

## 9. Publishing to a GitHub Plugin Index JSON

Host a `plugins-index.json` on GitHub (e.g. `raw.githubusercontent.com/<org>/<repo>/main/plugins-index.json`) and point Pawsh's Plugin Browser Index URL to it:

```json
{
  "schema_version": 1,
  "generated_at": "2026-12-27T00:00:00Z",
  "plugins": [
    {
      "id": "com.example.my_plugin",
      "name": "My Awesome Plugin",
      "version": "1.0.0",
      "api_version": 2,
      "min_pawsh_version": "1.10.0",
      "description": "Tracks build status in Pawsh",
      "description_zh_cn": "在 Pawsh 中跟踪构建状态",
      "author": "Community",
      "runtime": "wasm",
      "capabilities": ["COMMAND_PALETTE", "STATUS_BAR", "NETWORK_IO"],
      "allowed_domains": ["api.github.com"],
      "allowed_paths": [],
      "download_url": "https://github.com/example/my-plugin/releases/download/v1.0.0/my-plugin.zip",
      "sha256": "<64-char-lowercase-sha256-of-zip>"
    }
  ]
}
```

Users can then browse, inspect compatibility and signature status, approve permissions, install, update, toggle capabilities live, or uninstall directly from **Preferences → Plugins**.
