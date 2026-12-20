//! Cross-platform shell profile discovery and safe, atomic, managed-block OSC 133 auto-config.
//!
//! All text inspection, patching, and removal functions are pure and tested against isolated
//! temporary directories via [`ShellProfileEnv`]. Disk writes preserve symlinks, Unix file
//! modes, UTF-8 BOMs, and shell-appropriate line endings (always LF for Bash/Zsh/Fish).

use crate::state::{ShellKind, default_platform_shell};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Start delimiter for Pawsh's managed OSC 133 + OSC 7 shell integration block.
pub const MANAGED_BLOCK_BEGIN: &str = "# >>> Pawsh OSC 133 Command Blocks >>>";
/// End delimiter for Pawsh's managed OSC 133 + OSC 7 shell integration block.
pub const MANAGED_BLOCK_END: &str = "# <<< Pawsh OSC 133 Command Blocks <<<";

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Returns the complete Pawsh-managed integration block using LF (`\n`) line endings.
pub fn managed_block(shell: ShellKind) -> String {
    format!(
        "{MANAGED_BLOCK_BEGIN}\n{}\n{MANAGED_BLOCK_END}",
        shell.integration_snippet().trim()
    )
}

/// Detection status of OSC 133 integration in a single shell profile file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileIntegrationStatus {
    /// Pawsh managed block is present and matches the current version.
    Configured,
    /// Pawsh managed block is present but differs from the current snippet version.
    Outdated,
    /// Existing external or manual OSC 133 integration (`133;A`) was detected.
    ManualDetected,
    /// Profile file exists without any OSC 133 integration.
    NotConfigured,
    /// Profile file does not exist yet (will be created on configure).
    FileMissing,
}

impl ProfileIntegrationStatus {
    pub const fn is_configured(self) -> bool {
        matches!(self, Self::Configured | Self::ManualDetected)
    }

    pub const fn needs_action(self) -> bool {
        matches!(
            self,
            Self::Outdated | Self::NotConfigured | Self::FileMissing
        )
    }

    pub const fn can_remove(self) -> bool {
        matches!(self, Self::Configured | Self::Outdated)
    }
}

/// Host filesystem and environment snapshot used for pure, testable profile discovery.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellProfileEnv {
    pub home_dir: Option<PathBuf>,
    pub documents_dir: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub zdotdir: Option<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
    pub is_windows: bool,
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub system_root: Option<PathBuf>,
}

impl ShellProfileEnv {
    /// Probes the live host environment (call lazily on settings open or user action).
    pub fn detect_host() -> Self {
        let path_dirs =
            std::env::var_os("PATH").map_or_default(|p| std::env::split_paths(&p).collect());
        let non_empty_path = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };

        Self {
            home_dir: dirs::home_dir(),
            documents_dir: dirs::document_dir(),
            xdg_config_home: non_empty_path("XDG_CONFIG_HOME"),
            zdotdir: non_empty_path("ZDOTDIR"),
            path_dirs,
            is_windows: cfg!(target_os = "windows"),
            program_files: non_empty_path("ProgramFiles"),
            program_files_x86: non_empty_path("ProgramFiles(x86)"),
            local_app_data: non_empty_path("LOCALAPPDATA"),
            system_root: non_empty_path("SystemRoot").or_else(|| non_empty_path("WINDIR")),
        }
    }

    fn has_executable_on_path(&self, names: &[&str]) -> bool {
        self.path_dirs
            .iter()
            .any(|dir| names.iter().any(|name| dir.join(name).is_file()))
    }
}

/// A resolved shell profile target discovered from [`ShellProfileEnv`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellProfileTarget {
    pub shell: ShellKind,
    pub label: String,
    pub path: PathBuf,
    pub shell_detected: bool,
    pub status: ProfileIntegrationStatus,
}

/// Pure result of applying Pawsh's managed block to existing file text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchOutcome {
    Installed(String),
    Updated(String),
    Unchanged,
    SkippedManual,
    MalformedMarkers,
}

/// Pure result of removing Pawsh's managed block from existing file text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed(String),
    NotFound,
    MalformedMarkers,
}

/// Per-target outcome of a disk configure or remove operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetActionStatus {
    Installed,
    Updated,
    AlreadyConfigured,
    SkippedManual,
    Removed,
    NotInstalled,
    Failed(String),
}

/// Per-target action report entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetActionReport {
    pub shell: ShellKind,
    pub label: String,
    pub path: PathBuf,
    pub status: TargetActionStatus,
}

