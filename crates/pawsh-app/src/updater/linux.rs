//! Linux installation-method detection, in-place atomic auto-update for AppImage and
//! standalone `.tar.gz` installs, and bilingual package-manager update guidance (`P6.2`).
//!
//! Security & Reliability:
//! - AppImage and standalone `tar.gz` updates verify ELF magic bytes (`\x7fELF`), back up the
//!   previous executable into `<updates_dir>/rollback-backup/`, write an atomic
//!   `pending-update.json` sentinel, swap atomically via sibling `rename(2)`, and launch a
//!   detached shell helper that monitors the new process during the health window and restores
//!   the backup automatically on early abnormal exit.
//! - Package-managed installs (`Flatpak`, `Deb`, `Rpm`, `Aur`, `Nix`) NEVER attempt self-overwrite;
//!   instead they surface clear bilingual (`en` + `zh-CN`) upgrade instructions for the owning
//!   package manager.

use crate::updater::github::UpdateError;
use crate::updater::health::{
    PendingUpdateSentinel, backup_install_artifact, pending_update_path,
    write_pending_update_sentinel,
};
#[cfg(target_os = "linux")]
use crate::updater::health::{
    RollbackNotice, RollbackReason, cleanup_backup_artifact, restore_backup_artifact,
    rollback_notice_path,
};
use crate::updater::platform::{InstallKind, extract_binary_from_tar_gz, is_directory_writable};
use pawsh_core::Locale;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Flatpak application ID matching `packaging/flatpak/io.github.pawsh.Pawsh.yml`.
pub const FLATPAK_APP_ID: &str = "io.github.pawsh.Pawsh";

/// Concrete Linux installation format detected at runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinuxInstallKind {
    /// Standalone AppImage executable (from validated `APPIMAGE` environment variable).
    AppImage(PathBuf),
    /// Standalone extracted `.tar.gz` binary installed in a user-writable directory.
    Tarball(PathBuf),
    /// Sandboxed Flatpak install (`/.flatpak-info` or `FLATPAK_ID`).
    Flatpak,
    /// Debian/Ubuntu APT package (`/usr/bin/pawsh` managed by `dpkg`/`apt`).
    Deb,
    /// Fedora/RHEL/openSUSE RPM package (`rpm`/`dnf`).
    Rpm,
    /// Arch Linux AUR package (`pawsh-bin` via `pacman`/AUR helper).
    Aur,
    /// Reproducible Nix store installation (`/nix/store/...` or Nix profile).
    Nix,
}

impl LinuxInstallKind {
    /// Converts this detailed Linux install classification into the cross-platform [`InstallKind`].
    #[must_use]
    pub const fn to_install_kind(&self) -> InstallKind {
        match self {
            Self::AppImage(_) => InstallKind::LinuxAppImage,
            Self::Tarball(_) => InstallKind::LinuxTarball,
            Self::Flatpak => InstallKind::LinuxFlatpak,
            Self::Deb => InstallKind::LinuxDeb,
            Self::Rpm => InstallKind::LinuxRpm,
            Self::Aur => InstallKind::LinuxAur,
            Self::Nix => InstallKind::LinuxNix,
        }
    }

    /// Returns `true` when Pawsh can perform SHA-256 verified in-app auto-update and restart.
    #[must_use]
    pub const fn supports_in_app_auto_update(&self) -> bool {
        matches!(self, Self::AppImage(_) | Self::Tarball(_))
    }

    /// Returns the filesystem path replaced during in-app auto-update, if applicable.
    #[must_use]
    pub fn self_update_target(&self) -> Option<&Path> {
        match self {
            Self::AppImage(p) | Self::Tarball(p) => Some(p.as_path()),
            Self::Flatpak | Self::Deb | Self::Rpm | Self::Aur | Self::Nix => None,
        }
    }
}

/// Pure probe snapshot passed into [`detect_linux_install_kind_from_env`] for deterministic testing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinuxInstallProbe {
    pub exe_path: PathBuf,
    pub appimage_env: Option<String>,
    pub flatpak_id_env: Option<String>,
    pub flatpak_info_exists: bool,
    pub exe_dir_writable: bool,
    pub has_pacman_pawsh: bool,
    pub has_dpkg_pawsh: bool,
    pub has_rpm_pawsh: bool,
    pub has_dpkg_tool: bool,
    pub has_rpm_tool: bool,
}

