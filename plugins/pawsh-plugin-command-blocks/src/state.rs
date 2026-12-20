//! Configuration, runtime state, formatting helpers, and OSC 133 shell integration snippets
//! for `pawsh.command_blocks`.

use pawsh_core::{CommandBlockId, Osc133Marker, SessionId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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
                r#"# Pawsh OSC 133 Command Blocks & OSC 7 CWD (Bash)
__pawsh_preexec() { printf '\e]133;C\a'; }
__pawsh_precmd() {
  local ec=$?
  printf '\e]133;D;%s\a\e]7;file://%s%s\a\e]133;A\a' "$ec" "$HOSTNAME" "$PWD"
}
trap '__pawsh_preexec' DEBUG
PROMPT_COMMAND="__pawsh_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
PS1="${PS1}\[\e]133;B\a\]""#
            }
            Self::Zsh => {
                r#"# Pawsh OSC 133 Command Blocks & OSC 7 CWD (Zsh)
__pawsh_precmd() {
  local ec=$?
  print -Pn "\e]133;D;${ec}\a\e]7;file://${HOST}${PWD}\a\e]133;A\a"
}
__pawsh_preexec() { print -Pn "\e]133;C\a"; }
autoload -Uz add-zsh-hook
add-zsh-hook precmd __pawsh_precmd
add-zsh-hook preexec __pawsh_preexec
PROMPT="${PROMPT}%{\e]133;B\a%}""#
            }
            Self::Fish => {
                r"# Pawsh OSC 133 Command Blocks & OSC 7 CWD (Fish)
function __pawsh_prompt --on-event fish_prompt
  printf '\e]133;D;%d\a\e]7;file://%s%s\a\e]133;A\a' $status (hostname) $PWD
end
function __pawsh_preexec --on-event fish_preexec
  printf '\e]133;C\a'
end"
            }
            Self::PowerShell => {
                r#"# Pawsh OSC 133 Command Blocks & OSC 7 CWD (PowerShell)
function global:prompt {
  $ec = if ($?) { 0 } else { if ($LASTEXITCODE) { $LASTEXITCODE } else { 1 } }
  $e = [char]27; $bel = [char]7
  $loc = $executionContext.SessionState.Path.CurrentLocation.ProviderPath
  "$e]133;D;$ec$bel$e]7;file:///$($loc -replace '\\','/')$bel$e]133;A$belPS $loc>$e]133;B$bel "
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
    ResetDefaults,
}

/// Shared state between `CommandBlocksPlugin` and `CommandBlocksUiPlugin`.
#[derive(Clone, Debug)]
pub struct CommandBlocksState {
    pub active: bool,
    pub config: CommandBlocksConfig,
    pub selected_shell: ShellKind,
    pub last_copied_shell: Option<ShellKind>,
    pub latest_block_by_session: HashMap<SessionId, (CommandBlockId, Osc133Marker)>,
}

impl Default for CommandBlocksState {
    fn default() -> Self {
        Self {
            active: false,
            config: CommandBlocksConfig::default(),
            selected_shell: default_platform_shell(),
            last_copied_shell: None,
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
        self.latest_block_by_session.clear();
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

const fn default_platform_shell() -> ShellKind {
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

/// Formats command runtime cleanly (`0ms`, `12ms`, `2.4s`, `1m 05s`, `1h 02m`).
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        let secs = ms as f64 / 1_000.0;
        if secs < 10.0 {
            format!("{secs:.1}s")
        } else {
            format!("{secs:.0}s")
        }
    } else if ms < 3_600_000 {
        let total_secs = ms / 1_000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}m {secs:02}s")
    } else {
        let total_mins = ms / 60_000;
        let hours = total_mins / 60;
        let mins = total_mins % 60;
        format!("{hours}h {mins:02}m")
    }
}

/// Formats a Unix millisecond timestamp as compact UTC `HH:MM:SS` with zero extra crate dependencies.
pub fn format_utc_hms(unix_ms: u64) -> String {
    let day_secs = (unix_ms / 1_000) % 86_400;
    let hours = day_secs / 3_600;
    let mins = (day_secs % 3_600) / 60;
    let secs = day_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}
