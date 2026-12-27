# Upgrading from Pawsh 1.x to 2.0.0

Pawsh **2.0.0** consolidates six major roadmap phases across terminal ergonomics, AI Assistant 2.0, pure-Rust remote workflows (SSH, SFTP 2.0, RDP/VNC, ZMODEM/`trzsz`), productivity/workflows (Launch Configs, Runbooks, History, Side-Panel Docking, Cloud Sync 2.0), and platform engineering (`wasmi` 2.0 external plugins, JSON Schema config robustness, Fluent `.ftl` i18n, AccessKit 0.24 + Linux AT-SPI2, and hardened packaging).

Most user settings migrate **automatically and safely** on first launch. This guide documents every automatic upgrade, breaking change, and recommended post-upgrade check.

---

## Quick Upgrade Summary

| Area | Automatic or Action Needed? | Summary |
| :--- | :--- | :--- |
| **`config.toml` (`v0/v1 → v2`)** | **Automatic** (with backup) | Upgrades legacy keys & plugin aliases, creates atomic `config.toml.pre-migration-*` backup, adds `#:schema` hint, flags unknown keys non-fatally. |
| **External WASM / Lua Plugins** | **Breaking (Action needed)** | External Plugin **ABI v2** (`api_version = 2`, `wasmi` 2.0, explicit capabilities, Ed25519 manifest-bound signing). Re-install or update 1.x external plugins. |
| **Shell Integration** | **Automatic** (optional cleanup) | Zero-rc-edit `auto` mode is now default; optionally run **Remove Legacy Shell Integration** to clean old 1.x rc-file blocks. |
| **Fluent (`.ftl`) Localization** | **Automatic** | Data-driven `Locale` replaces hardcoded Rust string tables; existing `ui.locale` settings keep working seamlessly. |
| **SSH Nested Host Folders** | **Automatic** | Flat `group` names normalize cleanly into slash-separated folders (`Prod/EU/DB`); existing flat groups work unchanged. |
| **Cloud Sync 2.0 Team Vaults** | **Action recommended** | Team Vaults now enforce OS-keychain Ed25519 per-member push signatures and cryptographic role checks. |
| **Linux Flatpak Sandbox** | **Breaking (if using host shell)** | Broad `--filesystem=home` and `--talk-name=org.freedesktop.Flatpak` removed; see override commands below if needed. |
| **Auto-Updater & Releases** | **Automatic** | Post-update health-check rollback + Linux AppImage/`tar.gz` auto-update active; official builds remain unsigned/ad-hoc with SHA-256 verification. |

---

## 1. Configuration Schema & Automatic `v0 → v1 → v2` Migrations

On first launch of Pawsh 2.0.0, `ConfigStore` runs an ordered migration pipeline (`crates/pawsh-config/src/migrations.rs`) on your raw TOML table **before** typed deserialization:

1. **Atomic Pre-Migration Backup:** Before writing any migrated `config.toml`, Pawsh atomically writes your exact original bytes to `config.toml.pre-migration-v<from>-to-v<to>-<UTC>` (retaining up to 5 backups). If creating the backup fails, Pawsh skips overwriting `config.toml`.
2. **Automatic Key & Namespace Upgrades:**
   - **Step `v0 → v1` (legacy unversioned 1.x configs):**
     - Moves legacy top-level keys (`active_theme`, `[acrylic]`, `sidebar_open`, `sidebar_width`, `[[ssh_hosts]]`) into `[plugins.settings."pawsh.*"]` without clobbering existing plugin tables.
     - Normalizes legacy aliases: `ui.language → ui.locale`, `ui.density → ui.ui_density`, `terminal.cursor_shape → terminal.cursor_style`, `terminal.bell_audio → terminal.audio_bell`, and `logging.directory → logging.log_dir`.
   - **Step `v1 → v2` (upgrade to Pawsh 2.0, `config_version = 2`):**
     - Migrates `[ui.panel_docks]` → `[ui.plugin_panel_docks]`, trims keys, drops empty keys, and lowercases `"left"`/`"right"`.
     - Normalizes `terminal.option_as_alt` (converts legacy booleans `true → "both"`, `false → "none"`, and case-insensitive strings).
     - Moves direct `[plugins."pawsh.*"]` subtables into `[plugins.settings."pawsh.*"]` and canonicalizes legacy plugin ID aliases (`pawsh.theme → pawsh.themes`, `pawsh.acrylic → pawsh.window_effects`, `pawsh.statusbar → pawsh.status_bar`).