/// Pure, cross-platform Linux installation-method classifier.
///
/// Detection priority:
/// 1. Flatpak sandbox (`/.flatpak-info` or non-empty `FLATPAK_ID`)
/// 2. Nix store / Nix profile path (`/nix/store/`, `/.nix-profile/`, `/etc/profiles/per-user/`)
/// 3. AppImage (`APPIMAGE` env var pointing to a validated absolute path)
/// 4. System-managed paths (`/usr/bin/`, `/bin/`, `/usr/local/bin/`, `/opt/`) or read-only dir ->
///    AUR / Deb / Rpm via package metadata & manager hints
/// 5. Standalone user-writable directory -> `Tarball(exe_path)`
#[must_use]
pub fn detect_linux_install_kind_from_env(probe: &LinuxInstallProbe) -> LinuxInstallKind {
    if probe.flatpak_info_exists
        || probe
            .flatpak_id_env
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
    {
        return LinuxInstallKind::Flatpak;
    }

    let normalized = probe.exe_path.to_string_lossy().replace('\\', "/");
    if is_nix_managed_path(&normalized) {
        return LinuxInstallKind::Nix;
    }

    if let Some(raw_appimage) = probe.appimage_env.as_deref()
        && let Some(valid_path) = validate_appimage_env_path(raw_appimage)
    {
        return LinuxInstallKind::AppImage(valid_path);
    }

    if is_system_managed_linux_path(&normalized) || !probe.exe_dir_writable {
        if probe.has_pacman_pawsh {
            return LinuxInstallKind::Aur;
        }
        if probe.has_dpkg_pawsh {
            return LinuxInstallKind::Deb;
        }
        if probe.has_rpm_pawsh {
            return LinuxInstallKind::Rpm;
        }
        if probe.has_dpkg_tool {
            return LinuxInstallKind::Deb;
        }
        if probe.has_rpm_tool {
            return LinuxInstallKind::Rpm;
        }
        return LinuxInstallKind::Deb;
    }

    LinuxInstallKind::Tarball(probe.exe_path.clone())
}

/// Returns `true` only when system package database probing (`dpkg`/`rpm`/`pacman`) is needed.
///
/// Skips synchronous package-DB lookups (including `rpm -q pawsh`) for Flatpak, Nix, AppImage,
/// and user-writable standalone tarball installations.
#[must_use]
pub fn should_probe_linux_package_databases(
    exe_path: &Path,
    appimage_env: Option<&str>,
    flatpak_id_env: Option<&str>,
    flatpak_info_exists: bool,
    exe_dir_writable: bool,
) -> bool {
    if flatpak_info_exists || flatpak_id_env.is_some_and(|v| !v.trim().is_empty()) {
        return false;
    }
    let normalized = exe_path.to_string_lossy().replace('\\', "/");
    if is_nix_managed_path(&normalized) {
        return false;
    }
    if appimage_env.and_then(validate_appimage_env_path).is_some() {
        return false;
    }
    is_system_managed_linux_path(&normalized) || !exe_dir_writable
}

/// Probes the live OS environment on Linux to determine the active [`LinuxInstallKind`].
#[must_use]
pub fn detect_current_linux_install_kind(exe_path: &Path) -> LinuxInstallKind {
    let parent = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let exe_dir_writable = is_directory_writable(parent);
    let appimage_env = std::env::var("APPIMAGE").ok();
    let flatpak_id_env = std::env::var("FLATPAK_ID").ok();
    let flatpak_info_exists = Path::new("/.flatpak-info").is_file();

    let (has_pacman_pawsh, has_dpkg_pawsh, has_rpm_pawsh, has_dpkg_tool, has_rpm_tool) =
        if should_probe_linux_package_databases(
            exe_path,
            appimage_env.as_deref(),
            flatpak_id_env.as_deref(),
            flatpak_info_exists,
            exe_dir_writable,
        ) {
            probe_linux_package_databases()
        } else {
            (false, false, false, false, false)
        };

    detect_linux_install_kind_from_env(&LinuxInstallProbe {
        exe_path: exe_path.to_path_buf(),
        appimage_env,
        flatpak_id_env,
        flatpak_info_exists,
        exe_dir_writable,
        has_pacman_pawsh,
        has_dpkg_pawsh,
        has_rpm_pawsh,
        has_dpkg_tool,
        has_rpm_tool,
    })
}

fn probe_linux_package_databases() -> (bool, bool, bool, bool, bool) {
    #[cfg(target_os = "linux")]
    {
        let has_pacman_pawsh = std::fs::read_dir("/var/lib/pacman/local")
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                s.starts_with("pawsh-") || s.starts_with("pawsh-bin-")
            });
        let has_dpkg_pawsh = Path::new("/var/lib/dpkg/info/pawsh.list").is_file();
        let has_rpm_pawsh = Path::new("/var/lib/rpm").is_dir()
            && std::process::Command::new("rpm")
                .args(["-q", "pawsh"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        let has_dpkg_tool = Path::new("/usr/bin/dpkg").exists() || Path::new("/bin/dpkg").exists();
        let has_rpm_tool = Path::new("/usr/bin/rpm").exists()
            || Path::new("/bin/rpm").exists()
            || Path::new("/usr/bin/dnf").exists();
        (
            has_pacman_pawsh,
            has_dpkg_pawsh,
            has_rpm_pawsh,
            has_dpkg_tool,
            has_rpm_tool,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        (false, false, false, false, false)
    }
}

fn is_nix_managed_path(normalized: &str) -> bool {
    normalized.starts_with("/nix/store/")
        || normalized.starts_with("/etc/profiles/per-user/")
        || normalized.contains("/.nix-profile/")
        || normalized.contains("/nix/var/nix/profiles/")
}

fn is_system_managed_linux_path(normalized: &str) -> bool {
    normalized.starts_with("/usr/bin/")
        || normalized.starts_with("/bin/")
        || normalized.starts_with("/usr/local/bin/")
        || normalized.starts_with("/opt/")
        || normalized.starts_with("/app/bin/")
}

/// Validates that `APPIMAGE` is a non-empty absolute path free of control chars and `..` traversal.
#[must_use]
pub fn validate_appimage_env_path(raw: &str) -> Option<PathBuf> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if !trimmed.starts_with('/') && !path.is_absolute() {
        return None;
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    Some(path)
}

/// Localized package-manager upgrade guidance shown for externally managed Linux installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageManagerUpdateNotice {
    pub manager_label: String,
    pub message: String,
    pub upgrade_command: String,
}

