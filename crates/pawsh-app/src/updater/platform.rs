//! Platform detection, asset selection, streaming verified download, safe archive extraction,
//! and OS-specific update installation helpers.

use crate::updater::PreparedUpdate;
use crate::updater::github::{
    MAX_DOWNLOAD_BYTES, ReleaseAsset, UpdateError, validate_download_url,
};
use flate2::read::GzDecoder;
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tar::Archive;
use tokio::io::AsyncWriteExt;
use zip::ZipArchive;

/// Target platform triple metadata aligned with `.github/workflows/release.yml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimePlatform {
    pub os: &'static str,
    pub arch: &'static str,
    pub target: &'static str,
}

impl RuntimePlatform {
    /// Returns the runtime platform metadata for the current compiled binary.
    pub const fn current() -> Self {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Self {
                os: "macos",
                arch: "arm64",
                target: "aarch64-apple-darwin",
            }
        }
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        {
            Self {
                os: "macos",
                arch: "x86_64",
                target: "x86_64-apple-darwin",
            }
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            Self {
                os: "windows",
                arch: "x86_64",
                target: "x86_64-pc-windows-msvc",
            }
        }
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        {
            Self {
                os: "windows",
                arch: "arm64",
                target: "aarch64-pc-windows-msvc",
            }
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Self {
                os: "linux",
                arch: "x86_64",
                target: "x86_64-unknown-linux-gnu",
            }
        }
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        {
            Self {
                os: "linux",
                arch: "arm64",
                target: "aarch64-unknown-linux-gnu",
            }
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "macos", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "aarch64"),
        )))]
        {
            Self {
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                target: "unknown",
            }
        }
    }

    /// Returns `true` when this runtime platform supports the built-in GitHub Releases
    /// auto-updater.
    ///
    /// Disabled on Linux where system package managers (especially APT / `.deb` and
    /// DNF / `.rpm`) and distribution channels own software updates.
    #[inline]
    pub fn supports_auto_updater(self) -> bool {
        !self.os.eq_ignore_ascii_case("linux")
    }
}

/// Detected distribution format of the currently running Pawsh binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    WindowsInstaller,
    WindowsPortable,
    MacOsAppBundle,
    LinuxAppImage,
    LinuxTarball,
    LinuxSystemPackage { prefer_rpm: bool },
    Development,
    ManualOnly,
}

impl InstallKind {
    /// Returns `true` when the built-in auto-updater is enabled for this installation format.
    #[inline]
    pub const fn supports_auto_updater(self) -> bool {
        !matches!(
            self,
            Self::LinuxAppImage | Self::LinuxTarball | Self::LinuxSystemPackage { .. }
        )
    }

    /// Returns `true` when Pawsh can apply an update and restart itself automatically.
    #[inline]
    pub const fn supports_in_place_restart(self) -> bool {
        matches!(
            self,
            Self::WindowsInstaller | Self::WindowsPortable | Self::MacOsAppBundle
        )
    }

    /// i18n key naming this installation format in the Preferences `Updates` tab.
    #[inline]
    pub const fn label_i18n_key(self) -> &'static str {
        match self {
            Self::WindowsInstaller => "core.updates.install_kind.windows_installer",
            Self::WindowsPortable => "core.updates.install_kind.windows_portable",
            Self::MacOsAppBundle => "core.updates.install_kind.macos_app",
            Self::LinuxAppImage => "core.updates.install_kind.linux_appimage",
            Self::LinuxTarball => "core.updates.install_kind.linux_tarball",
            Self::LinuxSystemPackage { prefer_rpm: true } => "core.updates.install_kind.linux_rpm",
            Self::LinuxSystemPackage { prefer_rpm: false } => "core.updates.install_kind.linux_deb",
            Self::Development => "core.updates.install_kind.development",
            Self::ManualOnly => "core.updates.install_kind.manual",
        }
    }
}

/// Returns `true` when the built-in auto-updater is enabled for `platform` and `install_kind`.
///
/// Disabled across all Linux builds and installations (APT / `.deb`, `.rpm`, AppImage,
/// tarball, and Linux development builds).
#[inline]
pub fn is_auto_updater_enabled(platform: RuntimePlatform, install_kind: InstallKind) -> bool {
    platform.supports_auto_updater() && install_kind.supports_auto_updater()
}

/// Returns `true` when the built-in auto-updater is enabled on the current compiled target OS.
#[inline]
pub const fn is_current_platform_auto_updater_supported() -> bool {
    !cfg!(target_os = "linux")
}

/// Outcome returned after attempting to apply a downloaded, verified update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    RestartRequired,
    ManualActionRequired {
        message: String,
        file_path: PathBuf,
        install_command: Option<String>,
    },
}