/// Aggregated report returned by configure/remove operations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoConfigureReport {
    pub items: Vec<TargetActionReport>,
}

impl AutoConfigureReport {
    pub fn installed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::Installed))
            .count()
    }

    pub fn updated_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::Updated))
            .count()
    }

    pub fn removed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::Removed))
            .count()
    }

    pub fn already_configured_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::AlreadyConfigured))
            .count()
    }

    pub fn skipped_manual_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::SkippedManual))
            .count()
    }

    pub fn error_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, TargetActionStatus::Failed(_)))
            .count()
    }

    pub fn any_changed(&self) -> bool {
        self.installed_count() > 0 || self.updated_count() > 0 || self.removed_count() > 0
    }

    pub fn first_error(&self) -> Option<(&Path, &str)> {
        self.items.iter().find_map(|item| match &item.status {
            TargetActionStatus::Failed(msg) => Some((item.path.as_path(), msg.as_str())),
            _ => None,
        })
    }

    pub fn changed_labels(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| {
                matches!(
                    item.status,
                    TargetActionStatus::Installed
                        | TargetActionStatus::Updated
                        | TargetActionStatus::Removed
                )
            })
            .map(|item| item.label.as_str())
            .collect()
    }
}

/// Discovers profile target(s) for every supported [`ShellKind`].
pub fn discover_all_targets(env: &ShellProfileEnv) -> Vec<ShellProfileTarget> {
    let mut out = Vec::new();
    for shell in ShellKind::ALL {
        out.extend(discover_targets_for_shell(shell, env));
    }
    out
}

/// Discovers the profile file target(s) for a specific [`ShellKind`].
pub fn discover_targets_for_shell(
    shell: ShellKind,
    env: &ShellProfileEnv,
) -> Vec<ShellProfileTarget> {
    match shell {
        ShellKind::Bash => discover_bash_targets(env),
        ShellKind::Zsh => discover_zsh_targets(env),
        ShellKind::Fish => discover_fish_targets(env),
        ShellKind::PowerShell => discover_powershell_targets(env),
    }
}

fn discover_bash_targets(env: &ShellProfileEnv) -> Vec<ShellProfileTarget> {
    let Some(home) = env.home_dir.as_ref() else {
        return Vec::new();
    };
    let bashrc = home.join(".bashrc");
    let bash_profile = home.join(".bash_profile");

    let mut detected = env.has_executable_on_path(&["bash", "bash.exe"]) || bashrc.is_file();
    if !detected && !env.is_windows {
        detected = ["/bin/bash", "/usr/bin/bash", "/opt/homebrew/bin/bash"]
            .iter()
            .any(|p| Path::new(p).is_file());
    }
    if !detected && env.is_windows {
        let git_bash_candidates = [
            env.program_files
                .as_ref()
                .map(|p| p.join("Git").join("bin").join("bash.exe")),
            env.program_files_x86
                .as_ref()
                .map(|p| p.join("Git").join("bin").join("bash.exe")),
            env.local_app_data
                .as_ref()
                .map(|p| p.join("Programs").join("Git").join("bin").join("bash.exe")),
        ];
        detected = git_bash_candidates
            .into_iter()
            .flatten()
            .any(|p| p.is_file());
    }

    let mut targets = vec![ShellProfileTarget {
        shell: ShellKind::Bash,
        label: "~/.bashrc".to_string(),
        status: inspect_profile_file(ShellKind::Bash, &bashrc),
        path: bashrc,
        shell_detected: detected,
    }];

    // Only include existing `~/.bash_profile` when it already has our managed block or does not
    // source `.bashrc`, so login shells (e.g. macOS Terminal / Git Bash) get OSC 133 without
    // creating an orphan `~/.bash_profile` that would shadow `~/.profile` on Linux.
    if bash_profile.is_file() {
        let content = std::fs::read_to_string(&bash_profile).unwrap_or_default();
        let has_marker = content
            .lines()
            .any(|line| line.trim() == MANAGED_BLOCK_BEGIN);
        let sources_bashrc = content.contains(".bashrc");
        if has_marker || !sources_bashrc {
            targets.push(ShellProfileTarget {
                shell: ShellKind::Bash,
                label: "~/.bash_profile".to_string(),
                status: inspect_profile_content(ShellKind::Bash, &content),
                path: bash_profile,
                shell_detected: detected,
            });
        }
    }

    targets
}