/// Formats a bilingual (`en` + `zh-CN`) upgrade notice for package-managed Linux [`InstallKind`]s.
///
/// Returns `None` for self-updatable or non-package-managed installation kinds.
#[must_use]
pub fn package_manager_update_notice(
    install_kind: InstallKind,
    locale: Locale,
) -> Option<PackageManagerUpdateNotice> {
    match install_kind {
        InstallKind::LinuxFlatpak => {
            let cmd = format!("flatpak update {FLATPAK_APP_ID}");
            let (label, msg) = match locale {
                Locale::ZhCn => (
                    "Flatpak",
                    format!("当前由 Flatpak 管理 — 请运行 `{cmd}` 更新 Pawsh。"),
                ),
                _ => (
                    "Flatpak",
                    format!("Managed by Flatpak — run `{cmd}` to update Pawsh."),
                ),
            };
            Some(PackageManagerUpdateNotice {
                manager_label: label.to_string(),
                message: msg,
                upgrade_command: cmd,
            })
        }
        InstallKind::LinuxDeb => {
            let cmd = "sudo apt update && sudo apt upgrade pawsh".to_string();
            let (label, msg) = match locale {
                Locale::ZhCn => (
                    "APT (.deb)",
                    format!("当前由 APT 包管理器管理 — 请运行 `{cmd}` 更新 Pawsh。"),
                ),
                _ => (
                    "APT (.deb)",
                    format!("Managed by APT — run `{cmd}` to update Pawsh."),
                ),
            };
            Some(PackageManagerUpdateNotice {
                manager_label: label.to_string(),
                message: msg,
                upgrade_command: cmd,
            })
        }
        InstallKind::LinuxRpm => {
            let cmd = "sudo dnf upgrade pawsh".to_string();
            let (label, msg) = match locale {
                Locale::ZhCn => (
                    "DNF / RPM",
                    format!("当前由 DNF/RPM 包管理器管理 — 请运行 `{cmd}` 更新 Pawsh。"),
                ),
                _ => (
                    "DNF / RPM",
                    format!("Managed by DNF/RPM — run `{cmd}` to update Pawsh."),
                ),
            };
            Some(PackageManagerUpdateNotice {
                manager_label: label.to_string(),
                message: msg,
                upgrade_command: cmd,
            })
        }
        InstallKind::LinuxAur => {
            let cmd = "paru -Syu pawsh-bin".to_string();
            let (label, msg) = match locale {
                Locale::ZhCn => (
                    "AUR / pacman",
                    format!("当前由 Arch AUR 管理 — 请运行 `{cmd}` 更新 Pawsh。"),
                ),
                _ => (
                    "AUR / pacman",
                    format!("Managed by Arch AUR — run `{cmd}` to update Pawsh."),
                ),
            };
            Some(PackageManagerUpdateNotice {
                manager_label: label.to_string(),
                message: msg,
                upgrade_command: cmd,
            })
        }
        InstallKind::LinuxNix => {
            let cmd = "nix flake update && nix profile upgrade pawsh".to_string();
            let (label, msg) = match locale {
                Locale::ZhCn => (
                    "Nix",
                    format!("当前由 Nix 管理 — 请运行 `{cmd}`（或重新构建 Nix Flake）更新 Pawsh。"),
                ),
                _ => (
                    "Nix",
                    format!(
                        "Managed by Nix — run `{cmd}` (or rebuild your flake) to update Pawsh."
                    ),
                ),
            };
            Some(PackageManagerUpdateNotice {
                manager_label: label.to_string(),
                message: msg,
                upgrade_command: cmd,
            })
        }
        _ => None,
    }
}

/// Validates that `path` starts with the 4-byte Linux ELF magic header (`\x7fELF`).
pub fn verify_elf_magic(path: &Path) -> Result<(), UpdateError> {
    let mut f = std::fs::File::open(path).map_err(|err| UpdateError::Io(err.to_string()))?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|_| {
        UpdateError::Install(format!(
            "staged Linux update {} is truncated or unreadable",
            path.display()
        ))
    })?;
    if &magic != b"\x7fELF" {
        return Err(UpdateError::Install(format!(
            "staged Linux binary {} is missing ELF header",
            path.display()
        )));
    }
    Ok(())
}