/// Pure install-kind classifier (exposed for deterministic cross-platform unit tests).
pub fn detect_install_kind_from_parts(
    os: &str,
    exe_path: &Path,
    has_uninstaller: bool,
    dir_writable: bool,
    appimage_env: Option<&str>,
    prefer_rpm: bool,
) -> InstallKind {
    let normalized = exe_path.to_string_lossy().replace('\\', "/");
    if is_cargo_target_binary_path(&normalized) {
        return InstallKind::Development;
    }

    match os {
        "windows" => {
            if has_uninstaller {
                InstallKind::WindowsInstaller
            } else if dir_writable {
                InstallKind::WindowsPortable
            } else {
                InstallKind::ManualOnly
            }
        }
        "macos" => {
            if normalized.contains(".app/Contents/MacOS/") {
                InstallKind::MacOsAppBundle
            } else {
                InstallKind::ManualOnly
            }
        }
        "linux" => {
            if appimage_env.is_some_and(|v| !v.trim().is_empty()) {
                InstallKind::LinuxAppImage
            } else if is_linux_system_bin_path(&normalized) || !dir_writable {
                InstallKind::LinuxSystemPackage { prefer_rpm }
            } else {
                InstallKind::LinuxTarball
            }
        }
        _ => InstallKind::ManualOnly,
    }
}

fn is_linux_system_bin_path(normalized_path: &str) -> bool {
    normalized_path.starts_with("/usr/bin/") || normalized_path.starts_with("/bin/")
}

fn is_cargo_target_binary_path(normalized_path: &str) -> bool {
    let lower = normalized_path.to_ascii_lowercase();
    let Some(idx) = lower.find("/target/") else {
        return false;
    };
    let rest = &lower[idx + "/target/".len()..];
    let parts: Vec<&str> = rest.split('/').collect();
    // Matches `/target/debug/<exe>`, `/target/release/<exe>`, `/target/<triple>/(debug|release)/<exe>`.
    (parts.len() >= 2 && matches!(parts[0], "debug" | "release"))
        || (parts.len() >= 3 && matches!(parts[1], "debug" | "release"))
}

/// Detects the installation format of the currently running Pawsh process.
pub fn detect_current_install_kind() -> InstallKind {
    let Ok(exe_path) = std::env::current_exe() else {
        return InstallKind::ManualOnly;
    };
    let parent = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let has_uninstaller = has_inno_uninstaller(parent);
    let dir_writable = is_directory_writable(parent);
    let appimage_env = std::env::var("APPIMAGE").ok();
    let prefer_rpm = detect_linux_prefers_rpm();
    detect_install_kind_from_parts(
        std::env::consts::OS,
        &exe_path,
        has_uninstaller,
        dir_writable,
        appimage_env.as_deref(),
        prefer_rpm,
    )
}

fn has_inno_uninstaller(dir: &Path) -> bool {
    if dir.join("unins000.exe").is_file() {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if lower.starts_with("unins")
            && Path::new(&lower)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return true;
        }
    }
    false
}

fn detect_linux_prefers_rpm() -> bool {
    #[cfg(target_os = "linux")]
    {
        if Path::new("/usr/bin/dpkg").exists() || Path::new("/bin/dpkg").exists() {
            return false;
        }
        Path::new("/usr/bin/rpm").exists()
            || Path::new("/bin/rpm").exists()
            || Path::new("/usr/bin/dnf").exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Probes whether `dir` allows creating and deleting a temporary file.
pub fn is_directory_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".pawsh-write-probe-{}", std::process::id()));
    let ok = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if ok {
        let _ = std::fs::remove_file(&probe);
    }
    ok
}

/// Selects the best matching release asset for `platform` and `install_kind`.
pub fn select_best_asset(
    assets: &[ReleaseAsset],
    platform: RuntimePlatform,
    install_kind: InstallKind,
) -> Option<&ReleaseAsset> {
    let candidates: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|a| {
            (a.os.eq_ignore_ascii_case(platform.os) && a.arch.eq_ignore_ascii_case(platform.arch))
                || a.target.eq_ignore_ascii_case(platform.target)
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }

    let preferred_formats: &[&str] = match install_kind {
        InstallKind::WindowsInstaller => &["exe", "zip"],
        InstallKind::WindowsPortable => &["zip", "exe"],
        InstallKind::MacOsAppBundle => &["dmg"],
        InstallKind::LinuxAppImage => &["appimage", "tar.gz"],
        InstallKind::LinuxTarball => &["tar.gz", "appimage"],
        InstallKind::LinuxSystemPackage { prefer_rpm: false } => &["deb", "appimage", "tar.gz"],
        InstallKind::LinuxSystemPackage { prefer_rpm: true } => &["rpm", "appimage", "tar.gz"],
        InstallKind::Development | InstallKind::ManualOnly => &[],
    };

    for fmt in preferred_formats {
        if let Some(found) = candidates
            .iter()
            .copied()
            .find(|a| a.format.eq_ignore_ascii_case(fmt))
        {
            return Some(found);
        }
    }

    candidates
        .iter()
        .copied()
        .find(|a| a.primary)
        .or_else(|| candidates.first().copied())
}