fn discover_zsh_targets(env: &ShellProfileEnv) -> Vec<ShellProfileTarget> {
    let (label, path) = if let Some(zdotdir) = env.zdotdir.as_ref() {
        ("$ZDOTDIR/.zshrc".to_string(), zdotdir.join(".zshrc"))
    } else if let Some(home) = env.home_dir.as_ref() {
        ("~/.zshrc".to_string(), home.join(".zshrc"))
    } else {
        return Vec::new();
    };

    let mut detected = env.has_executable_on_path(&["zsh", "zsh.exe"]) || path.is_file();
    if !detected && !env.is_windows {
        detected = ["/bin/zsh", "/usr/bin/zsh", "/opt/homebrew/bin/zsh"]
            .iter()
            .any(|p| Path::new(p).is_file());
    }

    vec![ShellProfileTarget {
        shell: ShellKind::Zsh,
        label,
        status: inspect_profile_file(ShellKind::Zsh, &path),
        path,
        shell_detected: detected,
    }]
}

fn discover_fish_targets(env: &ShellProfileEnv) -> Vec<ShellProfileTarget> {
    let (label, path) = if let Some(xdg) = env.xdg_config_home.as_ref() {
        (
            "$XDG_CONFIG_HOME/fish/config.fish".to_string(),
            xdg.join("fish").join("config.fish"),
        )
    } else if let Some(home) = env.home_dir.as_ref() {
        (
            "~/.config/fish/config.fish".to_string(),
            home.join(".config").join("fish").join("config.fish"),
        )
    } else {
        return Vec::new();
    };

    let mut detected = env.has_executable_on_path(&["fish", "fish.exe"]) || path.is_file();
    if !detected && !env.is_windows {
        detected = [
            "/usr/bin/fish",
            "/usr/local/bin/fish",
            "/opt/homebrew/bin/fish",
        ]
        .iter()
        .any(|p| Path::new(p).is_file());
    }

    vec![ShellProfileTarget {
        shell: ShellKind::Fish,
        label,
        status: inspect_profile_file(ShellKind::Fish, &path),
        path,
        shell_detected: detected,
    }]
}

fn discover_powershell_targets(env: &ShellProfileEnv) -> Vec<ShellProfileTarget> {
    if env.is_windows {
        let Some(docs) = env
            .documents_dir
            .clone()
            .or_else(|| env.home_dir.as_ref().map(|h| h.join("Documents")))
        else {
            return Vec::new();
        };

        let ps7_dir = docs.join("PowerShell");
        let ps7_profile = ps7_dir.join("Microsoft.PowerShell_profile.ps1");
        let ps7_detected = env.has_executable_on_path(&["pwsh.exe"])
            || env
                .program_files
                .as_ref()
                .is_some_and(|pf| pf.join("PowerShell").join("7").join("pwsh.exe").is_file())
            || ps7_dir.is_dir()
            || ps7_profile.is_file();

        let ps5_profile = docs
            .join("WindowsPowerShell")
            .join("Microsoft.PowerShell_profile.ps1");
        let ps5_detected = env.has_executable_on_path(&["powershell.exe"])
            || env.system_root.as_ref().is_some_and(|sr| {
                sr.join("System32")
                    .join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe")
                    .is_file()
            })
            || ps5_profile.is_file();

        let mut targets = Vec::new();
        if ps7_detected {
            targets.push(ShellProfileTarget {
                shell: ShellKind::PowerShell,
                label: "PowerShell 7".to_string(),
                status: inspect_profile_file(ShellKind::PowerShell, &ps7_profile),
                path: ps7_profile,
                shell_detected: true,
            });
        } else if !ps5_detected {
            targets.push(ShellProfileTarget {
                shell: ShellKind::PowerShell,
                label: "PowerShell 7".to_string(),
                status: inspect_profile_file(ShellKind::PowerShell, &ps7_profile),
                path: ps7_profile,
                shell_detected: false,
            });
        }
        if ps5_detected {
            targets.push(ShellProfileTarget {
                shell: ShellKind::PowerShell,
                label: "Windows PowerShell 5.1".to_string(),
                status: inspect_profile_file(ShellKind::PowerShell, &ps5_profile),
                path: ps5_profile,
                shell_detected: true,
            });
        }
        targets
    } else {
        let base = if let Some(xdg) = env.xdg_config_home.as_ref() {
            xdg.clone()
        } else if let Some(home) = env.home_dir.as_ref() {
            home.join(".config")
        } else {
            return Vec::new();
        };
        let path = base
            .join("powershell")
            .join("Microsoft.PowerShell_profile.ps1");
        let detected = env.has_executable_on_path(&["pwsh"])
            || [
                "/usr/local/bin/pwsh",
                "/opt/homebrew/bin/pwsh",
                "/usr/bin/pwsh",
            ]
            .iter()
            .any(|p| Path::new(p).is_file())
            || path.is_file();
        vec![ShellProfileTarget {
            shell: ShellKind::PowerShell,
            label: "PowerShell (pwsh)".to_string(),
            status: inspect_profile_file(ShellKind::PowerShell, &path),
            path,
            shell_detected: detected,
        }]
    }
}