/// Parameters describing an atomic Linux self-update swap (AppImage or standalone tarball).
pub struct LinuxSwapPlan<'a> {
    pub downloaded_asset: &'a Path,
    pub target_executable: &'a Path,
    pub updates_dir: &'a Path,
    pub previous_version: &'a str,
    pub target_version: &'a str,
    pub now_utc: u64,
}

/// Atomically stages, backs up, writes the health-check sentinel, and replaces an AppImage file.
pub fn stage_and_swap_appimage(
    plan: &LinuxSwapPlan<'_>,
) -> Result<PendingUpdateSentinel, UpdateError> {
    verify_elf_magic(plan.downloaded_asset)?;
    let target_dir = plan
        .target_executable
        .parent()
        .ok_or_else(|| UpdateError::Install("AppImage path has no parent directory".into()))?;
    if !is_directory_writable(target_dir) {
        return Err(UpdateError::Install(format!(
            "AppImage directory {} is not writable",
            target_dir.display()
        )));
    }

    let base_name = plan.target_executable.file_name().map_or_else(
        || "Pawsh.AppImage".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let staged_sibling = target_dir.join(format!("{base_name}.pawsh-new.{}", std::process::id()));
    let _ = std::fs::remove_file(&staged_sibling);

    std::fs::copy(plan.downloaded_asset, &staged_sibling).map_err(|err| {
        UpdateError::Io(format!(
            "failed to stage new AppImage next to target: {err}"
        ))
    })?;
    set_executable_permissions(&staged_sibling)?;
    if let Ok(f) = std::fs::OpenOptions::new()
        .write(true)
        .open(&staged_sibling)
    {
        let _ = f.sync_all();
    }

    finalize_atomic_linux_swap(plan, &staged_sibling)
}

/// Safely extracts `bin/pawsh` from a verified `.tar.gz`, backs up the installed binary, writes
/// the health-check sentinel, and atomically swaps the new binary into place.
pub fn stage_and_swap_tarball(
    plan: &LinuxSwapPlan<'_>,
) -> Result<PendingUpdateSentinel, UpdateError> {
    let target_dir = plan
        .target_executable
        .parent()
        .ok_or_else(|| UpdateError::Install("target binary path has no parent directory".into()))?;
    if !is_directory_writable(target_dir) {
        return Err(UpdateError::Install(format!(
            "install directory {} is not writable",
            target_dir.display()
        )));
    }

    let base_name = plan
        .target_executable
        .file_name()
        .map_or_else(|| "pawsh".to_string(), |n| n.to_string_lossy().into_owned());
    let staged_sibling = target_dir.join(format!("{base_name}.pawsh-new.{}", std::process::id()));
    let _ = std::fs::remove_file(&staged_sibling);

    if let Err(err) = extract_binary_from_tar_gz(plan.downloaded_asset, &staged_sibling) {
        let _ = std::fs::remove_file(&staged_sibling);
        return Err(err);
    }
    set_executable_permissions(&staged_sibling)?;

    finalize_atomic_linux_swap(plan, &staged_sibling)
}

fn finalize_atomic_linux_swap(
    plan: &LinuxSwapPlan<'_>,
    staged_sibling: &Path,
) -> Result<PendingUpdateSentinel, UpdateError> {
    let (backup_path, is_dir) = backup_install_artifact(
        plan.target_executable,
        plan.updates_dir,
        plan.previous_version,
    )?;
    let sentinel = PendingUpdateSentinel::new(
        plan.previous_version,
        plan.target_version,
        backup_path,
        plan.target_executable.to_path_buf(),
        is_dir,
        plan.now_utc,
    );
    if let Err(err) = write_pending_update_sentinel(plan.updates_dir, &sentinel) {
        let _ = std::fs::remove_file(staged_sibling);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(staged_sibling, plan.target_executable) {
        let _ = std::fs::remove_file(staged_sibling);
        let _ = std::fs::remove_file(pending_update_path(plan.updates_dir));
        return Err(UpdateError::Install(format!(
            "failed to atomically replace {}: {err}",
            plan.target_executable.display()
        )));
    }

    Ok(sentinel)
}

fn set_executable_permissions(path: &Path) -> Result<(), UpdateError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|err| UpdateError::Io(format!("chmod +x failed: {err}")))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path)
            .map_err(|err| UpdateError::Io(format!("staged executable missing: {err}")))?;
    }
    Ok(())
}

