//! Configuration, runtime state, formatting helpers, and OSC 133 shell integration snippets
//! for `pawsh.command_blocks`.

use crate::shell_config::{
    AutoConfigureReport, ProfileIntegrationStatus, ShellProfileEnv, ShellProfileTarget,
    discover_all_targets,
};
use pawsh_core::{CommandBlockId, Osc133Marker, SessionId};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const fn default_true() -> bool {
    true
}

/// Supported shell profiles for copyable OSC 133 + OSC 7 shell integration snippets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellKind {
    #[default]
    Bash,
    Zsh,
    Fish,
    PowerShell,
}

impl ShellKind {
    pub const ALL: [Self; 4] = [Self::Bash, Self::Zsh, Self::Fish, Self::PowerShell];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
            Self::PowerShell => "powershell",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Bash => "Bash",
            Self::Zsh => "Zsh",
            Self::Fish => "Fish",
            Self::PowerShell => "PowerShell",
        }
    }

    pub const fn profile_hint(self) -> &'static str {
        match self {
            Self::Bash => "~/.bashrc",
            Self::Zsh => "~/.zshrc",
            Self::Fish => "~/.config/fish/config.fish",
            Self::PowerShell => "$PROFILE",
        }
    }

    /// Clean OSC 133 A/B/C/D + OSC 7 CWD integration snippet for this shell.
    pub const fn integration_snippet(self) -> &'static str {
        match self {
            Self::Bash => {
                r#"if [[ $- == *i* && -z "${__pawsh_osc133_loaded:-}" ]]; then
  __pawsh_osc133_loaded=1
  __pawsh_initialized=0
  __pawsh_at_prompt=0
  __pawsh_cmd_executed=0
  __pawsh_last_ec=0
  __pawsh_orig_debug_trap=""
  __pawsh_trap_line="$(builtin trap -p DEBUG 2>/dev/null || true)"
  if [[ -n "$__pawsh_trap_line" && "$__pawsh_trap_line" != *__pawsh_preexec* ]]; then
    __pawsh_orig_debug_trap="${__pawsh_trap_line#trap -- \'}"
    __pawsh_orig_debug_trap="${__pawsh_orig_debug_trap%\' DEBUG}"
    __pawsh_orig_debug_trap="${__pawsh_orig_debug_trap//\'\\\'\'/\'}"
  fi
  unset __pawsh_trap_line
  __pawsh_preexec() {
    if [[ "${__pawsh_at_prompt:-0}" == "1" ]]; then
      case "${BASH_COMMAND:-}" in
        __pawsh_precmd*|__pawsh_ready*) ;;
        *)
          __pawsh_at_prompt=0
          __pawsh_cmd_executed=1
          builtin printf '\e]133;C\a'
          ;;
      esac
    fi
    if [[ -n "${__pawsh_orig_debug_trap:-}" ]]; then
      builtin eval "$__pawsh_orig_debug_trap"
    fi
    return 0
  }
  __pawsh_precmd() {
    __pawsh_last_ec=$?
    __pawsh_at_prompt=0
    if [[ "${__pawsh_initialized:-0}" == "1" ]]; then
      if [[ "${__pawsh_cmd_executed:-0}" == "1" ]]; then
        builtin printf '\e]133;D;%s\a' "$__pawsh_last_ec"
      fi
      __pawsh_cmd_executed=0
    fi
    __pawsh_initialized=1
    builtin printf '\e]7;file://%s%s\a\e]133;A\a' "${HOSTNAME:-localhost}" "${PWD:-}"
    return $__pawsh_last_ec
  }
  __pawsh_ready() {
    if [[ "${PS1:-}" != *"]133;B"* ]]; then
      PS1="${PS1:-}\[\e]133;B\a\]"
    fi
    __pawsh_at_prompt=1
    return "${__pawsh_last_ec:-0}"
  }
  if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null || true)" == "declare -a"* ]]; then
    PROMPT_COMMAND=("__pawsh_precmd" ${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"} "__pawsh_ready")
  else
    __pawsh_pc="${PROMPT_COMMAND:-}"
    while [[ "$__pawsh_pc" == [[:space:]\;]* ]]; do __pawsh_pc="${__pawsh_pc#?}"; done
    while [[ "$__pawsh_pc" == *[[:space:]\;] ]]; do __pawsh_pc="${__pawsh_pc%?}"; done
    if [[ -n "$__pawsh_pc" ]]; then
      PROMPT_COMMAND="__pawsh_precmd
${__pawsh_pc}
__pawsh_ready"
    else
      PROMPT_COMMAND="__pawsh_precmd
__pawsh_ready"
    fi
    unset __pawsh_pc
  fi
  builtin trap '__pawsh_preexec' DEBUG
fi"#
            }
            Self::Zsh => {
                r#"if [[ -o interactive && -z "${__pawsh_osc133_loaded:-}" ]]; then
  __pawsh_osc133_loaded=1
  __pawsh_initialized=0
  __pawsh_precmd() {
    local ec=$?
    if [[ "$__pawsh_initialized" == "1" ]]; then
      builtin printf '\e]133;D;%s\a' "$ec"
    fi
    __pawsh_initialized=1
    builtin printf '\e]7;file://%s%s\a\e]133;A\a' "${HOST:-localhost}" "$PWD"
  }
  __pawsh_preexec() {
    builtin printf '\e]133;C\a'
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd __pawsh_precmd
  add-zsh-hook preexec __pawsh_preexec
  if [[ "$PROMPT" != *"133;B"* ]]; then
    PROMPT="${PROMPT}%{\e]133;B\a%}"
  fi
fi"#
            }
            Self::Fish => {
                r"if status is-interactive; and not set -q __pawsh_osc133_loaded
  set -g __pawsh_osc133_loaded 1
  function __pawsh_postexec --on-event fish_postexec
    printf '\e]133;D;%d\a' $status
  end
  function __pawsh_prompt --on-event fish_prompt
    printf '\e]7;file://%s%s\a\e]133;A\a' (hostname) $PWD
  end
  function __pawsh_preexec --on-event fish_preexec
    printf '\e]133;C\a'
  end
end"
            }
            Self::PowerShell => {
                r#"if (-not $global:__pawshOsc133Loaded) {
  $global:__pawshOsc133Loaded = $true
  $global:__pawshOriginalPrompt = $function:prompt
  $global:__pawshPromptReady = $false
  $global:__pawshHasReadLineHook = $false
  $global:__pawshCmdExecuted = $false
  $global:__pawshLastError = if ($global:Error.Count -gt 0) { $global:Error[0] } else { $null }
  function global:prompt {
    $ok = $?
    $lastCode = $global:LASTEXITCODE
    $curErr = if ($global:Error.Count -gt 0) { $global:Error[0] } else { $null }
    $isNewPsErr = ($null -ne $curErr) -and (-not [object]::ReferenceEquals($curErr, $global:__pawshLastError)) -and ($curErr.FullyQualifiedErrorId -notlike 'NativeCommand*')
    $global:__pawshLastError = $curErr
    $e = [char]27; $bel = [char]7
    $osc = ""
    if ($global:__pawshPromptReady -and (-not $global:__pawshHasReadLineHook -or $global:__pawshCmdExecuted)) {
      $ec = if ($ok) { 0 } elseif ($isNewPsErr) { 1 } elseif ($null -ne $lastCode -and $lastCode -ne 0) { $lastCode } else { 1 }
      $osc += "$e]133;D;$ec$bel"
    }
    $global:__pawshCmdExecuted = $false
    $global:__pawshPromptReady = $true
    if (-not $global:__pawshHasReadLineHook) {
      __pawshInstallReadLineHook
    }
    $loc = $executionContext.SessionState.Path.CurrentLocation
    if ($loc.Provider.Name -eq "FileSystem") {
      $osc += "$e]7;file:///$($loc.ProviderPath -replace '\\','/')$bel"
    }
    $osc += "$e]133;A$bel"
    [Console]::Write($osc)
    $global:LASTEXITCODE = $lastCode
    $inner = if ($global:__pawshOriginalPrompt) { & $global:__pawshOriginalPrompt } else { "PS $($loc.Path)> " }
    $global:LASTEXITCODE = $lastCode
    "$inner$e]133;B$bel"
  }
  function global:__pawshInstallReadLineHook {
    if ($global:__pawshHasReadLineHook) { return }
    if (Test-Path Function:\PSConsoleHostReadLine) {
      $global:__pawshHasReadLineHook = $true
      $global:__pawshOriginalReadLine = $function:PSConsoleHostReadLine
      function global:PSConsoleHostReadLine {
        $line = & $global:__pawshOriginalReadLine
        if (-not [string]::IsNullOrWhiteSpace($line)) {
          $global:__pawshCmdExecuted = $true
          [Console]::Write("$([char]27)]133;C$([char]7)")
        }
        return $line
      }
    }
  }
  __pawshInstallReadLineHook
}"#
            }
        }
    }
}