3. **Forward-Version Protection:** If you later open a `config.toml` saved by a newer Pawsh (`config_version > 2`), Pawsh loads it best-effort **without** downgrading or overwriting disk.
4. **Editor Validation (`#:schema`) & Unknown-Key Banner:**
   - Saved configs automatically include a `#:schema` directive pointing to [`assets/schema/config.schema.json`](../assets/schema/config.schema.json) (Draft 2020-12) for Taplo / Even Better TOML autocomplete and inline validation.
   - Unknown keys (such as typos) never prevent Pawsh from starting; instead, Pawsh surfaces a dismissible bilingual **Unknown Keys** banner (**Open `config.toml`** / **Dismiss**) that auto-clears once fixed and hot-reloaded.
   - Syntax/type errors enter read-only recovery mode with automatic `config.toml.broken-<UTC>` backups (up to 5 retained).
5. **Export, Preview-Diff Import & Reset:** Open **Preferences → About** to export a secret-scrubbed `.zip` settings bundle (strictly excluding OS keychain secrets, SSH keys, and `workspace_trust.json`), import with a validated per-file/per-key preview diff, or reset all settings with an automatic timestamped backup in `<config_root>/backups/`.

---

## 2. Breaking Changes: External Plugin Runtime & ABI v2

Pawsh 2.0 replaces its legacy custom WASM 1.0 subset interpreter with pure-Rust **`wasmi` 2.0** (full WebAssembly 2.0 specification, deterministic fuel metering, `StoreLimits` memory/table caps) alongside a modular hardened pure-Rust Lua VM.

**External plugins written for Pawsh 1.x must be updated for ABI v2:**

1. **Manifest Version & Compatibility Fields (`plugin.toml`):**
   - `api_version = 2` is now **required** (v1 manifests are rejected at install and load time with a clear compatibility error).
   - `min_pawsh_version` is validated against the running Pawsh semver.
2. **Explicit Capabilities & User Approval:**
   - Every external plugin must declare only the capabilities it uses (`COMMAND_PALETTE`, `STATUS_BAR`, `DECLARATIVE_UI`, `SESSION_EVENTS`, `TERMINAL_READ`, `TERMINAL_WRITE`, `NETWORK_IO`, `FILESYSTEM_READ`, etc.) plus optional `[permissions] allowed_domains` and `allowed_paths`.
   - Users explicitly review and approve permissions in the **Install & Permission Approval Modal** and can toggle individual capabilities live in **Preferences → Plugins**.
   - `TERMINAL_WRITE` never bypasses `PROD`/`STAGING` environment isolation; `NETWORK_IO` enforces HTTPS-only domain allow-lists with SSRF redirect protection; `FILESYSTEM_READ` enforces canonicalized symlink-safe directory jails.
3. **Ed25519 Manifest-Bound Signatures:**
   - Optional package signatures now bind the canonical `pawsh-plugin-sig-v2` digest covering plugin ID, version, `api_version`, `min_pawsh_version`, sorted capabilities, `allowed_domains`, `allowed_paths`, entry filename, and entrypoint bytes (inline `[signature]` in `plugin.toml` or detached `plugin.sig`). Tampered or invalid signatures are hard-rejected.