/// Returns `Some(staging_dir)` only when `downloaded_path`'s parent is a strict, traversal-free
/// version subdirectory inside `<updates_dir>/staging/` so cleanup can never delete `updates_dir`,
/// `staging/`, `pending-update.json`, or `rollback-backup/`.
#[must_use]
pub fn safe_linux_staging_dir(downloaded_path: &Path, updates_dir: &Path) -> Option<PathBuf> {
    let parent = downloaded_path.parent()?;
    if parent
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let staging_root = updates_dir.join("staging");
    if parent == staging_root || !parent.starts_with(&staging_root) {
        return None;
    }
    Some(parent.to_path_buf())
}

/// Static POSIX `/bin/sh` helper script used by [`spawn_linux_relaunch_helper`].
///
/// Checks both `! kill -0 "$child"` and Linux `/proc/$child/status` zombie state (`State: Z`)
/// because shells such as Debian/Ubuntu `dash` leave exited background children as zombies until
/// `wait`, for which `kill -0` still returns `0`.
pub const LINUX_RELAUNCH_HELPER_SCRIPT: &str = r#"
pid="$1"
target="$2"
backup="$3"
pending="$4"
notice="$5"
staging="$6"
notice_json="$7"
window_secs="$8"

i=0
while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 150 ]; do
  sleep 0.2
  i=$((i + 1))
done

[ -n "$staging" ] && rm -rf "$staging"

"$target" >/dev/null 2>&1 &
child="$!"

elapsed=0
while [ "$elapsed" -lt "$window_secs" ]; do
  if [ ! -f "$pending" ]; then
    exit 0
  fi
  if ! kill -0 "$child" 2>/dev/null || grep -qs '^State:[[:space:]]*Z' "/proc/$child/status"; then
    wait "$child"
    rc=$?
    if [ "$rc" -ne 0 ] && [ -f "$pending" ] && [ -f "$backup" ]; then
      stage="${target}.rollback-stage.$$"
      if cp -p "$backup" "$stage" && chmod 0755 "$stage" && mv -f "$stage" "$target"; then
        rm -f "$pending" "$backup"
        printf '%s\n' "$notice_json" > "${notice}.tmp.$$" && mv -f "${notice}.tmp.$$" "$notice"
        "$target" >/dev/null 2>&1 &
      else
        rm -f "$stage"
      fi
    fi
    exit 0
  fi
  sleep 1
  elapsed=$((elapsed + 1))
done
"#;

/// Spawns a detached POSIX helper script that:
/// 1. Waits for the old Pawsh process (`parent_pid`) to exit cleanly,
/// 2. Launches the newly swapped binary/AppImage,
/// 3. Monitors it for up to `health_window_secs`; if it exits abnormally while
///    `pending-update.json` is still present, automatically restores `backup_path`, writes
///    `rollback-notice.json`, deletes `pending-update.json`, and relaunches the restored version.
///
/// All paths and strings are passed strictly as positional arguments (`$1..$8`) — zero shell
/// interpolation or command injection risk.
#[cfg(target_os = "linux")]
pub fn spawn_linux_relaunch_helper(
    parent_pid: u32,
    sentinel: &PendingUpdateSentinel,
    updates_dir: &Path,
    staging_dir: Option<&Path>,
) -> Result<(), UpdateError> {
    let pending_file = pending_update_path(updates_dir);
    let notice_file = rollback_notice_path(updates_dir);
    let notice_payload = serde_json::to_string(&RollbackNotice::new(
        &sentinel.target_version,
        &sentinel.previous_version,
        RollbackReason::EarlyExit,
        pawsh_core::unix_epoch_secs(),
    ))
    .map_err(|err| UpdateError::Install(format!("failed to serialize rollback notice: {err}")))?;
    let staging_arg =
        staging_dir.map_or_else(std::ffi::OsString::new, |p| p.as_os_str().to_os_string());

    std::process::Command::new("/bin/sh")
        .args(["-c", LINUX_RELAUNCH_HELPER_SCRIPT, "pawsh-linux-updater"])
        .arg(parent_pid.to_string())
        .arg(&sentinel.install_path)
        .arg(&sentinel.backup_path)
        .arg(&pending_file)
        .arg(&notice_file)
        .arg(&staging_arg)
        .arg(&notice_payload)
        .arg(sentinel.clamped_health_window().as_secs().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| {
            UpdateError::Install(format!("failed to spawn Linux relaunch helper: {err}"))
        })?;

    Ok(())
}