/// Persisted configuration stored under `[plugins.settings."pawsh.command_blocks"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandBlocksConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub show_gutter: bool,
    #[serde(default = "default_true")]
    pub show_exit_code: bool,
    #[serde(default = "default_true")]
    pub show_duration: bool,
    #[serde(default = "default_true")]
    pub show_timestamp: bool,
    #[serde(default = "default_true")]
    pub show_copy_actions: bool,
    #[serde(default = "default_true")]
    pub show_running_indicator: bool,
}

impl Default for CommandBlocksConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            show_gutter: true,
            show_exit_code: true,
            show_duration: true,
            show_timestamp: true,
            show_copy_actions: true,
            show_running_indicator: true,
        }
    }
}

impl CommandBlocksConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Semantic severity for the most recent shell auto-configure feedback banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoConfigFeedbackKind {
    Success,
    Info,
    Error,
}

/// Last auto-configure / remove action feedback displayed inside the settings tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoConfigFeedback {
    pub kind: AutoConfigFeedbackKind,
    pub report: AutoConfigureReport,
    pub was_remove: bool,
}

/// Plugin-private UI messages routed through [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandBlocksMessage {
    SetEnabled(bool),
    SetShowGutter(bool),
    SetShowExitCode(bool),
    SetShowDuration(bool),
    SetShowTimestamp(bool),
    SetShowCopyActions(bool),
    SetShowRunningIndicator(bool),
    SelectShell(ShellKind),
    CopyShellSnippet(ShellKind),
    AutoConfigureShell(ShellKind),
    AutoConfigureAllDetected,
    RemoveShellIntegration(ShellKind),
    RefreshShellProfiles,
    OpenNewLocalTab,
    ResetDefaults,
}