/// Inspects a profile file on disk and returns its current [`ProfileIntegrationStatus`].
pub fn inspect_profile_file(shell: ShellKind, path: &Path) -> ProfileIntegrationStatus {
    match std::fs::read_to_string(path) {
        Ok(contents) => inspect_profile_content(shell, &contents),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ProfileIntegrationStatus::FileMissing
        }
        Err(_) => ProfileIntegrationStatus::NotConfigured,
    }
}

/// Pure classifier returning the integration status for raw shell profile file contents.
pub fn inspect_profile_content(shell: ShellKind, content: &str) -> ProfileIntegrationStatus {
    let (_, body) = strip_bom(content);
    let lines = split_lines_lossless(body);

    if let Some((begin_idx, end_idx)) = find_marker_span(&lines) {
        let existing_block = lines[begin_idx..=end_idx].join("\n");
        if existing_block == managed_block(shell) {
            ProfileIntegrationStatus::Configured
        } else {
            ProfileIntegrationStatus::Outdated
        }
    } else if body.contains("133;A") {
        ProfileIntegrationStatus::ManualDetected
    } else {
        ProfileIntegrationStatus::NotConfigured
    }
}

/// Pure text patcher that installs or updates Pawsh's managed OSC 133 block.
pub fn apply_managed_block(shell: ShellKind, existing: &str, prefer_crlf: bool) -> PatchOutcome {
    let (has_bom, body) = strip_bom(existing);
    let eol = choose_line_ending(shell, body, prefer_crlf);
    let block_str = managed_block(shell);
    let block_lines: Vec<&str> = block_str.lines().collect();

    if has_malformed_markers(body) {
        return PatchOutcome::MalformedMarkers;
    }

    let lines = split_lines_lossless(body);
    if let Some((begin_idx, end_idx)) = find_marker_span(&lines) {
        let mut new_lines = Vec::with_capacity(lines.len() + block_lines.len());
        new_lines.extend_from_slice(&lines[..begin_idx]);
        new_lines.extend(block_lines);
        new_lines.extend_from_slice(&lines[end_idx + 1..]);

        let rendered = render_output(has_bom, &new_lines, eol, true);
        if rendered == existing {
            return PatchOutcome::Unchanged;
        }
        return PatchOutcome::Updated(rendered);
    }

    if body.contains("133;A") {
        return PatchOutcome::SkippedManual;
    }

    if body.trim().is_empty() {
        let mut out = String::new();
        if has_bom {
            out.push('\u{feff}');
        }
        out.push_str(&block_lines.join(eol));
        out.push_str(eol);
        return PatchOutcome::Installed(out);
    }

    let mut new_lines = lines;
    // Separate from existing user config with a single blank line (unless already blank).
    if new_lines.last().is_some_and(|l| !l.is_empty()) {
        new_lines.push("");
    }
    new_lines.extend(block_lines);
    let rendered = render_output(has_bom, &new_lines, eol, true);
    PatchOutcome::Installed(rendered)
}

/// Pure text patcher that removes Pawsh's managed OSC 133 block while preserving surrounding lines.
pub fn remove_managed_block(shell: ShellKind, existing: &str) -> RemoveOutcome {
    let (has_bom, body) = strip_bom(existing);
    if has_malformed_markers(body) {
        return RemoveOutcome::MalformedMarkers;
    }

    let lines = split_lines_lossless(body);
    let Some((begin_idx, end_idx)) = find_marker_span(&lines) else {
        return RemoveOutcome::NotFound;
    };

    let eol = choose_line_ending(shell, body, false);
    let mut keep_start = begin_idx;
    let mut keep_end = end_idx + 1;

    // Remove at most one separator blank line inserted adjacent to the block so
    // install -> remove roundtrips cleanly for non-empty files.
    if keep_start > 0 && lines[keep_start - 1].is_empty() {
        keep_start -= 1;
    } else if keep_end < lines.len() && lines[keep_end].is_empty() {
        keep_end += 1;
    }

    let mut new_lines = Vec::with_capacity(lines.len());
    new_lines.extend_from_slice(&lines[..keep_start]);
    new_lines.extend_from_slice(&lines[keep_end..]);

    if new_lines.is_empty() {
        let out = if has_bom {
            "\u{feff}".to_string()
        } else {
            String::new()
        };
        return RemoveOutcome::Removed(out);
    }

    let rendered = render_output(has_bom, &new_lines, eol, true);
    RemoveOutcome::Removed(rendered)
}

