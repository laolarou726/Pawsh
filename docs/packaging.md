# Pawsh Packaging, Auto-Update & Distribution Guide

This document describes Pawsh's cross-platform update reliability architecture, Linux packaging matrix, Flatpak sandbox permissions, Nix flake support, Snap evaluation, and current release integrity policy.

---

## 1. Linux Auto-Update Matrix

Pawsh detects how it was installed at runtime (`crates/pawsh-app/src/updater/linux.rs`) and chooses the safest update workflow for each distribution format:

| Install Method | Runtime Detection | In-App Auto-Update | Update Mechanism |
|---|---|---|---|
| **AppImage** | Validated absolute `APPIMAGE` env var | **Enabled** | Downloads verified `.AppImage`, checks SHA-256 + `\x7fELF` header, backs up previous AppImage, swaps atomically via sibling `rename(2)`, relaunches with health-check rollback. |
| **Standalone `.tar.gz`** | User-writable install directory (outside `/usr/bin`, `/bin`, `/opt`, `/nix/store`) | **Enabled** | Downloads verified `.tar.gz`, safely extracts `bin/pawsh` (rejecting traversal/symlinks, validating `\x7fELF`), backs up previous binary, swaps atomically via sibling `rename(2)`, relaunches with health-check rollback. |
| **Flatpak** | `/.flatpak-info` or `FLATPAK_ID` | Deferred to Flatpak | Displays bilingual (`en` / `zh-CN`) notice in **Preferences → About** with one-click copy for `flatpak update io.github.pawsh.Pawsh`. |
| **Debian / Ubuntu (`.deb`)** | System path (`/usr/bin/pawsh`) or dpkg metadata | Deferred to APT | Displays bilingual notice with `sudo apt update && sudo apt upgrade pawsh`. |
| **Fedora / RHEL / openSUSE (`.rpm`)** | System path or RPM database metadata | Deferred to DNF/RPM | Displays bilingual notice with `sudo dnf upgrade pawsh`. |
| **Arch Linux (AUR `pawsh-bin`)** | System path with `pawsh`/`pawsh-bin` in `/var/lib/pacman/local` | Deferred to AUR/pacman | Displays bilingual notice with `paru -Syu pawsh-bin`. |
| **Nix Flake / NixOS** | `/nix/store/`, `/.nix-profile/`, or `/etc/profiles/per-user/` | Deferred to Nix | Displays bilingual notice with `nix flake update && nix profile upgrade pawsh`. |

Package-managed installs never attempt self-overwrite and never make background auto-update network requests.

---

## 2. Post-Update Health Check & Automatic Rollback

All in-place updates (Windows, macOS, Linux AppImage, and Linux standalone `tar.gz`) are protected by a deterministic two-layer health-check and rollback state machine (`crates/pawsh-app/src/updater/health.rs`):

1. **Pre-Swap Backup & Atomic Sentinel**:
   - Before replacing the installed executable or `.app` bundle, Pawsh copies the working previous version into `<config_root>/updates/rollback-backup/v<previous>/<artifact>` via sibling staging + atomic rename.
   - Pawsh atomically writes `<config_root>/updates/pending-update.json` recording `previous_version`, `target_version`, `backup_path`, `install_path`, `launched_at_utc`, `attempt_count = 0`, `max_attempts = 1`, and `health_window_secs = 15`.
2. **Stability Confirmation**:
   - On startup of the newly installed version, `evaluate_startup_health` increments `attempt_count` to `1` before opening windows.
   - Once `PawshWorkbench` mounts cleanly, a non-blocking Tokio timer waits `health_window_secs` (15 seconds) and then runs `mark_startup_healthy()`, removing `pending-update.json` and cleaning up the rollback backup.
   - If the user intentionally quits cleanly after the workbench has mounted, `cx.on_app_quit` marks the launch healthy so quick exits never trigger false rollbacks.
3. **Automatic Rollback & Loop Prevention**:
   - **Helper-level early-exit guard** (Linux AppImage / `tar.gz`): the detached relaunch helper watches the new process during the 15-second window; if it exits with a non-zero code while `pending-update.json` still exists, the helper immediately restores `backup_path` -> `install_path`, writes `rollback-notice.json`, removes `pending-update.json`, and relaunches the restored version.
   - **Startup-level fallback** (Windows, macOS, Linux): if a new version crashes/panics/aborts during startup before confirming health, the next launch observes `attempt_count >= max_attempts` (`1 >= 1`), atomically restores `backup_path` -> `install_path`, deletes `pending-update.json`, writes `rollback-notice.json`, and relaunches the restored version.
   - **Infinite-loop guard**: `pending-update.json` is unconditionally removed on rollback or when corrupt/missing backup files are encountered (`RecoveredCorruptSentinel`), ensuring startup can never loop infinitely.
4. **User-Visible Bilingual Rollback Banner**:
   - On launch after an automatic rollback, Pawsh reads `rollback-notice.json` and displays a High-Contrast-safe warning banner at the top of the workbench (`en` + `zh-CN`) naming the failed version and the restored version, with **View Releases** and **Dismiss** buttons. Dismissing deletes `rollback-notice.json` off the UI thread.

---

## 3. Flatpak Sandbox Permissions & Portals

The Flatpak manifest (`packaging/flatpak/io.github.pawsh.Pawsh.yml`, generated deterministically by `scripts/generate-package-manifests.py`) follows least-privilege Flathub guidelines:

| Permission | Purpose |
|---|---|
| `--share=ipc`, `--socket=wayland`, `--socket=fallback-x11`, `--device=dri` | GPU-accelerated GPUI 0.3 window rendering on Wayland and X11. |
| `--share=network` | SSH, SFTP/SCP, Telnet, Mosh, RDP, VNC, and optional plugins. |
| `--socket=ssh-auth` | Access to the host `SSH_AUTH_SOCK` agent socket without exposing private keys. |
| `--filesystem=xdg-config/pawsh:create` | Pawsh configuration (`config.toml`, themes, profiles). |
| `--filesystem=xdg-data/pawsh:create` | Persistent local history database, scrollback cache, and plugin data. |
| `--filesystem=xdg-cache/pawsh:create` | Ephemeral caches and temporary assets. |
| `--filesystem=~/.ssh:ro` | Read-only access to `~/.ssh/config`, `known_hosts`, and user public/private keys. |
| `--talk-name=org.freedesktop.portal.Desktop` | XDG Desktop Portals for native file open/save dialogs, URL opening, and system theme/accent detection. |
| `--talk-name=org.freedesktop.secrets` | Secret Service D-Bus keychain (`oo7`) for encrypted SSH/plugin credentials. |
| `--talk-name=org.freedesktop.Notifications` | Native desktop notifications. |

### Removed Broad Permissions & User Overrides

- **`--filesystem=home` removed**: Replaced by scoped `xdg-{config,data,cache}/pawsh:create`, read-only `~/.ssh:ro`, and `org.freedesktop.portal.Desktop` file chooser portals.
- **`--talk-name=org.freedesktop.Flatpak` removed**: Pawsh does not require host-escape `flatpak-spawn --host` by default; the Flatpak runtime provides a local shell and full remote SSH/SFTP/RDP/VNC/Serial workflows natively.
  - Users who explicitly want host-shell spawning via `flatpak-spawn --host` can opt in per user:
    ```bash
    flatpak override --user --talk-name=org.freedesktop.Flatpak io.github.pawsh.Pawsh
    ```
  - Users who prefer even stricter isolation (no `~/.ssh` read access, agent-only) can revoke `~/.ssh:ro`:
    ```bash
    flatpak override --user --nofilesystem=~/.ssh io.github.pawsh.Pawsh
    ```

---

## 4. Nix Flake Usage

The repository root provides a pure-Rust `flake.nix` supporting `x86_64-linux`, `aarch64-linux`, `x86_64-darwin`, and `aarch64-darwin` with zero OpenSSL/libssh2/CMake dependencies:

```bash
# Run Pawsh directly from the flake
nix run github:laolarou726/Pawsh

# Install into your user profile
nix profile install github:laolarou726/Pawsh

# Enter a reproducible development shell with rustc, clippy, rustfmt, and GPUI runtime libs
nix develop github:laolarou726/Pawsh
```

To consume Pawsh in a NixOS or Home Manager flake:

```nix
{
  inputs.pawsh.url = "github:laolarou726/Pawsh";

  outputs = { nixpkgs, pawsh, ... }: {
    # Reference `pawsh.packages.${system}.default` in `environment.systemPackages`
    # or `home.packages`.
  };
}
```

On Linux, `flake.nix` wraps `bin/pawsh` with `LD_LIBRARY_PATH` pointing to `fontconfig`, `freetype`, `libGL`, `libxkbcommon`, `vulkan-loader`, `wayland`, and X11/XCB runtime libraries so GPUI's dynamic library loading works cleanly on both NixOS and non-NixOS hosts.

---

## 5. Snap Packaging Evaluation

Pawsh intentionally **does not publish a Snap package** at this time:

1. **Confinement vs. Terminal Emulators**: A general-purpose terminal emulator spawns arbitrary user shells, compilers, SSH clients, and host toolchains. Under Snap's `strict` confinement, access to host binaries and arbitrary project trees is blocked, making a terminal unusable unless granted **`classic` confinement**.
2. **Store Review Friction & Lost Sandbox Guarantees**: `classic` confinement disables AppArmor sandboxing completely, requires manual Snap Store approval per application, and introduces slow distribution-specific review overhead while providing weaker isolation than Flatpak's portal-based model.
3. **Ecosystem Coverage**: Pawsh already delivers universal single-file Linux binaries (**AppImage** with in-app atomic auto-update), native system packages (**`.deb`**, **`.rpm`**, **AUR `pawsh-bin`**), a portal-hardened **Flatpak**, standalone **`.tar.gz`**, and a reproducible **Nix Flake**, covering Ubuntu/Debian, Fedora/RHEL/SUSE, Arch, Immutable/Silverblue, and NixOS without requiring `snapd`.

---

## 6. Code Signing & Release Integrity Policy

- **Current Integrity Controls**: Every official Pawsh release enforces HTTPS-only GitHub Releases URLs (`github.com` / `githubusercontent.com`), strict redirect host validation, download size caps, and mandatory **SHA-256 verification** against `release-manifest.json` / `SHA256SUMS.txt` before any archive extraction or binary swap.
- **Deferred Code Signing**: macOS Developer ID signing/notarization (`notarytool` / `stapler`), Windows Authenticode signing, and detached Ed25519/minisign release signatures are intentionally deferred until maintainer signing certificates are provisioned. On macOS, the updater continues to clear `com.apple.quarantine` (`xattr -cr`) on verified bundles, and Homebrew Cask caveats continue to document Gatekeeper allowance cleanly.