4. **Stable WIT Contract & `pawsh-plugin-sdk`:**
   - WASM guests must export `pawsh_plugin_abi_version() -> 2`, `pawsh_alloc`, `pawsh_dealloc`, `pawsh_init`, and optional `pawsh_handle_event` / `pawsh_command` / `pawsh_render_panel` against [`crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit`](../crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit).
   - Rust authors should migrate to `#![no_std]` `pawsh-plugin-sdk` (`export_plugin!(MyPlugin);`) or scaffold from `templates/pawsh-plugin-template`.
   - See the complete [External Plugin Developer Guide (`docs/plugin-dev-guide.md`)](plugin-dev-guide.md) and working examples under `examples/plugins/`.

---

## 3. Automatic Shell Integration & Legacy Dotfile Cleanup

Pawsh 2.0 defaults to `terminal.shell_integration = "auto"`, injecting OSC 133 / OSC 7 / OSC 1337 hooks for `zsh`, `bash`, `fish`, `pwsh`, and `nushell` at PTY spawn time without editing dotfiles.

- While existing Pawsh 1.x rc-file blocks are automatically suppressed during `auto` startup to avoid duplicate markers, we recommend cleaning them out once via **Preferences → Terminal → Shell Integration → Remove Legacy Shell Integration** (or Command Palette → `core.remove_legacy_shell_integration`).
- See [`docs/shell-integration.md`](shell-integration.md) for per-shell injection details and opt-in SSH remote bootstrap (`InjectMemory` / `InstallRemote`).

---

## 4. Fluent (`.ftl`) Internationalization & Data-Driven `Locale`

Pawsh 2.0 transitions localization to Mozilla **Fluent (`.ftl`)** message bundles backed by a data-driven `Locale` identifier:

- **Users:** Existing `ui.locale = "en"` or `ui.locale = "zh-CN"` settings continue working without change, and switching locales in **Preferences → Terminal → Language** still updates all open windows live.
- **Translators & Contributors:** Adding a new language no longer requires editing Rust `enum` variants across dozens of crates; community localizations are contributed as `.ftl` bundles with automatic English fallback. See [`docs/translating.md`](translating.md).

---

## 5. Nested SSH Host Folders & Legacy Device Compatibility

- **Automatic Nested Folders:** Existing flat SSH host `group` values (e.g., `"Production"`) load cleanly as single-level folders. You can now organize hosts into arbitrary slash-separated hierarchies (`Prod/EU/DB`) via sidebar drag-and-drop or the keyboard-accessible **Move to folder…** modal.
- **Legacy SSH Compatibility:** Default SSH connections remain strictly modern (no weak SHA-1 or AES-CBC algorithms). If you connect to older switches, routers, or embedded appliances that require legacy algorithms, enable **Legacy compatibility** (`legacy_compatibility = true`) per host in the SSH Host Editor; active legacy sessions display explicit `LEGACY` badges and a top warning banner.

---

## 6. Cloud Sync 2.0 & Signed Team Vault Upgrade Notes

- **Personal Sync Scopes:** Cloud Sync 2.0 exposes 5 individually toggleable end-to-end encrypted scopes (`hosts`, `keybindings`, `launch_configs`, `runbooks`, `history`). Opt-in debounced auto-sync is **off by default** and configurable in **Preferences → Cloud Sync** (or first-run onboarding).
- **Upgrading Team Vaults:**
  - Team Vault pushes are now cryptographically signed with per-member **Ed25519** keys stored exclusively in the OS keychain and verified against a hash-chained monotonic `SignedMemberManifest`.
  - **Recommended upgrade order:** Have the Team Vault **Owner** upgrade to Pawsh 2.0 first to initialize/publish the signed member manifest, then have Admins/Editors/Viewers upgrade so each member's Ed25519 key is enrolled.
  - Role permissions are now enforced cryptographically on every pull (Viewer pushes, tampered payloads, revoked keys, and manifest rollbacks are rejected). When revoking a compromised member's key, rotate the shared vault passphrase as prompted in **Preferences → Cloud Sync** and inspect activity in the tamper-evident **Team Audit Trail**.