/// Atomically writes `content` to `path`, following symlinks so dotfile managers remain intact.
pub fn write_profile_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let effective_path = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path)?,
        _ => path.to_path_buf(),
    };

    let parent = effective_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    #[cfg(unix)]
    let existing_perms = std::fs::metadata(&effective_path)
        .ok()
        .map(|m| m.permissions());

    let file_name = effective_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("profile");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.pawsh-tmp.{pid}.{seq}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        if let Some(perms) = existing_perms {
            file.set_permissions(perms)?;
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = rename_replacing(&tmp_path, &effective_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

fn rename_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            std::fs::remove_file(to)?;
            std::fs::rename(from, to)
        }
        Err(err) => Err(err),
    }
}

fn unresolved_dir_report(shell: ShellKind) -> AutoConfigureReport {
    AutoConfigureReport {
        items: vec![TargetActionReport {
            shell,
            label: shell.profile_hint().to_string(),
            path: PathBuf::from(shell.profile_hint()),
            status: TargetActionStatus::Failed(
                "Could not resolve shell profile directory".to_string(),
            ),
        }],
    }
}

/// Auto-configures all resolved profile target(s) for a single [`ShellKind`].
pub fn configure_shell(shell: ShellKind, env: &ShellProfileEnv) -> AutoConfigureReport {
    let targets = discover_targets_for_shell(shell, env);
    if targets.is_empty() {
        return unresolved_dir_report(shell);
    }
    let items = targets
        .into_iter()
        .map(|target| configure_target(&target, env.is_windows))
        .collect();
    AutoConfigureReport { items }
}

/// Auto-configures all detected shells (falling back to the platform default shell when none
/// are detected on the host).
pub fn configure_all_detected(env: &ShellProfileEnv) -> AutoConfigureReport {
    let all = discover_all_targets(env);
    let detected: Vec<ShellProfileTarget> = all.into_iter().filter(|t| t.shell_detected).collect();
    let fallback_shell = default_platform_shell();
    let targets = if detected.is_empty() {
        discover_targets_for_shell(fallback_shell, env)
    } else {
        detected
    };
    if targets.is_empty() {
        return unresolved_dir_report(fallback_shell);
    }

    let items = targets
        .into_iter()
        .map(|target| configure_target(&target, env.is_windows))
        .collect();
    AutoConfigureReport { items }
}

/// Removes Pawsh's managed OSC 133 block from all target(s) belonging to `shell`.
pub fn remove_shell(shell: ShellKind, env: &ShellProfileEnv) -> AutoConfigureReport {
    let targets = discover_targets_for_shell(shell, env);
    let items = targets.into_iter().map(|t| remove_target(&t)).collect();
    AutoConfigureReport { items }
}

fn configure_target(target: &ShellProfileTarget, is_windows: bool) -> TargetActionReport {
    let existing = match std::fs::read_to_string(&target.path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            return TargetActionReport {
                shell: target.shell,
                label: target.label.clone(),
                path: target.path.clone(),
                status: TargetActionStatus::Failed(err.to_string()),
            };
        }
    };

    let prefer_crlf = is_windows && target.shell == ShellKind::PowerShell;
    let status = match apply_managed_block(target.shell, &existing, prefer_crlf) {
        PatchOutcome::Installed(content) => match write_profile_atomic(&target.path, &content) {
            Ok(()) => TargetActionStatus::Installed,
            Err(err) => TargetActionStatus::Failed(err.to_string()),
        },
        PatchOutcome::Updated(content) => match write_profile_atomic(&target.path, &content) {
            Ok(()) => TargetActionStatus::Updated,
            Err(err) => TargetActionStatus::Failed(err.to_string()),
        },
        PatchOutcome::Unchanged => TargetActionStatus::AlreadyConfigured,
        PatchOutcome::SkippedManual => TargetActionStatus::SkippedManual,
        PatchOutcome::MalformedMarkers => {
            TargetActionStatus::Failed("Unclosed Pawsh OSC 133 marker block".to_string())
        }
    };

    TargetActionReport {
        shell: target.shell,
        label: target.label.clone(),
        path: target.path.clone(),
        status,
    }
}