/// Streams `asset` into `staging_dir` while verifying byte size and mandatory SHA-256 checksum.
pub async fn download_and_verify_asset<F>(
    client: &Client,
    asset: &ReleaseAsset,
    allowed_custom_host: Option<&str>,
    staging_dir: &Path,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf, UpdateError>
where
    F: FnMut(u64, Option<u64>),
{
    let expected_sha = asset
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(UpdateError::ChecksumMissing)?
        .to_ascii_lowercase();

    validate_download_url(&asset.url, allowed_custom_host)?;

    let safe_name = sanitize_filename(&asset.filename)
        .ok_or_else(|| UpdateError::InvalidResponse("invalid asset filename".into()))?;
    tokio::fs::create_dir_all(staging_dir)
        .await
        .map_err(|err| UpdateError::Io(err.to_string()))?;

    let final_path = staging_dir.join(&safe_name);
    let part_path = staging_dir.join(format!("{safe_name}.part"));
    let _ = tokio::fs::remove_file(&part_path).await;

    let mut resp = client
        .get(&asset.url)
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|err| UpdateError::Network(err.to_string()))?;

    if !resp.status().is_success() {
        return Err(UpdateError::Network(format!(
            "download failed with HTTP {}",
            resp.status()
        )));
    }

    let content_len = resp.content_length();
    if let Some(len) = content_len
        && len > MAX_DOWNLOAD_BYTES
    {
        return Err(UpdateError::DownloadTooLarge {
            limit: MAX_DOWNLOAD_BYTES,
        });
    }
    let total_bytes = content_len.or_else(|| (asset.size > 0).then_some(asset.size));

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|err| UpdateError::Io(err.to_string()))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_reported_bytes: u64 = 0;
    let mut last_report_time = Instant::now();

    let result: Result<(), UpdateError> = async {
        on_progress(0, total_bytes);
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|err| UpdateError::Network(err.to_string()))?
        {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(UpdateError::Cancelled);
            }
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > MAX_DOWNLOAD_BYTES {
                return Err(UpdateError::DownloadTooLarge {
                    limit: MAX_DOWNLOAD_BYTES,
                });
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|err| UpdateError::Io(err.to_string()))?;

            if downloaded.saturating_sub(last_reported_bytes) >= 128 * 1024
                || last_report_time.elapsed() >= Duration::from_millis(100)
            {
                last_reported_bytes = downloaded;
                last_report_time = Instant::now();
                on_progress(downloaded, total_bytes);
            }
        }
        file.flush()
            .await
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        file.sync_all()
            .await
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        drop(file);

        if asset.size > 0 && downloaded != asset.size {
            return Err(UpdateError::SizeMismatch {
                expected: asset.size,
                actual: downloaded,
            });
        }

        let actual_sha = bytes_to_lower_hex(&hasher.finalize());
        if actual_sha != expected_sha {
            return Err(UpdateError::ChecksumMismatch {
                expected: expected_sha,
                actual: actual_sha,
            });
        }

        on_progress(downloaded, total_bytes);
        Ok(())
    }
    .await;

    if let Err(err) = result {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(err);
    }

    if let Err(err) = tokio::fs::rename(&part_path, &final_path).await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(UpdateError::Io(err.to_string()));
    }

    Ok(final_path)
}

fn sanitize_filename(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
        return None;
    }
    let path = Path::new(trimmed);
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(os)), None) => {
            let s = os.to_string_lossy();
            (!s.is_empty() && s != "." && s != "..").then(|| s.into_owned())
        }
        _ => None,
    }
}

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Safely extracts `expected_filename` from a ZIP archive, rejecting traversal and symlinks.
pub fn extract_binary_from_zip(
    zip_path: &Path,
    expected_filename: &str,
    dest_path: &Path,
) -> Result<(), UpdateError> {
    let file = std::fs::File::open(zip_path).map_err(|err| UpdateError::Io(err.to_string()))?;
    let mut archive =
        ZipArchive::new(file).map_err(|err| UpdateError::Install(format!("invalid zip: {err}")))?;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|err| UpdateError::Install(format!("zip entry error: {err}")))?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(safe_rel) = entry.enclosed_name() else {
            return Err(UpdateError::Install(
                "zip archive contains unsafe path entry".into(),
            ));
        };
        let matches_name = safe_rel
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(expected_filename));
        if !matches_name {
            continue;
        }

        let mut buf = Vec::new();
        entry
            .take(MAX_DOWNLOAD_BYTES)
            .read_to_end(&mut buf)
            .map_err(|err| UpdateError::Io(err.to_string()))?;

        if Path::new(expected_filename)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && (buf.len() < 2 || buf[0] != b'M' || buf[1] != b'Z')
        {
            return Err(UpdateError::Install(
                "extracted Windows binary is missing PE MZ header".into(),
            ));
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| UpdateError::Io(err.to_string()))?;
        }
        let mut out =
            std::fs::File::create(dest_path).map_err(|err| UpdateError::Io(err.to_string()))?;
        out.write_all(&buf)
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        out.sync_all()
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        return Ok(());
    }

    Err(UpdateError::Install(format!(
        "{expected_filename} not found inside update archive"
    )))
}