/// Shared state between `CommandBlocksPlugin` and `CommandBlocksUiPlugin`.
#[derive(Clone, Debug)]
pub struct CommandBlocksState {
    pub active: bool,
    pub config: CommandBlocksConfig,
    pub selected_shell: ShellKind,
    pub last_copied_shell: Option<ShellKind>,
    pub profiles_scanned: bool,
    pub profile_targets: Vec<ShellProfileTarget>,
    pub last_feedback: Option<AutoConfigFeedback>,
    pub latest_block_by_session: HashMap<SessionId, (CommandBlockId, Osc133Marker)>,
}

impl Default for CommandBlocksState {
    fn default() -> Self {
        Self {
            active: false,
            config: CommandBlocksConfig::default(),
            selected_shell: default_platform_shell(),
            last_copied_shell: None,
            profiles_scanned: false,
            profile_targets: Vec::new(),
            last_feedback: None,
            latest_block_by_session: HashMap::new(),
        }
    }
}

impl CommandBlocksState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = CommandBlocksConfig::from_toml(raw_config);
        self.active = true;
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.profiles_scanned = false;
        self.profile_targets.clear();
        self.last_feedback = None;
        self.latest_block_by_session.clear();
    }

    pub fn refresh_profiles_with(&mut self, env: &ShellProfileEnv) {
        self.profile_targets = discover_all_targets(env);
        self.profiles_scanned = true;
    }

    pub fn targets_for_shell(&self, shell: ShellKind) -> Vec<&ShellProfileTarget> {
        self.profile_targets
            .iter()
            .filter(|t| t.shell == shell)
            .collect()
    }

    pub fn aggregate_shell_status(&self, shell: ShellKind) -> ProfileIntegrationStatus {
        let targets = self.targets_for_shell(shell);
        if targets.is_empty() {
            return ProfileIntegrationStatus::FileMissing;
        }
        if targets
            .iter()
            .any(|t| t.status == ProfileIntegrationStatus::Outdated)
        {
            return ProfileIntegrationStatus::Outdated;
        }
        if targets
            .iter()
            .all(|t| t.status == ProfileIntegrationStatus::Configured)
        {
            return ProfileIntegrationStatus::Configured;
        }
        if targets.iter().all(|t| t.status.is_configured())
            && targets
                .iter()
                .any(|t| t.status == ProfileIntegrationStatus::ManualDetected)
        {
            return ProfileIntegrationStatus::ManualDetected;
        }
        if targets
            .iter()
            .any(|t| t.status == ProfileIntegrationStatus::NotConfigured)
        {
            return ProfileIntegrationStatus::NotConfigured;
        }
        ProfileIntegrationStatus::FileMissing
    }

    /// Returns `(configured_shells, total_detected_shells)` counting unique detected [`ShellKind`]s.
    pub fn detected_summary(&self) -> (usize, usize) {
        let mut detected_shells = HashSet::new();
        for target in &self.profile_targets {
            if target.shell_detected {
                detected_shells.insert(target.shell);
            }
        }
        let configured = detected_shells
            .iter()
            .filter(|&&shell| {
                self.profile_targets
                    .iter()
                    .filter(|t| t.shell == shell && t.shell_detected)
                    .all(|t| t.status.is_configured())
            })
            .count();
        (configured, detected_shells.len())
    }

    pub fn record_block_event(
        &mut self,
        session_id: SessionId,
        block_id: CommandBlockId,
        marker: Osc133Marker,
    ) {
        self.latest_block_by_session
            .insert(session_id, (block_id, marker));
    }

    pub fn forget_session(&mut self, session_id: SessionId) {
        self.latest_block_by_session.remove(&session_id);
    }
}