/// Applies a prepared Linux AppImage or standalone `.tar.gz` update in-place, returning `None`
/// when `prepared` should fall through to generic manual handling.
#[cfg(target_os = "linux")]
pub fn apply_linux_update(
    prepared: &crate::updater::PreparedUpdate,
    updates_dir: &Path,
    previous_version: &str,
) -> Option<Result<crate::updater::ApplyOutcome, UpdateError>> {
    let format = prepared.asset.format.to_ascii_lowercase();
    match (prepared.install_kind, format.as_str()) {
        (InstallKind::LinuxAppImage, "appimage") => Some(apply_linux_appimage(
            prepared,
            updates_dir,
            previous_version,
        )),
        (InstallKind::LinuxTarball, "tar.gz") => {
            Some(apply_linux_tarball(prepared, updates_dir, previous_version))
        }
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn apply_linux_appimage(
    prepared: &crate::updater::PreparedUpdate,
    updates_dir: &Path,
    previous_version: &str,
) -> Result<crate::updater::ApplyOutcome, UpdateError> {
    let Ok(raw_appimage) = std::env::var("APPIMAGE") else {
        crate::updater::platform::reveal_file_in_manager(&prepared.downloaded_path);
        return Ok(crate::updater::ApplyOutcome::ManualActionRequired {
            message: format!(
                "APPIMAGE path is unavailable. Replace your AppImage manually with {}.",
                prepared.asset.filename
            ),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    };
    let Some(target_appimage) = validate_appimage_env_path(&raw_appimage) else {
        return Err(UpdateError::Install(
            "APPIMAGE environment path failed validation".into(),
        ));
    };
    let target_dir = target_appimage
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid AppImage parent directory".into()))?;
    if !is_directory_writable(target_dir) {
        crate::updater::platform::reveal_file_in_manager(&prepared.downloaded_path);
        return Ok(crate::updater::ApplyOutcome::ManualActionRequired {
            message: format!(
                "No write permission for {}. Replace {} manually.",
                target_dir.display(),
                target_appimage.display()
            ),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    }

    let staging_dir = safe_linux_staging_dir(&prepared.downloaded_path, updates_dir);
    let sentinel = stage_and_swap_appimage(&LinuxSwapPlan {
        downloaded_asset: &prepared.downloaded_path,
        target_executable: &target_appimage,
        updates_dir,
        previous_version,
        target_version: &prepared.release.version,
        now_utc: pawsh_core::unix_epoch_secs(),
    })?;
    if let Err(err) = spawn_linux_relaunch_helper(
        std::process::id(),
        &sentinel,
        updates_dir,
        staging_dir.as_deref(),
    ) {
        let _ = restore_backup_artifact(
            &sentinel.backup_path,
            &sentinel.install_path,
            sentinel.is_directory,
        );
        let _ = std::fs::remove_file(pending_update_path(updates_dir));
        cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
        return Err(err);
    }
    Ok(crate::updater::ApplyOutcome::RestartRequired)
}

#[cfg(target_os = "linux")]
fn apply_linux_tarball(
    prepared: &crate::updater::PreparedUpdate,
    updates_dir: &Path,
    previous_version: &str,
) -> Result<crate::updater::ApplyOutcome, UpdateError> {
    let exe_path = std::env::current_exe().map_err(|err| UpdateError::Install(err.to_string()))?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid executable directory".into()))?;
    if !is_directory_writable(exe_dir) {
        crate::updater::platform::reveal_file_in_manager(&prepared.downloaded_path);
        return Ok(crate::updater::ApplyOutcome::ManualActionRequired {
            message: format!(
                "No write permission for {}. Extract {} manually.",
                exe_dir.display(),
                prepared.asset.filename
            ),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    }

    let staging_dir = safe_linux_staging_dir(&prepared.downloaded_path, updates_dir);
    let sentinel = stage_and_swap_tarball(&LinuxSwapPlan {
        downloaded_asset: &prepared.downloaded_path,
        target_executable: &exe_path,
        updates_dir,
        previous_version,
        target_version: &prepared.release.version,
        now_utc: pawsh_core::unix_epoch_secs(),
    })?;
    if let Err(err) = spawn_linux_relaunch_helper(
        std::process::id(),
        &sentinel,
        updates_dir,
        staging_dir.as_deref(),
    ) {
        let _ = restore_backup_artifact(
            &sentinel.backup_path,
            &sentinel.install_path,
            sentinel.is_directory,
        );
        let _ = std::fs::remove_file(pending_update_path(updates_dir));
        cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
        return Err(err);
    }
    Ok(crate::updater::ApplyOutcome::RestartRequired)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::health::{
        RollbackNotice, RollbackReason, StartupHealthOutcome, evaluate_startup_health,
        has_pending_update_sentinel, load_rollback_notice,
    };
    use flate2::Compression;
    use flate2::write::GzEncoder;

    struct TempGuard(PathBuf);

    impl TempGuard {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "pawsh-linux-upd-{label}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn detects_all_seven_linux_install_kinds_deterministically() {
        // 1. Flatpak (via /.flatpak-info or FLATPAK_ID)
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/app/bin/pawsh"),
                flatpak_info_exists: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Flatpak
        );
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/app/bin/pawsh"),
                flatpak_id_env: Some(FLATPAK_APP_ID.to_string()),
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Flatpak
        );

        // 2. Nix store / Nix profile
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/nix/store/abc123-pawsh-1.10.0/bin/pawsh"),
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Nix
        );
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/home/user/.nix-profile/bin/pawsh"),
                exe_dir_writable: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Nix
        );

        // 3. AppImage
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/tmp/.mount_Pawsh/usr/bin/pawsh"),
                appimage_env: Some("/home/user/Applications/Pawsh.AppImage".to_string()),
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::AppImage(PathBuf::from("/home/user/Applications/Pawsh.AppImage"))
        );

        // 4. Standalone writable tar.gz install
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/home/user/.local/bin/pawsh"),
                exe_dir_writable: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Tarball(PathBuf::from("/home/user/.local/bin/pawsh"))
        );

        // 5. Deb (APT)
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/usr/bin/pawsh"),
                has_dpkg_pawsh: true,
                has_dpkg_tool: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Deb
        );

        // 6. Rpm (DNF/RPM)
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/usr/bin/pawsh"),
                has_rpm_pawsh: true,
                has_rpm_tool: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Rpm
        );

        // 7. Aur (pacman / pawsh-bin)
        assert_eq!(
            detect_linux_install_kind_from_env(&LinuxInstallProbe {
                exe_path: PathBuf::from("/usr/bin/pawsh"),
                has_pacman_pawsh: true,
                ..LinuxInstallProbe::default()
            }),
            LinuxInstallKind::Aur
        );

        // Invalid relative / traversal APPIMAGE env is rejected safely.
        assert!(validate_appimage_env_path("../evil.AppImage").is_none());
        assert!(validate_appimage_env_path("/tmp/../evil.AppImage").is_none());
        assert!(validate_appimage_env_path("/tmp/ok.AppImage\n").is_none());
    }

    #[test]
    fn appimage_atomic_swap_and_rollback_restore_cleanly() {
        let tmp = TempGuard::new("appimage-swap");
        let updates_dir = tmp.0.join("updates");
        let target = tmp.0.join("Pawsh.AppImage");
        let downloaded = tmp.0.join("staging").join("Pawsh-2.0.0.AppImage");
        std::fs::create_dir_all(downloaded.parent().unwrap()).unwrap();
        std::fs::write(&target, b"\x7fELF-appimage-v1.10.0").unwrap();
        std::fs::write(&downloaded, b"\x7fELF-appimage-v2.0.0").unwrap();

        let sentinel = stage_and_swap_appimage(&LinuxSwapPlan {
            downloaded_asset: &downloaded,
            target_executable: &target,
            updates_dir: &updates_dir,
            previous_version: "1.10.0",
            target_version: "2.0.0",
            now_utc: 1_700_000_000,
        })
        .unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"\x7fELF-appimage-v2.0.0");
        assert!(has_pending_update_sentinel(&updates_dir));
        assert!(sentinel.backup_path.is_file());

        // Simulate crash before health check passes -> next launch auto-rolls back to v1.10.0!
        assert!(matches!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_001),
            StartupHealthOutcome::PendingConfirmation { .. }
        ));
        let rolled = evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_005);
        assert!(matches!(
            rolled,
            StartupHealthOutcome::RolledBack {
                notice: RollbackNotice {
                    reason: RollbackReason::StartupCrash,
                    ..
                },
                ..
            }
        ));
        assert_eq!(std::fs::read(&target).unwrap(), b"\x7fELF-appimage-v1.10.0");
        assert!(load_rollback_notice(&updates_dir).is_some());

        // Non-ELF file is rejected without touching target!
        let bad_dl = tmp.0.join("staging").join("bad.AppImage");
        std::fs::write(&bad_dl, b"NOT_AN_ELF").unwrap();
        let _ = stage_and_swap_appimage(&LinuxSwapPlan {
            downloaded_asset: &bad_dl,
            target_executable: &target,
            updates_dir: &updates_dir,
            previous_version: "1.10.0",
            target_version: "2.0.1",
            now_utc: 1_700_000_020,
        })
        .unwrap_err();
        assert_eq!(std::fs::read(&target).unwrap(), b"\x7fELF-appimage-v1.10.0");
    }

    #[test]
    fn tarball_atomic_swap_extracts_elf_backs_up_and_swaps() {
        let tmp = TempGuard::new("tarball-swap");
        let updates_dir = tmp.0.join("updates");
        let target = tmp.0.join("local-bin").join("pawsh");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, b"\x7fELF-tarball-v1.10.0").unwrap();

        let tgz = tmp.0.join("Pawsh-2.0.0-linux-x86_64.tar.gz");
        {
            let file = std::fs::File::create(&tgz).unwrap();
            let enc = GzEncoder::new(file, Compression::default());
            let mut tb = tar::Builder::new(enc);
            let payload = b"\x7fELF-tarball-v2.0.0-binary";
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(payload.len() as u64);
            hdr.set_mode(0o755);
            hdr.set_cksum();
            tb.append_data(&mut hdr, "pawsh-2.0.0-linux-x86_64/bin/pawsh", &payload[..])
                .unwrap();
            tb.into_inner().unwrap().finish().unwrap();
        }

        let sentinel = stage_and_swap_tarball(&LinuxSwapPlan {
            downloaded_asset: &tgz,
            target_executable: &target,
            updates_dir: &updates_dir,
            previous_version: "1.10.0",
            target_version: "2.0.0",
            now_utc: 1_700_000_000,
        })
        .unwrap();

        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"\x7fELF-tarball-v2.0.0-binary"
        );
        assert_eq!(
            std::fs::read(&sentinel.backup_path).unwrap(),
            b"\x7fELF-tarball-v1.10.0"
        );
        assert!(has_pending_update_sentinel(&updates_dir));
    }

    #[test]
    fn package_manager_notices_are_bilingual_for_all_five_linux_managers() {
        for (kind, expected_cmd) in [
            (
                InstallKind::LinuxFlatpak,
                "flatpak update io.github.pawsh.Pawsh",
            ),
            (
                InstallKind::LinuxDeb,
                "sudo apt update && sudo apt upgrade pawsh",
            ),
            (InstallKind::LinuxRpm, "sudo dnf upgrade pawsh"),
            (InstallKind::LinuxAur, "paru -Syu pawsh-bin"),
            (
                InstallKind::LinuxNix,
                "nix flake update && nix profile upgrade pawsh",
            ),
        ] {
            let en = package_manager_update_notice(kind, Locale::En)
                .expect("English package-manager notice required");
            let zh = package_manager_update_notice(kind, Locale::ZhCn)
                .expect("Chinese package-manager notice required");
            assert_eq!(en.upgrade_command, expected_cmd);
            assert_eq!(zh.upgrade_command, expected_cmd);
            assert!(en.message.contains(expected_cmd));
            assert!(zh.message.contains(expected_cmd));
            assert_ne!(en.message, zh.message);
        }

        assert!(package_manager_update_notice(InstallKind::LinuxAppImage, Locale::En).is_none());
        assert!(package_manager_update_notice(InstallKind::LinuxTarball, Locale::En).is_none());
        assert!(package_manager_update_notice(InstallKind::MacOsAppBundle, Locale::En).is_none());
    }

    #[test]
    fn skips_package_db_probing_for_non_system_installs_and_guards_relaunch_helper() {
        // Flatpak, Nix, AppImage, and user-writable Tarball must never run `rpm -q pawsh`.
        assert!(!should_probe_linux_package_databases(
            Path::new("/app/bin/pawsh"),
            None,
            Some(FLATPAK_APP_ID),
            true,
            false
        ));
        assert!(!should_probe_linux_package_databases(
            Path::new("/nix/store/abc-pawsh/bin/pawsh"),
            None,
            None,
            false,
            false
        ));
        assert!(!should_probe_linux_package_databases(
            Path::new("/tmp/.mount_pawsh/usr/bin/pawsh"),
            Some("/home/user/Applications/Pawsh.AppImage"),
            None,
            false,
            false
        ));
        assert!(!should_probe_linux_package_databases(
            Path::new("/home/user/.local/bin/pawsh"),
            None,
            None,
            false,
            true
        ));
        // System-managed or read-only non-special paths DO probe package databases.
        assert!(should_probe_linux_package_databases(
            Path::new("/usr/bin/pawsh"),
            None,
            None,
            false,
            false
        ));
        assert!(should_probe_linux_package_databases(
            Path::new("/srv/shared/pawsh"),
            None,
            None,
            false,
            false
        ));

        // Staging dir guard only allows strict subdirectories inside updates_dir.
        let updates_dir = Path::new("/home/user/.config/pawsh/updates");
        assert_eq!(
            safe_linux_staging_dir(
                Path::new("/home/user/.config/pawsh/updates/staging/v2.0.0/Pawsh.AppImage"),
                updates_dir
            ),
            Some(PathBuf::from(
                "/home/user/.config/pawsh/updates/staging/v2.0.0"
            ))
        );
        assert_eq!(
            safe_linux_staging_dir(
                Path::new("/home/user/.config/pawsh/updates/Pawsh.AppImage"),
                updates_dir
            ),
            None
        );
        assert_eq!(
            safe_linux_staging_dir(
                Path::new("/home/user/.config/pawsh/updates/staging/Pawsh.AppImage"),
                updates_dir
            ),
            None
        );
        assert_eq!(
            safe_linux_staging_dir(
                Path::new("/home/user/.config/pawsh/updates/rollback-backup/v1.0.0/Pawsh.AppImage"),
                updates_dir
            ),
            None
        );
        assert_eq!(
            safe_linux_staging_dir(Path::new("/tmp/other/Pawsh.AppImage"), updates_dir),
            None
        );
        assert_eq!(
            safe_linux_staging_dir(
                Path::new("/home/user/.config/pawsh/updates/staging/../Pawsh.AppImage"),
                updates_dir
            ),
            None
        );

        // Relaunch helper script guards dash zombie children and non-empty staging cleanup.
        assert!(
            LINUX_RELAUNCH_HELPER_SCRIPT
                .contains(r#"grep -qs '^State:[[:space:]]*Z' "/proc/$child/status""#)
        );
        assert!(LINUX_RELAUNCH_HELPER_SCRIPT.contains(r#"[ -n "$staging" ] && rm -rf "$staging""#));
    }
}
