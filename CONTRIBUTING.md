# Contributing to Pawsh

Thank you for your interest in contributing to **Pawsh**! This guide covers our architecture rules, Pure-Rust supply-chain policy, local development setup, quality gates, and pull request expectations.

By participating in this project, you agree to abide by our [Code of Conduct](CODE_OF_CONDUCT.md).

---

## 1. Architecture & Layering Rules

Pawsh is organized as a **strict 5-layer acyclic Rust workspace** (see [`docs/architecture.md`](docs/architecture.md) for the full DAG):

| Layer | Crates | Strict Rules |
| :--- | :--- | :--- |
| **Layer 0** | `crates/pawsh-i18n-macros`, `crates/pawsh-core` | Zero UI (`gpui-kit` / `gpui`), zero plugin crates, zero transport implementations. |
| **Layer 1** | `pawsh-config`, `pawsh-plugin-api`, `pawsh-term`, `pawsh-ssh` | Zero UI (`gpui-kit` / `gpui`). Core (`pawsh-app --no-default-features`) must **never** depend on `pawsh-ssh`. |
| **Layer 2** | `pawsh-motion`, `pawsh-components`, `pawsh-ui`, `pawsh-plugin-runtime`, `pawsh-plugin-sdk` | `pawsh-motion` and `pawsh-plugin-sdk` have zero `pawsh-*` deps; `pawsh-components` depends only on `pawsh-motion`; `pawsh-plugin-runtime` has zero UI deps. |
| **Layer 3** | `plugins/pawsh-plugin-*` | **Zero cross-plugin dependencies.** Peer plugins integrate strictly via `ServiceRegistry`, `HostEvent`, and `HostAction` (see [`docs/plugin-api.md`](docs/plugin-api.md)). |
| **Layer 4** | `crates/pawsh-app` | Thin composition root. Every built-in plugin and `pawsh-plugin-runtime` is wired optionally in `bootstrap.rs` only; `--no-default-features` must always compile and pass tests. |

### Key Engineering Invariants

- **100% Pure-Rust Supply Chain:** Do **not** introduce C/C++ crypto, TLS, SSH, D-Bus, codec, or embedded VM dependencies (`openssl`, `openssl-sys`, `native-tls`, `libssh2-sys`, `ssh2`, `curl-sys`, `libdbus-sys`, `dbus`, `openh264-sys2`, `boring`, `mlua`, `wasmtime`, CMake build scripts). Enforced mechanically via `deny.toml` (`cargo deny check --all-features`).
- **Zero-Stall UI Thread:** Never run disk I/O, network I/O, compression, crypto KDFs, or blocking subprocesses on the GPUI main thread. Use background Tokio tasks on Pawsh's `"pawsh-io"` runtime and publish snapshots back asynchronously.
- **Zero Overhead When Disabled:** Every plugin must clean up background tasks, timers, tunnels, observers, and services cleanly on `deactivate()` so disabled plugins consume zero CPU and zero wakeups.
- **Modular Code Size:** Keep source files cohesive and under **1,500 lines**. Split large views/state machines into focused submodules.
- **Panic & `unsafe` Hygiene:** Production code enforces `unwrap_used = "deny"`, `undocumented_unsafe_blocks = "deny"`, `correctness = "deny"`, and `suspicious = "deny"`. Avoid `unsafe`; when OS FFI genuinely requires it, include a clear `// SAFETY:` justification on every `unsafe` block and `/// # Safety` docs on every `unsafe fn`.

---

## 2. Development Setup

### Prerequisites

- **Rust Toolchain:** Pinned automatically via [`rust-toolchain.toml`](rust-toolchain.toml) (`clippy` and `rustfmt` included).
- **Recommended Tools:**
  ```bash
  cargo install cargo-nextest cargo-deny
  ```
- **Platform Libraries:**
  - **macOS:** Xcode Command Line Tools (`xcode-select --install`).
  - **Windows:** Visual Studio Build Tools with the MSVC C++ workload.
  - **Linux (Debian/Ubuntu):**
    ```bash
    sudo apt-get install -y build-essential pkg-config \
      libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libxkbcommon-x11-dev \
      libwayland-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev \
      libxcb-xfixes0-dev libvulkan-dev libx11-dev libx11-xcb-dev
    ```
  - **Nix:** Run `nix develop` to enter a reproducible development shell with all required dependencies.

### Common Commands