fn remove_target(target: &ShellProfileTarget) -> TargetActionReport {
    let existing = match std::fs::read_to_string(&target.path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return TargetActionReport {
                shell: target.shell,
                label: target.label.clone(),
                path: target.path.clone(),
                status: TargetActionStatus::NotInstalled,
            };
        }
        Err(err) => {
            return TargetActionReport {
                shell: target.shell,
                label: target.label.clone(),
                path: target.path.clone(),
                status: TargetActionStatus::Failed(err.to_string()),
            };
        }
    };

    let status = match remove_managed_block(target.shell, &existing) {
        RemoveOutcome::Removed(content) => match write_profile_atomic(&target.path, &content) {
            Ok(()) => TargetActionStatus::Removed,
            Err(err) => TargetActionStatus::Failed(err.to_string()),
        },
        RemoveOutcome::NotFound => TargetActionStatus::NotInstalled,
        RemoveOutcome::MalformedMarkers => {
            TargetActionStatus::Failed("Unclosed Pawsh OSC 133 marker block".to_string())
        }
    };

    TargetActionReport {
        shell: target.shell,
        label: target.label.clone(),
        path: target.path.clone(),
        status,
    }
}

fn strip_bom(input: &str) -> (bool, &str) {
    match input.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, input),
    }
}

fn choose_line_ending(shell: ShellKind, body: &str, prefer_crlf: bool) -> &'static str {
    // Bash, Zsh, and Fish always require LF (`\n`), even on Windows (Git Bash rejects CRLF).
    if shell != ShellKind::PowerShell {
        return "\n";
    }
    if body.contains("\r\n") {
        "\r\n"
    } else if body.contains('\n') {
        "\n"
    } else if prefer_crlf {
        "\r\n"
    } else {
        "\n"
    }
}