pub(crate) const fn default_platform_shell() -> ShellKind {
    #[cfg(target_os = "windows")]
    {
        ShellKind::PowerShell
    }
    #[cfg(target_os = "macos")]
    {
        ShellKind::Zsh
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        ShellKind::Bash
    }
}

/// Formats a process exit code for display.
///
/// Standard POSIX/Win32 decimal codes (`0`, `1`, `127`, `-1`, `3010`) stay decimal, while
/// large negative 32-bit Windows HRESULT / NTSTATUS values (`code <= -0x10000`, e.g.
/// `-1978335188` -> `0x8A15002C`, `-1073741510` -> `0xC000013A`) format as uppercase hex.
pub fn format_exit_code(code: i32) -> String {
    if code <= -0x1_0000 {
        format!("0x{:08X}", code.cast_unsigned())
    } else {
        code.to_string()
    }
}

/// Formats live elapsed execution time for an actively running command in whole seconds
/// (`0s`, `5s`, `1m 05s`, `1h 02m 05s`).
pub fn format_running_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1_000;
    if total_secs < 60 {
        format!("{total_secs}s")
    } else if total_secs < 3_600 {
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}m {secs:02}s")
    } else {
        let hours = total_secs / 3_600;
        let mins = (total_secs % 3_600) / 60;
        let secs = total_secs % 60;
        format!("{hours}h {mins:02}m {secs:02}s")
    }
}

/// Formats a Unix millisecond timestamp as `HH:MM:SS` in the specified [`jiff::tz::TimeZone`].
pub fn format_hms_in_tz(unix_ms: u64, tz: &jiff::tz::TimeZone) -> String {
    let Some(dt) = i64::try_from(unix_ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|ts| tz.to_datetime(ts))
    else {
        return format_utc_hms(unix_ms);
    };
    format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second())
}

/// Formats a Unix millisecond timestamp as `HH:MM:SS` in the host's local system timezone.
pub fn format_local_hms(unix_ms: u64) -> String {
    format_hms_in_tz(unix_ms, &jiff::tz::TimeZone::system())
}

/// Formats a Unix millisecond timestamp as compact UTC `HH:MM:SS`.
pub fn format_utc_hms(unix_ms: u64) -> String {
    let day_secs = (unix_ms / 1_000) % 86_400;
    let hours = day_secs / 3_600;
    let mins = (day_secs % 3_600) / 60;
    let secs = day_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}