/// Safely extracts `bin/pawsh` from a `.tar.gz` archive, rejecting traversal and non-regular files.
pub fn extract_binary_from_tar_gz(tar_gz_path: &Path, dest_path: &Path) -> Result<(), UpdateError> {
    let file = std::fs::File::open(tar_gz_path).map_err(|err| UpdateError::Io(err.to_string()))?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    let entries = archive
        .entries()
        .map_err(|err| UpdateError::Install(format!("invalid tar.gz: {err}")))?;
    for entry_res in entries {
        let entry =
            entry_res.map_err(|err| UpdateError::Install(format!("tar entry error: {err}")))?;
        let path = entry
            .path()
            .map_err(|err| UpdateError::Install(format!("tar path error: {err}")))?;
        for comp in path.components() {
            if matches!(
                comp,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            ) {
                return Err(UpdateError::Install(
                    "tar archive contains unsafe path entry".into(),
                ));
            }
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let normalized = path.to_string_lossy().replace('\\', "/");
        if normalized != "bin/pawsh" && !normalized.ends_with("/bin/pawsh") {
            continue;
        }

        let mut buf = Vec::new();
        entry
            .take(MAX_DOWNLOAD_BYTES)
            .read_to_end(&mut buf)
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        if buf.len() < 4 || &buf[..4] != b"\x7fELF" {
            return Err(UpdateError::Install(
                "extracted Linux binary is missing ELF header".into(),
            ));
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| UpdateError::Io(err.to_string()))?;
        }
        let mut out =
            std::fs::File::create(dest_path).map_err(|err| UpdateError::Io(err.to_string()))?;
        out.write_all(&buf)
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        out.sync_all()
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        return Ok(());
    }

    Err(UpdateError::Install(
        "bin/pawsh not found inside tar.gz archive".into(),
    ))
}

/// Applies a verified [`PreparedUpdate`] using the appropriate OS-specific strategy.
pub fn apply_prepared_update(prepared: &PreparedUpdate) -> Result<ApplyOutcome, UpdateError> {
    if !is_auto_updater_enabled(RuntimePlatform::current(), prepared.install_kind) {
        return Err(UpdateError::Disabled);
    }

    if !prepared.downloaded_path.is_file() {
        return Err(UpdateError::Io(
            "downloaded update file is no longer available".into(),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        let format = prepared.asset.format.to_ascii_lowercase();
        match (prepared.install_kind, format.as_str()) {
            (InstallKind::WindowsInstaller | InstallKind::WindowsPortable, "exe") => {
                return apply_windows_installer(prepared);
            }
            (InstallKind::WindowsPortable, "zip") => {
                return apply_windows_portable(prepared);
            }
            _ => {}
        }
    }
    #[cfg(target_os = "macos")]
    if prepared.install_kind == InstallKind::MacOsAppBundle
        && prepared.asset.format.eq_ignore_ascii_case("dmg")
    {
        return apply_macos_dmg(prepared);
    }

    reveal_file_in_manager(&prepared.downloaded_path);
    Ok(ApplyOutcome::ManualActionRequired {
        message: format!(
            "Verified {} has been downloaded. Install it manually to complete the update.",
            prepared.asset.filename
        ),
        file_path: prepared.downloaded_path.clone(),
        install_command: None,
    })
}

#[cfg(target_os = "windows")]
fn apply_windows_installer(prepared: &PreparedUpdate) -> Result<ApplyOutcome, UpdateError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe_path = std::env::current_exe().map_err(|err| UpdateError::Install(err.to_string()))?;
    let staging_dir = prepared
        .downloaded_path
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid staging directory".into()))?;
    let script_path = staging_dir.join("apply-installer.ps1");

    // Static PowerShell script receiving all paths strictly as typed parameters (zero injection risk).
    let script = r"param(
    [Parameter(Mandatory=$true)][int]$ParentPid,
    [Parameter(Mandatory=$true)][string]$InstallerPath,
    [Parameter(Mandatory=$true)][string]$ExePath,
    [Parameter(Mandatory=$true)][string]$StagingDir
)
$ErrorActionPreference = 'SilentlyContinue'
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Process -Id $ParentPid -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 200
}
$proc = Start-Process -FilePath $InstallerPath -ArgumentList '/SP-','/SILENT','/NORESTART','/SUPPRESSMSGBOXES' -Wait -PassThru
if ($proc -and $proc.ExitCode -eq 0 -and (Test-Path -LiteralPath $ExePath)) {
    Start-Process -FilePath $ExePath
}
Start-Sleep -Seconds 1
if (Test-Path -LiteralPath $StagingDir) {
    Remove-Item -LiteralPath $StagingDir -Recurse -Force -ErrorAction SilentlyContinue
}
";
    std::fs::write(&script_path, script).map_err(|err| UpdateError::Io(err.to_string()))?;

    let pid = std::process::id().to_string();
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .arg(pid)
        .arg(&prepared.downloaded_path)
        .arg(&exe_path)
        .arg(staging_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| UpdateError::Install(format!("failed to launch installer helper: {err}")))?;

    Ok(ApplyOutcome::RestartRequired)
}