---

## 7. Updater Health-Check Rollback, Linux Auto-Update & Hardened Flatpak

- **Automatic Rollback:** In-place updates on Windows, macOS, Linux **AppImage**, and user-writable Linux **`.tar.gz`** installs now preserve a pre-swap backup and write an atomic `pending-update.json` sentinel. If a newly updated version crashes or exits abnormally during its 15-second startup health window, Pawsh automatically restores the previous working version and displays a bilingual rollback notice banner on next launch.
- **Release Integrity & Code Signing Status:** Official Pawsh releases are currently **unsigned / ad-hoc builds** (macOS Developer ID notarization, Windows Authenticode, and detached minisign release signatures are deferred until signing certificates are provisioned). Every download enforces HTTPS-only GitHub Releases URLs and mandatory **SHA-256** verification against `release-manifest.json` / `SHA256SUMS.txt`.
- **Flatpak Sandbox Tightening (Breaking for Host-Shell Users):**
  - Broad `--filesystem=home` and `--talk-name=org.freedesktop.Flatpak` permissions have been removed in favor of XDG Desktop Portals (`org.freedesktop.portal.Desktop`), scoped `xdg-{config,data,cache}/pawsh:create`, and read-only `~/.ssh:ro`.
  - If your workflow relies on spawning host binaries via `flatpak-spawn --host`, re-enable the portal talk permission per user:
    ```bash
    flatpak override --user --talk-name=org.freedesktop.Flatpak io.github.pawsh.Pawsh
    ```
  - If you prefer agent-only SSH without `~/.ssh` read access inside the sandbox:
    ```bash
    flatpak override --user --nofilesystem=~/.ssh io.github.pawsh.Pawsh
    ```
- See [`docs/packaging.md`](packaging.md) for the complete Linux update matrix and Nix Flake instructions.

---

## 8. Contributor & Maintainer Notes

If you maintain forks, internal patches, or built-in plugins on top of Pawsh's Rust workspace:

- **Modular `< 1,500`-Line Architecture & `PawshWorkbench` Substate Split:** Large core files (`pawsh-term` OSC 133, `pawsh-ssh` SFTP client, `pawsh-app` OOBE / Terminal settings / global search / window modes) and large plugin files (`pawsh.sftp`, `pawsh.cloud_sync`, `pawsh.ssh`, `pawsh.intellisense`) were split into cohesive submodules under 1,500 lines, and `PawshWorkbench`'s 145 flat runtime fields were decomposed into `CoreState` plus 5 cohesive substates (`SessionsState`, `LayoutState`, `ChromeState`, `OverlayState`, `ServicesState` in `crates/pawsh-app/src/workbench/substates.rs`, alongside `appearance.rs` and `window_ops.rs`).
- **Stricter Safety, i18n & Supply-Chain Gates:**
  - Workspace enforces `unwrap_used = "deny"`, `undocumented_unsafe_blocks = "deny"`, `correctness = "deny"`, `suspicious = "deny"`, and `unsafe_op_in_unsafe_fn` (every `unsafe` FFI/OS block carries a `// SAFETY:` justification and every `unsafe fn` carries `/// # Safety` docs).
  - Pure-Rust supply chain and governance are mechanically verified by `cargo deny check --all-features` (`deny.toml`), 8 libFuzzer targets in `fuzz/` + nightly fuzzing CI, `proptest` suites, Criterion benchmark regression guards (`>10%`), `pawsh-i18n-macros` + `scripts/check-i18n-keys.py`, and `python3 scripts/check-docs-counts.py`.
- See [`CONTRIBUTING.md`](../CONTRIBUTING.md) and [`docs/architecture.md`](architecture.md) for full contributor workflow and layer rules.