fn split_lines_lossless(body: &str) -> Vec<&str> {
    if body.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = body
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    if body.ends_with('\n') && lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

fn find_marker_span(lines: &[&str]) -> Option<(usize, usize)> {
    let begin_idx = lines.iter().position(|l| l.trim() == MANAGED_BLOCK_BEGIN)?;
    let rel_end = lines[begin_idx + 1..]
        .iter()
        .position(|l| l.trim() == MANAGED_BLOCK_END)?;
    Some((begin_idx, begin_idx + 1 + rel_end))
}

fn has_malformed_markers(body: &str) -> bool {
    let lines = split_lines_lossless(body);
    let has_begin = lines.iter().any(|l| l.trim() == MANAGED_BLOCK_BEGIN);
    has_begin && find_marker_span(&lines).is_none()
}

fn render_output(has_bom: bool, lines: &[&str], eol: &str, trailing_newline: bool) -> String {
    let mut out = String::new();
    if has_bom {
        out.push('\u{feff}');
    }
    out.push_str(&lines.join(eol));
    if trailing_newline {
        out.push_str(eol);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "pawsh-cmd-blocks-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_env(root: &Path, is_windows: bool) -> ShellProfileEnv {
        ShellProfileEnv {
            home_dir: Some(root.join("home")),
            documents_dir: Some(root.join("docs")),
            xdg_config_home: None,
            zdotdir: None,
            path_dirs: Vec::new(),
            is_windows,
            program_files: Some(root.join("pf")),
            program_files_x86: Some(root.join("pf86")),
            local_app_data: Some(root.join("local")),
            system_root: Some(root.join("windows")),
        }
    }

    #[test]
    fn empty_install_and_idempotency_across_all_shells() {
        for shell in ShellKind::ALL {
            let installed = match apply_managed_block(shell, "", false) {
                PatchOutcome::Installed(text) => text,
                other => panic!("expected Installed for {shell:?}, got {other:?}"),
            };
            assert!(installed.contains(MANAGED_BLOCK_BEGIN));
            assert!(installed.contains(MANAGED_BLOCK_END));
            assert_eq!(
                inspect_profile_content(shell, &installed),
                ProfileIntegrationStatus::Configured
            );
            assert_eq!(
                apply_managed_block(shell, &installed, false),
                PatchOutcome::Unchanged
            );
        }
    }

    #[test]
    fn append_and_remove_roundtrips_byte_for_byte() {
        let original = "export PATH=\"$HOME/.local/bin:$PATH\"\nalias ll='ls -la'\n";
        let installed = match apply_managed_block(ShellKind::Bash, original, false) {
            PatchOutcome::Installed(text) => text,
            other => panic!("expected Installed, got {other:?}"),
        };
        assert!(installed.starts_with(original));
        assert!(installed.contains("\n\n# >>> Pawsh OSC 133 Command Blocks >>>\n"));

        let removed = match remove_managed_block(ShellKind::Bash, &installed) {
            RemoveOutcome::Removed(text) => text,
            other => panic!("expected Removed, got {other:?}"),
        };
        assert_eq!(removed, original);
    }

    #[test]
    fn outdated_block_updates_in_place_preserving_surrounding_lines() {
        let outdated = format!(
            "# top comment\n\n{MANAGED_BLOCK_BEGIN}\n# old snippet\n{MANAGED_BLOCK_END}\n\n# bottom comment\n"
        );
        assert_eq!(
            inspect_profile_content(ShellKind::Zsh, &outdated),
            ProfileIntegrationStatus::Outdated
        );

        let updated = match apply_managed_block(ShellKind::Zsh, &outdated, false) {
            PatchOutcome::Updated(text) => text,
            other => panic!("expected Updated, got {other:?}"),
        };
        assert!(updated.starts_with("# top comment\n\n"));
        assert!(updated.ends_with("\n\n# bottom comment\n"));
        assert!(updated.contains("add-zsh-hook precmd __pawsh_precmd"));
        assert!(!updated.contains("# old snippet"));
        assert_eq!(
            inspect_profile_content(ShellKind::Zsh, &updated),
            ProfileIntegrationStatus::Configured
        );
    }

    #[test]
    fn manual_osc133_is_detected_and_never_duplicated() {
        let manual = "# starship or manual config\nprintf '\\e]133;A\\a'\n";
        assert_eq!(
            inspect_profile_content(ShellKind::Bash, manual),
            ProfileIntegrationStatus::ManualDetected
        );
        assert_eq!(
            apply_managed_block(ShellKind::Bash, manual, false),
            PatchOutcome::SkippedManual
        );
    }

    #[test]
    fn malformed_unclosed_marker_is_rejected_safely() {
        let broken = format!("# user config\n{MANAGED_BLOCK_BEGIN}\necho oops\n");
        assert_eq!(
            apply_managed_block(ShellKind::Bash, &broken, false),
            PatchOutcome::MalformedMarkers
        );
        assert_eq!(
            remove_managed_block(ShellKind::Bash, &broken),
            RemoveOutcome::MalformedMarkers
        );
    }

    #[test]
    fn bash_zsh_fish_enforce_lf_even_when_prefer_crlf_true() {
        for shell in [ShellKind::Bash, ShellKind::Zsh, ShellKind::Fish] {
            let installed = match apply_managed_block(shell, "", true) {
                PatchOutcome::Installed(text) => text,
                other => panic!("expected Installed for {shell:?}, got {other:?}"),
            };
            assert!(!installed.contains("\r\n"), "{shell:?} must use LF");
            assert!(installed.ends_with('\n'));
        }
    }

    #[test]
    fn powershell_preserves_utf8_bom_and_crlf() {
        let original = "\u{feff}# Existing PowerShell profile\r\nSet-Alias g git\r\n";
        let installed = match apply_managed_block(ShellKind::PowerShell, original, false) {
            PatchOutcome::Installed(text) => text,
            other => panic!("expected Installed, got {other:?}"),
        };
        assert!(installed.starts_with('\u{feff}'));
        assert!(installed.contains("\r\n# >>> Pawsh OSC 133 Command Blocks >>>\r\n"));
        assert!(!installed.replace("\r\n", "").contains('\n'));

        let removed = match remove_managed_block(ShellKind::PowerShell, &installed) {
            RemoveOutcome::Removed(text) => text,
            other => panic!("expected Removed, got {other:?}"),
        };
        assert_eq!(removed, original);
    }

    #[test]
    fn discovery_respects_windows_ps_variants_zdotdir_xdg_and_bash_profile() {
        let root = make_temp_dir("discovery");
        let mut win_env = test_env(&root, true);
        let ps7_exe = win_env
            .program_files
            .as_ref()
            .unwrap()
            .join("PowerShell")
            .join("7")
            .join("pwsh.exe");
        let ps5_exe = win_env
            .system_root
            .as_ref()
            .unwrap()
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        std::fs::create_dir_all(ps7_exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(ps5_exe.parent().unwrap()).unwrap();
        std::fs::write(&ps7_exe, "").unwrap();
        std::fs::write(&ps5_exe, "").unwrap();
        win_env.zdotdir = Some(root.join("zdot"));
        win_env.xdg_config_home = Some(root.join("xdg"));

        let ps_targets = discover_targets_for_shell(ShellKind::PowerShell, &win_env);
        assert_eq!(ps_targets.len(), 2);
        assert_eq!(ps_targets[0].label, "PowerShell 7");
        assert_eq!(ps_targets[1].label, "Windows PowerShell 5.1");

        let zsh_targets = discover_targets_for_shell(ShellKind::Zsh, &win_env);
        assert_eq!(zsh_targets[0].path, root.join("zdot").join(".zshrc"));
        assert_eq!(zsh_targets[0].label, "$ZDOTDIR/.zshrc");

        let fish_targets = discover_targets_for_shell(ShellKind::Fish, &win_env);
        assert_eq!(
            fish_targets[0].path,
            root.join("xdg").join("fish").join("config.fish")
        );

        // Absent `.bash_profile` must NOT be added
        let bash_default = discover_targets_for_shell(ShellKind::Bash, &win_env);
        assert_eq!(bash_default.len(), 1);
        assert_eq!(bash_default[0].label, "~/.bashrc");

        // `.bash_profile` that does not source `.bashrc` IS included
        let home = win_env.home_dir.as_ref().unwrap();
        std::fs::create_dir_all(home).unwrap();
        std::fs::write(home.join(".bash_profile"), "# login profile\n").unwrap();
        let bash_with_profile = discover_targets_for_shell(ShellKind::Bash, &win_env);
        assert_eq!(bash_with_profile.len(), 2);
        assert_eq!(bash_with_profile[1].label, "~/.bash_profile");

        // `.bash_profile` that sources `.bashrc` (and lacks marker) is NOT duplicated
        std::fs::write(home.join(".bash_profile"), "source ~/.bashrc\n").unwrap();
        let bash_sourcing = discover_targets_for_shell(ShellKind::Bash, &win_env);
        assert_eq!(bash_sourcing.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn disk_configure_all_and_remove_roundtrip_creates_parents_and_skips_manual() {
        let root = make_temp_dir("disk-roundtrip");
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("fish"), "").unwrap();
        std::fs::write(bin_dir.join("zsh"), "").unwrap();

        let mut env = test_env(&root, false);
        env.path_dirs = vec![bin_dir];

        // Seed manual OSC 133 in Zsh so auto-configure all skips it gracefully.
        let home = env.home_dir.as_ref().unwrap();
        std::fs::create_dir_all(home).unwrap();
        let zshrc = home.join(".zshrc");
        std::fs::write(&zshrc, "printf '\\e]133;A\\a'\n").unwrap();

        let report = configure_all_detected(&env);
        assert_eq!(report.installed_count(), 1); // Fish created with parent dirs
        assert_eq!(report.skipped_manual_count(), 1); // Zsh skipped
        assert_eq!(report.error_count(), 0);

        let fish_rc = home.join(".config").join("fish").join("config.fish");
        assert!(fish_rc.is_file());
        assert_eq!(
            inspect_profile_file(ShellKind::Fish, &fish_rc),
            ProfileIntegrationStatus::Configured
        );

        let rm_report = remove_shell(ShellKind::Fish, &env);
        assert_eq!(rm_report.removed_count(), 1);
        assert_eq!(std::fs::read_to_string(&fish_rc).unwrap(), "");

        // Zsh manual config was untouched.
        assert_eq!(
            std::fs::read_to_string(&zshrc).unwrap(),
            "printf '\\e]133;A\\a'\n"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unresolved_home_reports_error_instead_of_false_success() {
        let report = configure_shell(ShellKind::Bash, &ShellProfileEnv::default());
        assert_eq!(report.error_count(), 1);
        assert!(report.first_error().is_some());
        assert!(!report.any_changed());

        let all_report = configure_all_detected(&ShellProfileEnv::default());
        assert_eq!(all_report.error_count(), 1);
        assert!(all_report.first_error().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn write_profile_atomic_preserves_symlinks() {
        let root = make_temp_dir("symlink");
        let target = root.join("dotfiles").join("zshrc");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "# real file\n").unwrap();

        let link = root.join(".zshrc");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        write_profile_atomic(&link, "# updated via link\n").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "# updated via link\n"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