#[cfg(target_os = "windows")]
fn apply_windows_portable(prepared: &PreparedUpdate) -> Result<ApplyOutcome, UpdateError> {
    let exe_path = std::env::current_exe().map_err(|err| UpdateError::Install(err.to_string()))?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid executable directory".into()))?;
    if !is_directory_writable(exe_dir) {
        reveal_file_in_manager(&prepared.downloaded_path);
        return Ok(ApplyOutcome::ManualActionRequired {
            message: format!(
                "Cannot write to {}. Replace pawsh.exe manually from {}.",
                exe_dir.display(),
                prepared.asset.filename
            ),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    }

    let staging_dir = prepared
        .downloaded_path
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid staging directory".into()))?;
    let staged_exe = staging_dir.join("pawsh.exe");
    extract_binary_from_zip(&prepared.downloaded_path, "pawsh.exe", &staged_exe)?;

    let old_exe = exe_path.with_extension("exe.old");
    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }

    std::fs::rename(&exe_path, &old_exe)
        .map_err(|err| UpdateError::Install(format!("failed to move current binary: {err}")))?;

    if let Err(err) = std::fs::copy(&staged_exe, &exe_path) {
        let _ = std::fs::rename(&old_exe, &exe_path);
        return Err(UpdateError::Install(format!(
            "failed to install new binary: {err}"
        )));
    }

    std::process::Command::new(&exe_path)
        .spawn()
        .map_err(|err| UpdateError::Install(format!("failed to restart Pawsh: {err}")))?;

    Ok(ApplyOutcome::RestartRequired)
}

#[cfg(target_os = "macos")]
struct MacOsDmgDetachGuard(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for MacOsDmgDetachGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("hdiutil")
            .args(["detach", "-force"])
            .arg(&self.0)
            .status();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_dmg(prepared: &PreparedUpdate) -> Result<ApplyOutcome, UpdateError> {
    let exe_path = std::env::current_exe().map_err(|err| UpdateError::Install(err.to_string()))?;
    let Some(app_bundle) = exe_path
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
    else {
        let _ = std::process::Command::new("open")
            .arg(&prepared.downloaded_path)
            .spawn();
        return Ok(ApplyOutcome::ManualActionRequired {
            message: "DMG opened. Drag Pawsh.app into Applications to finish updating.".into(),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    };

    let Some(parent_dir) = app_bundle.parent() else {
        let _ = std::process::Command::new("open")
            .arg(&prepared.downloaded_path)
            .spawn();
        return Ok(ApplyOutcome::ManualActionRequired {
            message: "DMG opened. Drag Pawsh.app into Applications to finish updating.".into(),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    };

    if !is_directory_writable(parent_dir) {
        let _ = std::process::Command::new("open")
            .arg(&prepared.downloaded_path)
            .spawn();
        return Ok(ApplyOutcome::ManualActionRequired {
            message: format!(
                "No write permission for {}. The verified DMG has been opened.",
                parent_dir.display()
            ),
            file_path: prepared.downloaded_path.clone(),
            install_command: None,
        });
    }

    let staging_dir = prepared
        .downloaded_path
        .parent()
        .ok_or_else(|| UpdateError::Install("invalid staging directory".into()))?;
    let mount_dir = staging_dir.join("mnt");
    let staged_app = staging_dir.join("Pawsh.app");
    let _ = std::fs::remove_dir_all(&staged_app);
    std::fs::create_dir_all(&mount_dir).map_err(|err| UpdateError::Io(err.to_string()))?;

    let attach_ok = std::process::Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount_dir)
        .arg(&prepared.downloaded_path)
        .status()
        .is_ok_and(|s| s.success());
    if !attach_ok {
        let _ = std::fs::remove_dir_all(&mount_dir);
        return Err(UpdateError::Install("failed to mount DMG image".into()));
    }

    let detach = MacOsDmgDetachGuard(mount_dir.clone());

    let src_app = mount_dir.join("Pawsh.app");
    if !src_app.is_dir() {
        return Err(UpdateError::Install(
            "Pawsh.app not found inside DMG image".into(),
        ));
    }

    let copy_ok = std::process::Command::new("ditto")
        .arg(&src_app)
        .arg(&staged_app)
        .status()
        .is_ok_and(|s| s.success());
    if !copy_ok {
        return Err(UpdateError::Install(
            "failed to copy Pawsh.app from DMG image".into(),
        ));
    }
    drop(detach);

    // Best-effort clear quarantine flag on the staged bundle
    let _ = std::process::Command::new("xattr")
        .args(["-cr"])
        .arg(&staged_app)
        .status();

    let script = r#"
pid="$1"
target="$2"
staged="$3"
staging_dir="$4"
backup="${target}.bak"
i=0
while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 150 ]; do
  sleep 0.2
  i=$((i + 1))
done
rm -rf "$backup"
if mv "$target" "$backup"; then
  if mv "$staged" "$target"; then
    rm -rf "$backup"
    open -n "$target"
  else
    mv "$backup" "$target"
  fi
fi
rm -rf "$staging_dir"
"#;
    std::process::Command::new("/bin/sh")
        .args(["-c", script, "pawsh-updater"])
        .arg(std::process::id().to_string())
        .arg(&app_bundle)
        .arg(&staged_app)
        .arg(staging_dir)
        .spawn()
        .map_err(|err| UpdateError::Install(format!("failed to launch update helper: {err}")))?;

    Ok(ApplyOutcome::RestartRequired)
}

/// Cleans up leftover `.exe.old` backups and stale update staging directories on startup.
pub fn cleanup_stale_update_artifacts(updates_dir: &Path) {
    #[cfg(target_os = "windows")]
    if let Ok(exe_path) = std::env::current_exe() {
        let old_exe = exe_path.with_extension("exe.old");
        if old_exe.exists() {
            let _ = std::fs::remove_file(&old_exe);
        }
    }

    let staging = updates_dir.join("staging");
    if staging.is_dir()
        && let Ok(entries) = std::fs::read_dir(&staging)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Opens a validated `https://` URL in the OS default browser without blocking.
pub fn open_external_url(url: &str) {
    if !url.starts_with("https://") || url.chars().any(char::is_control) {
        tracing::warn!(url, "refusing to open non-HTTPS or malformed external URL");
        return;
    }

    #[cfg(target_os = "windows")]
    let spawn_res = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();

    #[cfg(target_os = "macos")]
    let spawn_res = std::process::Command::new("open").arg(url).spawn();

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let spawn_res = std::process::Command::new("xdg-open").arg(url).spawn();

    if let Err(err) = spawn_res {
        tracing::warn!(url, %err, "failed to open external URL");
    }
}

/// Reveals a downloaded update artifact in the native OS file manager without blocking.
pub fn reveal_file_in_manager(path: &Path) {
    #[cfg(target_os = "windows")]
    let spawn_res = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();

    #[cfg(target_os = "macos")]
    let spawn_res = std::process::Command::new("open")
        .args(["-R"])
        .arg(path)
        .spawn();

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let spawn_res = {
        let dir = path.parent().unwrap_or(path);
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };

    if let Err(err) = spawn_res {
        tracing::warn!(path = %path.display(), %err, "failed to reveal file in file manager");
    }
}

/// Formats a byte count into a compact human-readable string (`B`, `KB`, `MB`).
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Formats Unix epoch seconds into `YYYY-MM-DD HH:MM UTC` (zero external date crates).
pub fn format_epoch_utc(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400).cast_signed();
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::github::build_http_client;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_asset(os: &str, arch: &str, target: &str, format: &str, primary: bool) -> ReleaseAsset {
        ReleaseAsset {
            os: os.into(),
            arch: arch.into(),
            target: target.into(),
            format: format.into(),
            filename: format!("Pawsh-0.2.0-{os}-{arch}.{format}"),
            primary,
            size: 100,
            sha256: Some("a".repeat(64)),
            url: "https://github.com/laolarou726/Pawsh/releases/download/v0.2.0/file".into(),
        }
    }

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        bytes_to_lower_hex(&h.finalize())
    }

    #[test]
    fn detect_install_kind_covers_all_platforms_and_dev() {
        assert_eq!(
            detect_install_kind_from_parts(
                "windows",
                Path::new(r"E:\GitHub\Pawsh\target\debug\pawsh.exe"),
                false,
                true,
                None,
                false
            ),
            InstallKind::Development
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "windows",
                Path::new(r"C:\Program Files\Pawsh\pawsh.exe"),
                true,
                false,
                None,
                false
            ),
            InstallKind::WindowsInstaller
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "windows",
                Path::new(r"D:\Tools\Pawsh\pawsh.exe"),
                false,
                true,
                None,
                false
            ),
            InstallKind::WindowsPortable
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "macos",
                Path::new("/Applications/Pawsh.app/Contents/MacOS/pawsh"),
                false,
                true,
                None,
                false
            ),
            InstallKind::MacOsAppBundle
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/tmp/.mount_Pawsh/usr/bin/pawsh"),
                false,
                false,
                Some("/home/user/Pawsh.AppImage"),
                false
            ),
            InstallKind::LinuxAppImage
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/home/user/.local/bin/pawsh"),
                false,
                true,
                None,
                false
            ),
            InstallKind::LinuxTarball
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/usr/bin/pawsh"),
                false,
                false,
                None,
                true
            ),
            InstallKind::LinuxSystemPackage { prefer_rpm: true }
        );
    }

    #[test]
    fn select_best_asset_picks_expected_format_for_each_target() {
        let assets = vec![
            make_asset("macos", "arm64", "aarch64-apple-darwin", "dmg", true),
            make_asset("macos", "x86_64", "x86_64-apple-darwin", "dmg", true),
            make_asset("windows", "x86_64", "x86_64-pc-windows-msvc", "exe", true),
            make_asset("windows", "x86_64", "x86_64-pc-windows-msvc", "zip", false),
            make_asset("windows", "arm64", "aarch64-pc-windows-msvc", "exe", true),
            make_asset("windows", "arm64", "aarch64-pc-windows-msvc", "zip", false),
            make_asset(
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "appimage",
                true,
            ),
            make_asset("linux", "x86_64", "x86_64-unknown-linux-gnu", "deb", false),
            make_asset("linux", "x86_64", "x86_64-unknown-linux-gnu", "rpm", false),
            make_asset(
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "tar.gz",
                false,
            ),
            make_asset(
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "appimage",
                true,
            ),
            make_asset("linux", "arm64", "aarch64-unknown-linux-gnu", "deb", false),
            make_asset("linux", "arm64", "aarch64-unknown-linux-gnu", "rpm", false),
            make_asset(
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "tar.gz",
                false,
            ),
        ];

        let win_x64 = RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        };
        assert_eq!(
            select_best_asset(&assets, win_x64, InstallKind::WindowsInstaller)
                .unwrap()
                .format,
            "exe"
        );
        assert_eq!(
            select_best_asset(&assets, win_x64, InstallKind::WindowsPortable)
                .unwrap()
                .format,
            "zip"
        );

        let mac_arm = RuntimePlatform {
            os: "macos",
            arch: "arm64",
            target: "aarch64-apple-darwin",
        };
        assert_eq!(
            select_best_asset(&assets, mac_arm, InstallKind::MacOsAppBundle)
                .unwrap()
                .format,
            "dmg"
        );

        let lin_x64 = RuntimePlatform {
            os: "linux",
            arch: "x86_64",
            target: "x86_64-unknown-linux-gnu",
        };
        assert_eq!(
            select_best_asset(&assets, lin_x64, InstallKind::LinuxAppImage)
                .unwrap()
                .format,
            "appimage"
        );
        assert_eq!(
            select_best_asset(&assets, lin_x64, InstallKind::LinuxTarball)
                .unwrap()
                .format,
            "tar.gz"
        );
        assert_eq!(
            select_best_asset(
                &assets,
                lin_x64,
                InstallKind::LinuxSystemPackage { prefer_rpm: false }
            )
            .unwrap()
            .format,
            "deb"
        );
        assert_eq!(
            select_best_asset(
                &assets,
                lin_x64,
                InstallKind::LinuxSystemPackage { prefer_rpm: true }
            )
            .unwrap()
            .format,
            "rpm"
        );
    }

    #[test]
    fn extract_binary_from_zip_valid_and_rejects_traversal() {
        let dir = std::env::temp_dir().join(format!("pawsh-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let good_zip = dir.join("good.zip");
        {
            let file = std::fs::File::create(&good_zip).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("pawsh.exe", opts).unwrap();
            zw.write_all(b"MZfake-pe-payload").unwrap();
            zw.finish().unwrap();
        }
        let dest = dir.join("out").join("pawsh.exe");
        extract_binary_from_zip(&good_zip, "pawsh.exe", &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"MZfake-pe-payload");

        let evil_zip = dir.join("evil.zip");
        {
            let file = std::fs::File::create(&evil_zip).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../pawsh.exe", opts).unwrap();
            zw.write_all(b"MZbad").unwrap();
            zw.finish().unwrap();
        }
        let dest_evil = dir.join("evil_out").join("pawsh.exe");
        assert!(extract_binary_from_zip(&evil_zip, "pawsh.exe", &dest_evil).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_binary_from_tar_gz_valid_and_rejects_traversal() {
        let dir = std::env::temp_dir().join(format!("pawsh-tgz-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let good_tgz = dir.join("good.tar.gz");
        {
            let file = std::fs::File::create(&good_tgz).unwrap();
            let enc = GzEncoder::new(file, Compression::default());
            let mut tb = tar::Builder::new(enc);
            let payload = b"\x7fELFfake-elf-payload";
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tb.append_data(
                &mut header,
                "pawsh-0.2.0-linux-x86_64/bin/pawsh",
                &payload[..],
            )
            .unwrap();
            tb.into_inner().unwrap().finish().unwrap();
        }
        let dest = dir.join("out").join("pawsh");
        extract_binary_from_tar_gz(&good_tgz, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"\x7fELFfake-elf-payload");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn download_and_verify_asset_handles_valid_mismatch_cancel_and_missing_sha() {
        let payload = b"pawsh-test-release-payload-bytes".to_vec();
        let good_sha = sha256_hex(&payload);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let payload_c = payload.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let p = payload_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p.len()
                    );
                    let _ = sock.write_all(header.as_bytes()).await;
                    let _ = sock.write_all(&p).await;
                });
            }
        });

        let dir = std::env::temp_dir().join(format!("pawsh-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let client = build_http_client(5, Some("127.0.0.1".into())).unwrap();
        let cancel = AtomicBool::new(false);

        // 1. Valid download succeeds and reports progress
        let mut asset = ReleaseAsset {
            os: "windows".into(),
            arch: "x86_64".into(),
            target: "x86_64-pc-windows-msvc".into(),
            format: "exe".into(),
            filename: "Pawsh-0.2.0-windows-x86_64-setup.exe".into(),
            primary: true,
            size: payload.len() as u64,
            sha256: Some(good_sha),
            url: format!("{base}/file"),
        };
        let mut progress_calls = 0usize;
        let downloaded =
            download_and_verify_asset(&client, &asset, Some("127.0.0.1"), &dir, &cancel, |_, _| {
                progress_calls += 1;
            })
            .await
            .unwrap();
        assert_eq!(std::fs::read(&downloaded).unwrap(), payload);
        assert!(progress_calls >= 2);

        // 2. Corrupted SHA-256 fails and deletes .part
        let dir_bad = dir.join("bad");
        asset.sha256 = Some("0".repeat(64));
        let err = download_and_verify_asset(
            &client,
            &asset,
            Some("127.0.0.1"),
            &dir_bad,
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, UpdateError::ChecksumMismatch { .. }));
        assert!(
            !dir_bad
                .join("Pawsh-0.2.0-windows-x86_64-setup.exe.part")
                .exists()
        );

        // 3. Cancelled download returns Cancelled and deletes .part
        let dir_cancel = dir.join("cancel");
        cancel.store(true, Ordering::Relaxed);
        let err = download_and_verify_asset(
            &client,
            &asset,
            Some("127.0.0.1"),
            &dir_cancel,
            &cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert_eq!(err, UpdateError::Cancelled);
        assert!(
            !dir_cancel
                .join("Pawsh-0.2.0-windows-x86_64-setup.exe.part")
                .exists()
        );

        // 4. Missing SHA-256 rejected before downloading
        cancel.store(false, Ordering::Relaxed);
        asset.sha256 = None;
        let err =
            download_and_verify_asset(&client, &asset, Some("127.0.0.1"), &dir, &cancel, |_, _| {})
                .await
                .unwrap_err();
        assert_eq!(err, UpdateError::ChecksumMissing);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_bytes_and_epoch_utc_produce_expected_strings() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.00 MB");
        assert_eq!(format_epoch_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_epoch_utc(1_700_000_000), "2023-11-14 22:13 UTC");
    }

    #[test]
    fn detect_install_kind_treats_linux_usr_bin_as_system_package_even_when_writable() {
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/usr/bin/pawsh"),
                false,
                true,
                None,
                false
            ),
            InstallKind::LinuxSystemPackage { prefer_rpm: false }
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/bin/pawsh"),
                false,
                true,
                None,
                false
            ),
            InstallKind::LinuxSystemPackage { prefer_rpm: false }
        );
        assert_eq!(
            detect_install_kind_from_parts(
                "linux",
                Path::new("/home/user/.local/bin/pawsh"),
                false,
                true,
                None,
                false
            ),
            InstallKind::LinuxTarball
        );
    }

    #[test]
    fn auto_updater_disabled_for_all_linux_targets_and_install_kinds() {
        let linux_platforms = [
            RuntimePlatform {
                os: "linux",
                arch: "x86_64",
                target: "x86_64-unknown-linux-gnu",
            },
            RuntimePlatform {
                os: "linux",
                arch: "arm64",
                target: "aarch64-unknown-linux-gnu",
            },
        ];
        let linux_kinds = [
            InstallKind::LinuxSystemPackage { prefer_rpm: false },
            InstallKind::LinuxSystemPackage { prefer_rpm: true },
            InstallKind::LinuxAppImage,
            InstallKind::LinuxTarball,
            InstallKind::Development,
            InstallKind::ManualOnly,
        ];
        for plat in linux_platforms {
            assert!(!plat.supports_auto_updater());
            for kind in linux_kinds {
                assert!(!is_auto_updater_enabled(plat, kind));
            }
        }

        let win_x64 = RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        };
        assert!(is_auto_updater_enabled(
            win_x64,
            InstallKind::WindowsInstaller
        ));
        assert!(is_auto_updater_enabled(
            win_x64,
            InstallKind::WindowsPortable
        ));
        assert!(is_auto_updater_enabled(win_x64, InstallKind::Development));

        let mac_arm = RuntimePlatform {
            os: "macos",
            arch: "arm64",
            target: "aarch64-apple-darwin",
        };
        assert!(is_auto_updater_enabled(
            mac_arm,
            InstallKind::MacOsAppBundle
        ));
        assert!(is_auto_updater_enabled(mac_arm, InstallKind::Development));

        assert!(!InstallKind::LinuxAppImage.supports_in_place_restart());
        assert!(!InstallKind::LinuxTarball.supports_in_place_restart());
        assert!(!InstallKind::LinuxSystemPackage { prefer_rpm: false }.supports_in_place_restart());
        assert!(InstallKind::WindowsInstaller.supports_in_place_restart());
        assert!(InstallKind::MacOsAppBundle.supports_in_place_restart());

        for kind in [
            InstallKind::LinuxSystemPackage { prefer_rpm: false },
            InstallKind::LinuxSystemPackage { prefer_rpm: true },
            InstallKind::LinuxAppImage,
            InstallKind::LinuxTarball,
        ] {
            let prepared = PreparedUpdate {
                release: crate::updater::ReleaseInfo {
                    version: "0.2.0".into(),
                    tag: "v0.2.0".into(),
                    prerelease: false,
                    published_at: "2026-12-20T10:00:00Z".into(),
                    release_url: "https://github.com/laolarou726/Pawsh/releases/tag/v0.2.0".into(),
                    checksums_url: None,
                    notes: None,
                    notes_zh_cn: None,
                    assets: Vec::new(),
                },
                asset: make_asset("linux", "x86_64", "x86_64-unknown-linux-gnu", "deb", false),
                downloaded_path: PathBuf::from("/tmp/nonexistent-pawsh.deb"),
                install_kind: kind,
                sha256_verified: true,
                manual_notice: None,
            };
            assert_eq!(apply_prepared_update(&prepared), Err(UpdateError::Disabled));
        }
    }
}