```bash
# Run Pawsh with all built-in plugins
cargo run -p pawsh-app --bin pawsh

# Run Core-only mode at runtime (no plugins active)
cargo run -p pawsh-app --bin pawsh -- --no-plugins

# Compile Core-only mode (excludes all plugin crates & external runtime)
cargo build -p pawsh-app --no-default-features --bin pawsh
```

---

## 3. Quality Gates (Run Before Opening a PR)

CI enforces all **8 quality gates** below across Linux, macOS, and Windows:

1. **Formatting:**
   ```bash
   cargo fmt --all -- --check
   ```
2. **Workspace Clippy (all targets & features, warnings denied):**
   ```bash
   cargo lint
   # equivalent to: cargo clippy --workspace --all-targets --all-features -- -D warnings
   ```
3. **Core-Only Clippy (`--no-default-features`):**
   ```bash
   cargo lint-core
   # equivalent to: cargo clippy -p pawsh-app --no-default-features --all-targets -- -D warnings
   ```
4. **Full Workspace Tests:**
   ```bash
   cargo test-all
   # equivalent to: cargo nextest run --workspace
   ```
5. **Core-Only Tests (`--no-default-features`):**
   ```bash
   cargo test-core
   # equivalent to: cargo nextest run -p pawsh-app --no-default-features
   ```
6. **Doc Tests:**
   ```bash
   cargo test --doc --workspace
   ```
7. **Supply-Chain Audit (`cargo-deny`):**
   ```bash
   cargo deny check --all-features
   ```
8. **i18n Keys, Docs Counts & Script Unit Tests:**
   ```bash
   python3 scripts/check-i18n-keys.py
   python3 scripts/check-docs-counts.py
   python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v
   ```

> **Changing `AppConfig` fields?** Regenerate the checked-in JSON Schema so schema freshness tests pass:
> ```bash
> cargo run -p pawsh-config --bin generate-config-schema
> ```

---

## 4. UI, Localization & Accessibility Expectations

Every user-facing change must meet Pawsh's polish standards:

- **Bilingual / Fluent (`.ftl`) UI:** Never hardcode English-only strings in UI code. Add Fluent message entries for both **English (`en`)** and **Simplified Chinese (`zh-CN`)**. See [`docs/translating.md`](docs/translating.md) for localization workflows and adding new community languages.
- **Accessibility & Keyboard Navigation:** Interactive controls must provide semantic roles/labels (AccessKit 0.24), full keyboard reachability (`Tab` / `Shift+Tab` / `Enter` / `Space` / `Escape`), deterministic modal focus trapping, WCAG focus-ring contrast (`>= 3.0:1` standard, `>= 4.5:1` on all 4 High-Contrast themes), clean scaling across `0.75x–2.0x`, and respect for OS **Reduced Motion**. See [`docs/accessibility.md`](docs/accessibility.md).
- **Visual Design Consistency:** Follow the design tokens, spacing, and quiet chrome guidelines in [`docs/design-spec.md`](docs/design-spec.md).

---

## 5. Building Plugins & Community Contributions

- **Third-Party External Plugins (WASM / Lua):** Prefer building new integrations as standalone external plugins using `pawsh-plugin-sdk` (`wasmi` 2.0) or Lua when they don't require core engine hooks. Start with [`docs/plugin-dev-guide.md`](docs/plugin-dev-guide.md) ([中文版](docs/plugin-dev-guide_CN.md)) and `examples/plugins/`.
- **Built-in Plugins:** For first-party workspace plugins, follow [`docs/plugin-api.md`](docs/plugin-api.md), wire your crate behind its own Cargo feature in `crates/pawsh-app/Cargo.toml` and `crates/pawsh-app/src/bootstrap.rs`, and update `README.md`, `README_CN.md`, and `docs/architecture.md` (verified by `scripts/check-docs-counts.py`).
- **Translations:** See [`docs/translating.md`](docs/translating.md).

---

## 6. Pull Request Guidelines

- Use clear [Conventional Commits](https://www.conventionalcommits.org/) (e.g., `feat(sftp): ...`, `fix(term): ...`, `docs(community): ...`, `refactor(ssh): ...`).
- Keep PRs focused and include unit or integration tests covering new behavior and edge cases.
- Update `CHANGELOG.md` and `CHANGELOG_CN.md` under `## [Unreleased]` for user-visible changes.
- Complete every relevant checkbox in the [Pull Request Template](.github/pull_request_template.md).
