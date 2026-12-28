//! Per-host SSH remote shell-integration bootstrap (`inject_memory` and `install_remote`).
//!
//! - [`RemotePromptDetector`]: prompt-readiness & safety gate that lets MOTD/banners display
//!   untouched, skips injection if native OSC 133 (`133;A`/`133;B`) is already present, aborts
//!   safely on alternate-screen TUIs / password / 2FA / confirmation / appliance prompts, and
//!   triggers cleanly once the remote interactive prompt settles (or after a bounded quiet
//!   fallback for custom/empty prompts).
//! - `InjectMemory`: transmits a leading-space, short-line (`<= 512` B header, `76`-char base64
//!   lines, safely below macOS `MAX_CANON = 1024` and Linux `N_TTY_BUF_SIZE = 4096`) POSIX
//!   bootstrap over the interactive channel with zero remote files and zero exec channels.
//!   Line 0 emits an in-band ready ack (`PAWSH_R_<nonce>`) and enters a pure-POSIX
//!   `while IFS= read -r` loop so remaining chunks stream via [`BootstrapStreamSender`] only once
//!   the remote shell is actively draining stdin. Detects `zsh`/`bash` at runtime, preserves user
//!   `PROMPT_COMMAND` (string, multiline, comments, `&`, Bash 5.1+ arrays), `DEBUG` traps, `PS1`,
//!   `set -u` / `set -e`, avoids Debian root history pollution, and cleanly drains + no-ops on
//!   `sh`/`dash`/`ash`.
//! - `InstallRemote`: detects the remote login shell (`bash`, `zsh`, `fish`, `PosixOther`, or
//!   `Unsupported`) and atomically installs `~/.config/pawsh/shell-integration.sh` (and
//!   `shell-integration.fish` for Fish) with `0700`/`0600` permissions over a dedicated SSH `exec`
//!   channel before starting the interactive shell, then sources the matching script once ready
//!   (skipping unsupported shells cleanly and surfacing explicit bilingual warnings on install error).
//! - [`BootstrapEchoFilter`]: bounded, timeout-aware, ANSI/SGR and Readline line-wrap tolerant
//!   stream filter that strips ONLY the echoed bootstrap sequence delimited by `PAWSH_S_<nonce>`
//!   .. `PAWSH_E_<nonce>\r?\n` (plus `PAWSH_R_<nonce>` on `stty -echo` links) while preserving MOTD
//!   and prompts.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Maximum bytes buffered while searching for the echoed bootstrap sequence before flushing safely.
const MAX_ECHO_FILTER_BUFFER_BYTES: usize = 32 * 1024;
/// Maximum duration the echo filter remains active after sending the bootstrap header (refreshed
/// on `PAWSH_R_<nonce>` and streaming progress so high-RTT links never time out mid-stream).
pub(crate) const BOOTSTRAP_ECHO_FILTER_TIMEOUT: Duration = Duration::from_secs(6);
/// Maximum base64 payload characters per line (RFC 2045 standard; natively accepted by GNU/BusyBox
/// `base64 -d`, macOS/BSD `base64 -D`, and `openssl base64 -d` without `-A`).
pub const BOOTSTRAP_BASE64_LINE_WIDTH: usize = 76;
/// Maximum bytes per subsequent chunk transmitted by [`BootstrapStreamSender`] (comfortably below
/// macOS `TTYHOG = 1024` and Linux `N_TTY_BUF_SIZE = 4096`).
pub const BOOTSTRAP_MAX_CHUNK_BYTES: usize = 384;
/// Pacing interval between streamed payload chunks once `PAWSH_R_<nonce>` has been observed.
const BOOTSTRAP_CHUNK_PACE: Duration = Duration::from_millis(5);
/// Maximum time [`BootstrapStreamSender`] waits for `PAWSH_R_<nonce>` before aborting body chunks
/// (generous for high-RTT VPS links and slow `.bashrc`/`.zshrc` startups while still preventing
/// non-POSIX remote menus from ever receiving raw base64 lines).
const BOOTSTRAP_READY_WAIT_TIMEOUT: Duration = Duration::from_secs(8);

/// Short settle window after detecting a recognized interactive shell prompt (`# `, `$ `, `% `,
/// `❯ `, `➜ `, etc.) before transmitting the bootstrap header.
const PROMPT_SETTLE_DELAY: Duration = Duration::from_millis(60);
/// Settle window when a non-empty custom prompt line (without trailing newline) goes quiet.
const CUSTOM_PROMPT_IDLE_DELAY: Duration = Duration::from_millis(200);
/// Fallback idle window when remote output ended on a newline (e.g. MOTD followed by quiet shell
/// or slow rc init) before transmitting the bootstrap header.
const NEWLINE_IDLE_FALLBACK_DELAY: Duration = Duration::from_millis(650);
/// Fallback deadline if the remote shell produces zero output at all (e.g. empty `PS1=""`).
const SILENT_START_FALLBACK_DELAY: Duration = Duration::from_millis(1_500);
/// Maximum tail bytes retained in [`RemotePromptDetector`] for cross-chunk OSC/CSI detection.
const MAX_PROMPT_RAW_TAIL_BYTES: usize = 2_048;
/// Maximum visible characters tracked on the current line in [`RemotePromptDetector`].
const MAX_PROMPT_LINE_CHARS: usize = 512;

/// Remote installation path relative to `${XDG_CONFIG_HOME:-$HOME/.config}` for Bash/Zsh.
pub const REMOTE_INSTALL_SUBPATH: &str = "pawsh/shell-integration.sh";
/// Remote installation path relative to `${XDG_CONFIG_HOME:-$HOME/.config}` for Fish.
pub const REMOTE_FISH_INSTALL_SUBPATH: &str = "pawsh/shell-integration.fish";
/// Marker line emitted on stdout by remote shell probes / install commands.
pub const REMOTE_SHELL_PROBE_MARKER: &str = "__PAWSH_SHELL__=";

/// Classification of the remote host's interactive login shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteShellKind {
    Bash,
    Zsh,
    Fish,
    /// Other POSIX-compatible shell (`sh`, `dash`, `ash`, `busybox`, `ksh`, `mksh`).
    PosixOther,
    /// Non-POSIX, restricted, or appliance shell (`csh`, `tcsh`, `nologin`, `rbash`, etc.).
    Unsupported,
}

impl RemoteShellKind {
    /// Classifies a shell path or basename (e.g. `/bin/bash`, `-bash`, `/usr/bin/fish`).
    pub fn from_shell_path(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::PosixOther;
        }
        let base = trimmed
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(trimmed)
            .trim_start_matches('-')
            .to_ascii_lowercase();
        match base.as_str() {
            "bash" | "bash.exe" => Self::Bash,
            "zsh" | "zsh.exe" => Self::Zsh,
            "fish" | "fish.exe" => Self::Fish,
            "sh" | "dash" | "ash" | "busybox" | "ksh" | "ksh93" | "mksh" | "pdksh" => {
                Self::PosixOther
            }
            _ => Self::Unsupported,
        }
    }

    /// Returns `true` when this shell supports Pawsh's full OSC 133/7/1337 integration hooks.
    #[inline]
    pub const fn supports_osc133_injection(self) -> bool {
        matches!(self, Self::Bash | Self::Zsh | Self::Fish)
    }
}

/// Read-only POSIX `sh` one-shot probe reporting the remote user's login shell via
/// `__PAWSH_SHELL__=<path>`. Contains no single quotes or `!` inside the body so it executes
/// cleanly under `bash`, `zsh`, `dash`, `ash`, `fish`, `csh`, and `tcsh`.
pub const REMOTE_SHELL_PROBE_CMD: &str = r#"sh -c 's="${SHELL:-}"; if [ -z "$s" ] && command -v getent >/dev/null 2>&1; then s=$(getent passwd "$(id -un 2>/dev/null)" 2>/dev/null | cut -d: -f7); fi; if [ -z "$s" ] && [ -r /etc/passwd ]; then u=$(id -un 2>/dev/null); [ -n "$u" ] && s=$(awk -F: -v u="$u" "\$1==u{print \$7; exit}" /etc/passwd 2>/dev/null); fi; printf "__PAWSH_SHELL__=%s\n" "$s"'"#;

/// Parses stdout containing a `__PAWSH_SHELL__=<path>` marker line into a [`RemoteShellKind`].
pub fn parse_remote_shell_probe_stdout(stdout: &[u8]) -> Option<RemoteShellKind> {
    let text = String::from_utf8_lossy(stdout);
    let mut found = None;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some(shell_path) = line.strip_prefix(REMOTE_SHELL_PROBE_MARKER) else {
            continue;
        };
        if shell_path.chars().any(char::is_control) {
            continue;
        }
        found = Some(RemoteShellKind::from_shell_path(shell_path));
    }
    found
}

/// Compact, self-contained POSIX-parseable remote shell integration script supporting `zsh`
/// and `bash` (gracefully no-oping on other POSIX shells such as `sh`/`dash`/`ash`).
///
/// Key guarantees:
/// - Zero top-level `return` statements (works identically under `eval` and `. file`).
/// - Guards re-entry with non-exported `__pawsh_osc133_loaded` (never blocked when local
///   `PAWSH_SHELL_INTEGRATION=1` leaks via SSH `SendEnv *` / `AcceptEnv *` or nested shells),
///   while still honoring explicit `PAWSH_DISABLE_SHELL_INTEGRATION` opt-out and exporting
///   `PAWSH_SHELL_INTEGRATION=1` once hooks activate.
/// - Safe under `set -u` (`nounset`) and `set -e` (`errexit`) in both Bash and Zsh.
/// - Preserves existing Bash `DEBUG` traps and `PROMPT_COMMAND` (string, multiline, trailing
///   semicolon, `# comments`, background `&`, and Bash 5.1+ arrays via newline joining).
/// - Cleans up Debian root / unset-`HISTCONTROL` bootstrap history entry safely (only if
///   `history 1` literally contains `PAWSH_S_`).
pub const REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT: &str = r#"# Pawsh remote SSH shell integration (zsh / bash)
case "${PAWSH_DISABLE_SHELL_INTEGRATION:-}" in
  1|[Tt][Rr][Uu][Ee]|[Yy][Ee][Ss]|[Oo][Nn]) __pawsh_skip=1 ;;
  *) __pawsh_skip=0 ;;
esac
if [ "$__pawsh_skip" = "0" ] && [ -z "${__pawsh_osc133_loaded:-}" ]; then
  if [ -n "${ZSH_VERSION:-}" ]; then
    eval '
if [[ -o interactive ]]; then
  export PAWSH_SHELL_INTEGRATION=1
  __pawsh_osc133_loaded=1
  __pawsh_initialized=0
  __pawsh_cmd_executed=0
  __pawsh_last_ec=0
  __pawsh_urlencode() {
    emulate -L zsh
    local LC_ALL=C
    local input="${1:-}"
    local len=${#input} out="" i ch ord hex
    for (( i = 1; i <= len; i++ )); do
      ch="${input[i]}"
      case "$ch" in
        [a-zA-Z0-9./_~:-]) out+="$ch" ;;
        *)
          builtin printf -v ord "%d" "'"'"'$ch"
          builtin printf -v hex "%%%02X" "$(( ord & 255 ))"
          out+="$hex"
          ;;
      esac
    done
    REPLY="$out"
  }
  __pawsh_b64encode() {
    emulate -L zsh
    local LC_ALL=C
    local alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    local input="${1:-}"
    local len=${#input} i=1 b0 b1 b2 o0 o1 o2 o3 out=""
    while (( i <= len )); do
      builtin printf -v b0 "%d" "'"'"'${input[i]}"
      b0=$(( b0 & 255 ))
      if (( i + 1 <= len )); then
        builtin printf -v b1 "%d" "'"'"'${input[i+1]}"
        b1=$(( b1 & 255 ))
      else
        b1=-1
      fi
      if (( i + 2 <= len )); then
        builtin printf -v b2 "%d" "'"'"'${input[i+2]}"
        b2=$(( b2 & 255 ))
      else
        b2=-1
      fi
      o0=$(( (b0 >> 2) + 1 ))
      if (( b1 < 0 )); then
        o1=$(( ((b0 & 3) << 4) + 1 ))
        out+="${alphabet[o0]}${alphabet[o1]}=="
      elif (( b2 < 0 )); then
        o1=$(( (((b0 & 3) << 4) | (b1 >> 4)) + 1 ))
        o2=$(( ((b1 & 15) << 2) + 1 ))
        out+="${alphabet[o0]}${alphabet[o1]}${alphabet[o2]}="
      else
        o1=$(( (((b0 & 3) << 4) | (b1 >> 4)) + 1 ))
        o2=$(( (((b1 & 15) << 2) | (b2 >> 6)) + 1 ))
        o3=$(( (b2 & 63) + 1 ))
        out+="${alphabet[o0]}${alphabet[o1]}${alphabet[o2]}${alphabet[o3]}"
      fi
      i=$(( i + 3 ))
    done
    REPLY="$out"
  }
  pawsh_set_user_var() {
    emulate -L zsh
    local key="${1:-}" val="${2:-}"
    [[ -n "$key" ]] || return 0
    local REPLY=""
    __pawsh_b64encode "$val"
    builtin printf "\033]1337;SetUserVar=%s=%s\007" "$key" "$REPLY"
  }
  __pawsh_precmd() {
    local __pawsh_ec=$?
    emulate -L zsh
    __pawsh_last_ec=$__pawsh_ec
    if [[ "${__pawsh_initialized:-0}" == "1" ]]; then
      if [[ "${__pawsh_cmd_executed:-0}" == "1" ]]; then
        builtin printf "\033]133;D;%s\007" "$__pawsh_ec"
      fi
      __pawsh_cmd_executed=0
    else
      __pawsh_initialized=1
      if [[ "${__pawsh_bc:-0}" == "1" ]]; then
        __pawsh_bc=0
        builtin printf "\r\033[2K"
      fi
      builtin printf "\033]1337;SetUserVar=pawsh_shell=enNo\007"
      if [[ -n "${USER:-}" ]]; then pawsh_set_user_var "pawsh_user" "$USER"; fi
      if [[ -n "${HOST:-}" ]]; then pawsh_set_user_var "pawsh_host" "$HOST"; fi
    fi
    local REPLY=""
    __pawsh_urlencode "${PWD:-}"
    builtin printf "\033]7;file://%s%s\007\033]133;A\007" "${HOST:-localhost}" "$REPLY"
    return $__pawsh_ec
  }
  __pawsh_post_precmd() {
    emulate -L zsh
    if [[ "${PROMPT:-}" != *"]133;B"* ]]; then
      local __pawsh_b=""
      builtin printf -v __pawsh_b "\033]133;B\007"
      PROMPT="${PROMPT:-}%{${__pawsh_b}%}"
    fi
    return "${__pawsh_last_ec:-0}"
  }
  __pawsh_preexec() {
    emulate -L zsh
    __pawsh_cmd_executed=1
    builtin printf "\033]133;C\007"
  }
  typeset -ga precmd_functions preexec_functions
  precmd_functions=(__pawsh_precmd "${(@)precmd_functions:#__pawsh_precmd}")
  precmd_functions=("${(@)precmd_functions:#__pawsh_post_precmd}" __pawsh_post_precmd)
  if builtin autoload -Uz add-zsh-hook 2>/dev/null && (( $+functions[add-zsh-hook] )); then
    add-zsh-hook preexec __pawsh_preexec || true
  else
    preexec_functions=("${(@)preexec_functions:#__pawsh_preexec}" __pawsh_preexec)
  fi
fi
'
  elif [ -n "${BASH_VERSION:-}" ]; then
    eval '
if [[ $- == *i* ]]; then
  export PAWSH_SHELL_INTEGRATION=1
  __pawsh_osc133_loaded=1
  __pawsh_initialized=0
  __pawsh_at_prompt=0
  __pawsh_cmd_executed=0
  __pawsh_last_ec=0
  __pawsh_urlencode() {
    local LC_ALL=C
    local input="${1:-}" out="" i ch ord hex
    local len=${#input}
    for (( i = 0; i < len; i++ )); do
      ch="${input:i:1}"
      case "$ch" in
        [a-zA-Z0-9./_~:-]) out+="$ch" ;;
        *)
          builtin printf -v ord "%d" "'"'"'$ch"
          builtin printf -v hex "%%%02X" "$(( ord & 255 ))"
          out+="$hex"
          ;;
      esac
    done
    __PAWSH_URLENC="$out"
  }
  __pawsh_b64encode() {
    local LC_ALL=C
    local alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    local input="${1:-}" i=0 b0 b1 b2 o0 o1 o2 o3 out=""
    local len=${#input}
    while (( i < len )); do
      builtin printf -v b0 "%d" "'"'"'${input:i:1}"
      b0=$(( b0 & 255 ))
      if (( i + 1 < len )); then
        builtin printf -v b1 "%d" "'"'"'${input:i+1:1}"
        b1=$(( b1 & 255 ))
      else
        b1=-1
      fi
      if (( i + 2 < len )); then
        builtin printf -v b2 "%d" "'"'"'${input:i+2:1}"
        b2=$(( b2 & 255 ))
      else
        b2=-1
      fi
      o0=$(( b0 >> 2 ))
      if (( b1 < 0 )); then
        o1=$(( (b0 & 3) << 4 ))
        out+="${alphabet:o0:1}${alphabet:o1:1}=="
      elif (( b2 < 0 )); then
        o1=$(( ((b0 & 3) << 4) | (b1 >> 4) ))
        o2=$(( (b1 & 15) << 2 ))
        out+="${alphabet:o0:1}${alphabet:o1:1}${alphabet:o2:1}="
      else
        o1=$(( ((b0 & 3) << 4) | (b1 >> 4) ))
        o2=$(( ((b1 & 15) << 2) | (b2 >> 6) ))
        o3=$(( b2 & 63 ))
        out+="${alphabet:o0:1}${alphabet:o1:1}${alphabet:o2:1}${alphabet:o3:1}"
      fi
      i=$(( i + 3 ))
    done
    __PAWSH_B64="$out"
  }
  pawsh_set_user_var() {
    local key="${1:-}" val="${2:-}"
    if [[ -z "$key" ]]; then return 0; fi
    __pawsh_b64encode "$val"
    builtin printf "\033]1337;SetUserVar=%s=%s\007" "$key" "${__PAWSH_B64:-}"
  }
  __pawsh_orig_debug_trap=""
  __pawsh_trap_line="$(builtin trap -p DEBUG 2>/dev/null || true)"
  if [[ -n "$__pawsh_trap_line" && "$__pawsh_trap_line" != *__pawsh_preexec* ]]; then
    builtin printf -v __pawsh_sq "\047"
    __pawsh_orig_debug_trap="${__pawsh_trap_line#trap -- ${__pawsh_sq}}"
    __pawsh_orig_debug_trap="${__pawsh_orig_debug_trap%${__pawsh_sq} DEBUG}"
    __pawsh_orig_debug_trap="${__pawsh_orig_debug_trap//${__pawsh_sq}\\${__pawsh_sq}${__pawsh_sq}/${__pawsh_sq}}"
    unset __pawsh_sq
  fi
  unset __pawsh_trap_line
  __pawsh_preexec() {
    if [[ "${__pawsh_at_prompt:-0}" == "1" ]]; then
      case "${BASH_COMMAND:-}" in
        __pawsh_precmd*|__pawsh_ready*) ;;
        *)
          __pawsh_at_prompt=0
          __pawsh_cmd_executed=1
          builtin printf "\033]133;C\007"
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
        builtin printf "\033]133;D;%s\007" "$__pawsh_last_ec"
      fi
      __pawsh_cmd_executed=0
    else
      __pawsh_initialized=1
      if [[ "${__pawsh_bc:-0}" == "1" ]]; then
        __pawsh_bc=0
        builtin printf "\r\033[2K"
      fi
      builtin printf "\033]1337;SetUserVar=pawsh_shell=YmFzaA==\007"
      if [[ -n "${USER:-}" ]]; then pawsh_set_user_var "pawsh_user" "$USER"; fi
      if [[ -n "${HOSTNAME:-}" ]]; then pawsh_set_user_var "pawsh_host" "$HOSTNAME"; fi
    fi
    __pawsh_urlencode "${PWD:-}"
    builtin printf "\033]7;file://%s%s\007\033]133;A\007" "${HOSTNAME:-localhost}" "${__PAWSH_URLENC:-${PWD:-}}"
    return $__pawsh_last_ec
  }
  __pawsh_ready() {
    if [[ "${PS1:-}" != *"]133;B"* ]]; then
      PS1="${PS1:-}\[\033]133;B\007\]"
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
  __pawsh_h="$(builtin history 1 2>/dev/null || true)"
  if [[ "$__pawsh_h" == *"PAWSH_S_"* ]]; then
    __pawsh_h="${__pawsh_h#"${__pawsh_h%%[! ]*}"}"
    __pawsh_h="${__pawsh_h%%[!0-9]*}"
    if [[ -n "$__pawsh_h" ]]; then builtin history -d "$__pawsh_h" 2>/dev/null || true; fi
  fi
  unset __pawsh_h
  builtin trap "__pawsh_preexec" DEBUG
fi
'
  fi
fi
unset __pawsh_skip
"#;

/// Compact, self-contained remote shell integration script for Fish (`fish` 3.x / 4.x).
/// Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar without
/// modifying `~/.config/fish/config.fish` or breaking custom `fish_prompt` functions.
pub const REMOTE_FISH_SHELL_INTEGRATION_SCRIPT: &str = r#"# Pawsh remote SSH shell integration for Fish
if status is-interactive
    set -l __pawsh_skip 0
    if set -q PAWSH_DISABLE_SHELL_INTEGRATION
        switch (string lower -- (string trim -- "$PAWSH_DISABLE_SHELL_INTEGRATION"))
            case 1 true yes on
                set __pawsh_skip 1
        end
    end
    if test "$__pawsh_skip" = "0"; and not set -q __pawsh_osc133_loaded
        set -gx PAWSH_SHELL_INTEGRATION 1
        set -g __pawsh_osc133_loaded 1
        set -g __pawsh_initialized 0
        set -g __pawsh_prompt_wrapped 0

        function __pawsh_return_status --argument-names code
            return $code
        end

        function pawsh_set_user_var --argument-names key val
            if test -z "$key"
                return 0
            end
            if type -q base64
                set -l encoded (printf '%s' "$val" | command base64 2>/dev/null | string join '')
                printf '\033]1337;SetUserVar=%s=%s\007' "$key" "$encoded"
            end
        end

        function __pawsh_emit_osc7
            set -l encoded_pwd (string replace -a '%2F' '/' -- (string escape --style=url -- "$PWD"))
            set -l host_name "$hostname"
            if test -z "$host_name"
                set host_name localhost
            end
            printf '\033]7;file://%s%s\007' "$host_name" "$encoded_pwd"
        end

        function __pawsh_on_postexec --on-event fish_postexec
            set -l last_status $status
            printf '\033]133;D;%d\007' $last_status
            return $last_status
        end

        function __pawsh_on_preexec --on-event fish_preexec
            printf '\033]133;C\007'
        end

        function __pawsh_on_prompt --on-event fish_prompt
            set -l last_status $status
            if test "$__pawsh_initialized" != "1"
                set -g __pawsh_initialized 1
                if set -q __pawsh_bc; and test "$__pawsh_bc" = "1"
                    set -e __pawsh_bc
                    printf '\r\033[2K'
                end
                printf '\033]1337;SetUserVar=pawsh_shell=ZmlzaA==\007'
                if set -q USER; and test -n "$USER"
                    pawsh_set_user_var pawsh_user "$USER"
                end
                if test -n "$hostname"
                    pawsh_set_user_var pawsh_host "$hostname"
                end
            end
            if test "$__pawsh_prompt_wrapped" != "1"; and functions -q fish_prompt; and not functions -q __pawsh_orig_fish_prompt
                set -g __pawsh_prompt_wrapped 1
                functions -c fish_prompt __pawsh_orig_fish_prompt
                function fish_prompt
                    set -l __pawsh_saved_status $status
                    __pawsh_return_status $__pawsh_saved_status
                    __pawsh_orig_fish_prompt
                    printf '\033]133;B\007'
                end
            end
            __pawsh_emit_osc7
            printf '\033]133;A\007'
            return $last_status
        end
    end
end
"#;

/// Standard RFC 4648 base64 encoder (pure Rust, zero external crate overhead).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied();
        let b2 = chunk.get(2).copied();

        out.push(TABLE[(b0 >> 2) as usize] as char);
        match (b1, b2) {
            (None, _) => {
                out.push(TABLE[((b0 & 0x03) << 4) as usize] as char);
                out.push('=');
                out.push('=');
            }
            (Some(v1), None) => {
                out.push(TABLE[(((b0 & 0x03) << 4) | (v1 >> 4)) as usize] as char);
                out.push(TABLE[((v1 & 0x0f) << 2) as usize] as char);
                out.push('=');
            }
            (Some(v1), Some(v2)) => {
                out.push(TABLE[(((b0 & 0x03) << 4) | (v1 >> 4)) as usize] as char);
                out.push(TABLE[(((v1 & 0x0f) << 2) | (v2 >> 6)) as usize] as char);
                out.push(TABLE[(v2 & 0x3f) as usize] as char);
            }
        }
    }
    out
}

/// Generates a compact alphanumeric per-session nonce used to delimit echoed bootstrap lines.
pub fn generate_bootstrap_nonce() -> String {
    let raw = uuid::Uuid::new_v4().as_u128();
    format!("{:016x}", (raw & 0xFFFF_FFFF_FFFF_FFFF) as u64)
}

/// Builds the leading-space, short-line in-memory remote bootstrap payload for `InjectMemory`.
///
/// Every line stays safely below macOS `MAX_CANON = 1024` and Linux `N_TTY_BUF_SIZE = 4096`:
/// - Line 0 (`<= 512` bytes): starts with a leading space (respecting `ignorespace` /
///   `HIST_IGNORE_SPACE`), prints `PAWSH_R_<nonce>` once actually executed by the remote shell,
///   reads base64 lines via POSIX `while IFS= read -r` until `# PAWSH_E_<nonce>` (bypassing
///   Readline/ZLE and avoiding `zsh` `nointeractivecomments` parse errors), and probes the base64
///   decoder against `</dev/null` so rejecting `-d` on older macOS/BSD never consumes pipe stdin.
/// - Body lines (`76` chars each): standard MIME-wrapped base64 decoded by GNU/BusyBox `base64 -d`,
///   macOS/BSD `base64 -D`, or `openssl base64 -d` (no `-A` required).
/// - Final line (`# PAWSH_E_<nonce>\n`): terminates the `read` loop and [`BootstrapEchoFilter`].
///
/// Writes zero files to the remote host and cleanly drains + no-ops on non-bash/zsh POSIX shells.
pub fn build_in_memory_bootstrap_command(nonce: &str) -> String {
    let b64 = encode_base64(REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes());
    let wrapped = wrap_ascii_lines(&b64, BOOTSTRAP_BASE64_LINE_WIDTH);
    format!(
        " : PAWSH_S_{nonce}; printf '%s%s\\n' 'PAWSH_R_' '{nonce}';__pawsh_s=\"$(while IFS= read -r l;do [ \"$l\" = '# PAWSH''_E_{nonce}' ]&&break;printf '%s\\n' \"$l\";done|tr -d '\\r'|if command base64 -d </dev/null 2>/dev/null;then command base64 -d;elif command base64 -D </dev/null 2>/dev/null;then command base64 -D;else command openssl base64 -d;fi 2>/dev/null)\";__pawsh_bc=1;[ -n \"${{BASH_VERSION:-}}${{ZSH_VERSION:-}}\" ]&&eval \"$__pawsh_s\" 2>/dev/null;unset __pawsh_s\n{wrapped}\n# PAWSH_E_{nonce}\n"
    )
}

/// Builds the leading-space, short-line in-memory remote bootstrap payload for Fish shells.
///
/// Uses Fish's native leading-space history suppression, `read -l` loop with `PAWSH_R_<nonce>`
/// ready ack, `</dev/null`-probed base64 decoder, and `... | source` (zero remote files).
pub fn build_fish_in_memory_bootstrap_command(nonce: &str) -> String {
    let b64 = encode_base64(REMOTE_FISH_SHELL_INTEGRATION_SCRIPT.as_bytes());
    let wrapped = wrap_ascii_lines(&b64, BOOTSTRAP_BASE64_LINE_WIDTH);
    format!(
        " true PAWSH_S_{nonce}; printf '%s%s\\n' 'PAWSH_R_' '{nonce}'; set -g __pawsh_bc 1; begin; while read -l l; test \"$l\" = '# PAWSH''_E_{nonce}'; and break; printf '%s\\n' \"$l\"; end; end | tr -d '\\r' | begin; if command base64 -d </dev/null 2>/dev/null; command base64 -d; else if command base64 -D </dev/null 2>/dev/null; command base64 -D; else; command openssl base64 -d; end; end 2>/dev/null | source\n{wrapped}\n# PAWSH_E_{nonce}\n"
    )
}

/// Wraps an ASCII string (such as RFC 4648 base64) into `\n`-delimited lines of at most `width` bytes.
fn wrap_ascii_lines(input: &str, width: usize) -> String {
    let chunk_len = width.max(1);
    let line_count = input.len().div_ceil(chunk_len);
    let mut out = String::with_capacity(input.len().saturating_add(line_count));
    for (idx, chunk) in input.as_bytes().chunks(chunk_len).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if let Ok(s) = std::str::from_utf8(chunk) {
            out.push_str(s);
        }
    }
    out
}

/// Splits a bootstrap command into PTY-safe chunks on line boundaries.
///
/// - `chunks[0]` is always the header line alone (`<= 512` bytes) so it fits safely inside a
///   remote kernel PTY input buffer while `.bashrc`/`.zshrc` executes.
/// - Any remaining lines are grouped into chunks of at most [`BOOTSTRAP_MAX_CHUNK_BYTES`] bytes
///   so streaming over an interactive PTY never overflows macOS `TTYHOG = 1024`.
pub fn split_bootstrap_chunks(command: &str) -> Vec<Vec<u8>> {
    let mut lines = command.split_inclusive('\n');
    let Some(first_line) = lines.next() else {
        return Vec::new();
    };

    let mut chunks = vec![first_line.as_bytes().to_vec()];
    let mut current = Vec::new();
    for line in lines {
        let bytes = line.as_bytes();
        if !current.is_empty()
            && current.len().saturating_add(bytes.len()) > BOOTSTRAP_MAX_CHUNK_BYTES
        {
            chunks.push(std::mem::take(&mut current));
        }
        current.extend_from_slice(bytes);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Paced, ready-ack-gated sender for multi-chunk remote shell-integration bootstrap commands.
///
/// Sends chunk 0 (the compact header line) once the remote prompt is ready, waits for
/// `PAWSH_R_<nonce>` (proving the remote shell entered `while read`), and then streams remaining
/// `<= 384`-byte chunks paced cleanly so remote PTY queues never overflow.
pub struct BootstrapStreamSender {
    chunks: VecDeque<Vec<u8>>,
    awaiting_ready: bool,
    next_send_at: Option<Instant>,
    abort_deadline: Instant,
}

impl BootstrapStreamSender {
    pub fn new(command: &str, now: Instant) -> Self {
        let chunks: VecDeque<Vec<u8>> = split_bootstrap_chunks(command).into_iter().collect();
        let awaiting_ready = chunks.len() > 1;
        Self {
            chunks,
            awaiting_ready,
            next_send_at: None,
            abort_deadline: now + BOOTSTRAP_READY_WAIT_TIMEOUT,
        }
    }

    /// Pops chunk 0 (` : PAWSH_S_<nonce>; ...`) for immediate transmission.
    pub fn take_initial_chunk(&mut self) -> Option<Vec<u8>> {
        self.chunks.pop_front()
    }

    /// Signals that the remote shell executed line 0 and emitted `PAWSH_R_<nonce>`.
    pub fn mark_ready(&mut self, now: Instant) {
        if self.awaiting_ready {
            self.awaiting_ready = false;
            if !self.chunks.is_empty() {
                self.next_send_at = Some(now);
            }
        }
    }

    /// Returns `true` while remaining payload chunks are still queued to be transmitted.
    #[inline]
    pub fn is_pending(&self) -> bool {
        !self.chunks.is_empty()
    }

    /// Returns the next timestamp at which [`Self::next_due_chunk`] should be polled.
    pub fn next_wakeup(&self) -> Option<Instant> {
        if self.chunks.is_empty() {
            return None;
        }
        if self.awaiting_ready {
            Some(self.abort_deadline)
        } else {
            self.next_send_at
        }
    }

    /// Pops the next chunk when due, or clears remaining chunks if `PAWSH_R_<nonce>` timed out.
    pub fn next_due_chunk(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.chunks.is_empty() {
            self.next_send_at = None;
            return None;
        }
        if self.awaiting_ready {
            if now >= self.abort_deadline {
                self.chunks.clear();
                self.awaiting_ready = false;
                self.next_send_at = None;
            }
            return None;
        }
        if let Some(due) = self.next_send_at
            && now < due
        {
            return None;
        }
        let chunk = self.chunks.pop_front();
        self.next_send_at = (!self.chunks.is_empty()).then_some(now + BOOTSTRAP_CHUNK_PACE);
        chunk
    }

    /// Discards any unsent payload chunks (e.g. if the echo filter timed out).
    pub fn cancel(&mut self) {
        self.chunks.clear();
        self.awaiting_ready = false;
        self.next_send_at = None;
    }
}

/// Builds the dedicated SSH `exec` command for `InstallRemote` that:
/// 1. Reports the remote user's login shell via `__PAWSH_SHELL__=<path>` on stdout.
/// 2. Atomically writes `${XDG_CONFIG_HOME:-$HOME/.config}/pawsh/shell-integration.sh` with
///    private `0700`/`0600` permissions using a `</dev/null`-probed base64 decoder (supporting
///    GNU/BusyBox `base64 -d`, macOS/BSD `base64 -D`, `openssl base64 -d`, `python3`, and `perl`).
/// 3. Also installs `shell-integration.fish` (`0600`) when Fish is the login shell or on `PATH`.
///
/// Contains no single quotes inside the `sh -c '...'` body so it runs cleanly under any login shell.
pub fn build_remote_install_exec_command() -> String {
    let posix_b64 = wrap_ascii_lines(
        &encode_base64(REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes()),
        BOOTSTRAP_BASE64_LINE_WIDTH,
    );
    let fish_b64 = wrap_ascii_lines(
        &encode_base64(REMOTE_FISH_SHELL_INTEGRATION_SCRIPT.as_bytes()),
        BOOTSTRAP_BASE64_LINE_WIDTH,
    );
    format!(
        "sh -c 's=\"${{SHELL:-}}\"; if [ -z \"$s\" ] && command -v getent >/dev/null 2>&1; then s=$(getent passwd \"$(id -un 2>/dev/null)\" 2>/dev/null | cut -d: -f7); fi; if [ -z \"$s\" ] && [ -r /etc/passwd ]; then u=$(id -un 2>/dev/null); [ -n \"$u\" ] && s=$(awk -F: -v u=\"$u\" \"\\$1==u{{print \\$7; exit}}\" /etc/passwd 2>/dev/null); fi; printf \"__PAWSH_SHELL__=%s\\n\" \"$s\"; dec() {{ if command base64 -d </dev/null 2>/dev/null; then command base64 -d; elif command base64 -D </dev/null 2>/dev/null; then command base64 -D; elif command openssl base64 -d </dev/null 2>/dev/null; then command openssl base64 -d; elif command -v python3 >/dev/null 2>&1; then command python3 -c \"import sys,base64;sys.stdout.buffer.write(base64.b64decode(sys.stdin.read()))\"; elif command -v perl >/dev/null 2>&1; then command perl -MMIME::Base64 -0777 -ne \"print decode_base64(\\$_)\"; else return 1; fi; }}; dir=\"${{XDG_CONFIG_HOME:-$HOME/.config}}/pawsh\" && mkdir -p \"$dir\" && chmod 700 \"$dir\" && tmp=\"$dir/.shell-integration.sh.tmp.$$\" && (printf \"%s\\n\" \"{posix_b64}\" | dec) > \"$tmp\" && [ -s \"$tmp\" ] && chmod 600 \"$tmp\" && mv -f \"$tmp\" \"$dir/shell-integration.sh\" && case \"$s\" in *fish) need_fish=1 ;; *) if command -v fish >/dev/null 2>&1; then need_fish=1; else need_fish=0; fi ;; esac && if [ \"$need_fish\" = \"1\" ]; then ftmp=\"$dir/.shell-integration.fish.tmp.$$\" && (printf \"%s\\n\" \"{fish_b64}\" | dec) > \"$ftmp\" && [ -s \"$ftmp\" ] && chmod 600 \"$ftmp\" && mv -f \"$ftmp\" \"$dir/shell-integration.fish\"; fi'"
    )
}

/// Builds the leading-space single-line interactive command that sources the installed
/// `~/.config/pawsh/shell-integration.sh` script for `InstallRemote` (Bash/Zsh).
pub fn build_remote_source_command(nonce: &str) -> String {
    format!(
        " : PAWSH_S_{nonce}; __pawsh_bc=1; [ -n \"${{BASH_VERSION:-}}${{ZSH_VERSION:-}}\" ] && [ -r \"${{XDG_CONFIG_HOME:-$HOME/.config}}/{REMOTE_INSTALL_SUBPATH}\" ] && . \"${{XDG_CONFIG_HOME:-$HOME/.config}}/{REMOTE_INSTALL_SUBPATH}\" 2>/dev/null; : '# PAWSH_E_{nonce}'\n"
    )
}

/// Builds the leading-space single-line interactive command that sources the installed
/// `~/.config/pawsh/shell-integration.fish` script for `InstallRemote` (Fish).
pub fn build_fish_remote_source_command(nonce: &str) -> String {
    format!(
        " true PAWSH_S_{nonce}; set -g __pawsh_bc 1; set -l __pawsh_cfg \"$XDG_CONFIG_HOME\"; test -z \"$__pawsh_cfg\"; and set __pawsh_cfg \"$HOME/.config\"; test -r \"$__pawsh_cfg/{REMOTE_FISH_INSTALL_SUBPATH}\"; and source \"$__pawsh_cfg/{REMOTE_FISH_INSTALL_SUBPATH}\" 2>/dev/null; true '# PAWSH_E_{nonce}'\n"
    )
}

/// Decision returned by [`RemotePromptDetector`] while observing initial remote SSH output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptReadyAction {
    /// Keep forwarding output and waiting for the prompt to settle.
    Wait,
    /// Remote shell is ready to receive the bootstrap header now.
    InjectNow,
    /// Remote shell already emits OSC 133 natively; skip bootstrap completely.
    AlreadyIntegrated,
    /// Remote session appears unsafe for automatic PTY injection (alternate-screen TUI,
    /// password/passphrase/2FA/confirmation prompt, or network appliance CLI).
    AbortUnsafe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnsiStripState {
    Ground,
    Esc,
    Csi,
    Osc { saw_esc: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetectorState {
    Waiting,
    Done,
}

/// Prompt-readiness and non-shell safety gate watching initial remote SSH PTY output before
/// sending any shell-integration bootstrap bytes.
///
/// Guarantees:
/// - MOTD / `You have new mail.` / `Last login:` banners stream straight to the terminal untouched
///   even on slow high-RTT VPS links (each arriving line extends the wait until the prompt settles).
/// - Skips injection immediately if the remote shell already emits `OSC 133;A` or `133;B`.
/// - Aborts injection safely if alternate-screen mode (`1049h`/`47h`/`1047h`), password/2FA/sudo/
///   yes-no confirmation prompts, or network appliance CLI prompts are observed.
/// - Recognizes common root (`#`) and user (`$`/`%`/`❯`/`➜`/`λ`/`>`) prompts and triggers after a
///   short settle delay (`60ms`), with bounded fallbacks for custom or empty prompts.
pub struct RemotePromptDetector {
    started_at: Instant,
    last_output_at: Option<Instant>,
    prompt_seen_at: Option<Instant>,
    unsafe_prompt_seen: bool,
    raw_tail: Vec<u8>,
    strip_state: AnsiStripState,
    utf8_pending: [u8; 4],
    utf8_pending_len: u8,
    current_line: String,
    state: DetectorState,
}

impl RemotePromptDetector {
    pub fn new(now: Instant) -> Self {
        Self {
            started_at: now,
            last_output_at: None,
            prompt_seen_at: None,
            unsafe_prompt_seen: false,
            raw_tail: Vec::new(),
            strip_state: AnsiStripState::Ground,
            utf8_pending: [0; 4],
            utf8_pending_len: 0,
            current_line: String::new(),
            state: DetectorState::Waiting,
        }
    }

    #[inline]
    pub fn is_waiting(&self) -> bool {
        self.state == DetectorState::Waiting
    }

    /// Cancels waiting permanently (e.g. when the user starts typing before bootstrap triggers).
    pub fn cancel(&mut self) {
        self.state = DetectorState::Done;
    }

    /// Feeds incoming remote output bytes and returns the immediate readiness decision.
    pub fn observe(&mut self, data: &[u8], now: Instant) -> PromptReadyAction {
        if self.state != DetectorState::Waiting || data.is_empty() {
            return PromptReadyAction::Wait;
        }

        // Maintain bounded raw byte window for cross-chunk OSC 133 / alt-screen detection.
        self.raw_tail.extend_from_slice(data);
        if self.raw_tail.len() > MAX_PROMPT_RAW_TAIL_BYTES {
            let drop_n = self.raw_tail.len() - MAX_PROMPT_RAW_TAIL_BYTES;
            self.raw_tail.drain(..drop_n);
        }

        if contains_native_osc133(&self.raw_tail) {
            self.state = DetectorState::Done;
            return PromptReadyAction::AlreadyIntegrated;
        }
        if contains_alt_screen_enter(&self.raw_tail) {
            self.state = DetectorState::Done;
            return PromptReadyAction::AbortUnsafe;
        }

        self.strip_into_current_line(data);
        self.last_output_at = Some(now);

        let trimmed = self.current_line.trim();
        if trimmed.is_empty() {
            self.prompt_seen_at = None;
            self.unsafe_prompt_seen = false;
            return PromptReadyAction::Wait;
        }

        if looks_like_unsafe_or_non_shell_prompt(trimmed) {
            self.prompt_seen_at = None;
            self.unsafe_prompt_seen = true;
            return PromptReadyAction::Wait;
        }

        self.unsafe_prompt_seen = false;
        if looks_like_interactive_shell_prompt(&self.current_line) {
            self.prompt_seen_at = Some(now);
        } else {
            self.prompt_seen_at = None;
        }

        PromptReadyAction::Wait
    }

    /// Returns the next timestamp at which [`Self::poll`] should be checked.
    pub fn next_wakeup(&self) -> Option<Instant> {
        if self.state != DetectorState::Waiting {
            return None;
        }
        if self.unsafe_prompt_seen {
            // Unsafe auth/confirmation/appliance prompt currently displayed: wait until it clears
            // or a generous ceiling elapses so we can abort cleanly without ever injecting.
            return Some(self.last_output_at.unwrap_or(self.started_at) + Duration::from_secs(3));
        }
        if let Some(prompt_at) = self.prompt_seen_at {
            return Some(prompt_at + PROMPT_SETTLE_DELAY);
        }
        if let Some(last_at) = self.last_output_at {
            let delay = if self.current_line.trim().is_empty() {
                NEWLINE_IDLE_FALLBACK_DELAY
            } else {
                CUSTOM_PROMPT_IDLE_DELAY
            };
            return Some(last_at + delay);
        }
        Some(self.started_at + SILENT_START_FALLBACK_DELAY)
    }

    /// Polls timer-based prompt settle / idle fallback transitions at `now`.
    pub fn poll(&mut self, now: Instant) -> PromptReadyAction {
        if self.state != DetectorState::Waiting {
            return PromptReadyAction::Wait;
        }
        let Some(due) = self.next_wakeup() else {
            return PromptReadyAction::Wait;
        };
        if now < due {
            return PromptReadyAction::Wait;
        }
        self.state = DetectorState::Done;
        if self.unsafe_prompt_seen {
            PromptReadyAction::AbortUnsafe
        } else {
            PromptReadyAction::InjectNow
        }
    }

    fn strip_into_current_line(&mut self, data: &[u8]) {
        for &b in data {
            match self.strip_state {
                AnsiStripState::Ground => match b {
                    0x1b => {
                        self.utf8_pending_len = 0;
                        self.strip_state = AnsiStripState::Esc;
                    }
                    b'\n' => {
                        self.utf8_pending_len = 0;
                        self.current_line.clear();
                    }
                    b'\r' => {
                        // A lone CR often precedes `\n` or an in-place prompt redraw; clear
                        // current line so redraws don't concatenate stale text.
                        self.utf8_pending_len = 0;
                        self.current_line.clear();
                    }
                    0x08 => {
                        self.utf8_pending_len = 0;
                        self.current_line.pop();
                    }
                    b if b >= 0x20 || b == b'\t' => {
                        if self.current_line.len() < MAX_PROMPT_LINE_CHARS {
                            if b.is_ascii() {
                                self.utf8_pending_len = 0;
                                self.current_line.push(b as char);
                            } else {
                                // Preserve UTF-8 prompt glyphs like `❯`, `➜`, `λ`, `»`, even when
                                // followed by ASCII in the same chunk or split across chunks.
                                self.push_utf8_byte(b);
                            }
                        }
                    }
                    _ => {
                        self.utf8_pending_len = 0;
                    }
                },
                AnsiStripState::Esc => match b {
                    b'[' => self.strip_state = AnsiStripState::Csi,
                    b']' => self.strip_state = AnsiStripState::Osc { saw_esc: false },
                    _ => self.strip_state = AnsiStripState::Ground,
                },
                AnsiStripState::Csi => {
                    if (0x40..=0x7e).contains(&b) {
                        self.strip_state = AnsiStripState::Ground;
                    }
                }
                AnsiStripState::Osc { saw_esc } => {
                    if b == 0x07 || (saw_esc && b == b'\\') {
                        self.strip_state = AnsiStripState::Ground;
                    } else {
                        self.strip_state = AnsiStripState::Osc { saw_esc: b == 0x1b };
                    }
                }
            }
        }
    }

    fn push_utf8_byte(&mut self, b: u8) {
        // Start a fresh sequence on any UTF-8 lead byte (`11xxxxxx`) or buffer overflow.
        if (b & 0xC0) != 0x80 || usize::from(self.utf8_pending_len) >= self.utf8_pending.len() {
            self.utf8_pending_len = 0;
        }
        let idx = usize::from(self.utf8_pending_len);
        self.utf8_pending[idx] = b;
        self.utf8_pending_len += 1;
        let len = usize::from(self.utf8_pending_len);
        if let Ok(s) = std::str::from_utf8(&self.utf8_pending[..len]) {
            self.current_line.push_str(s);
            self.utf8_pending_len = 0;
        }
    }
}

fn contains_native_osc133(buf: &[u8]) -> bool {
    find_subslice(buf, b"\x1b]133;A\x07").is_some()
        || find_subslice(buf, b"\x1b]133;A\x1b\\").is_some()
        || find_subslice(buf, b"\x1b]133;A;").is_some()
        || find_subslice(buf, b"\x1b]133;B\x07").is_some()
        || find_subslice(buf, b"\x1b]133;B\x1b\\").is_some()
        || find_subslice(buf, b"\x1b]133;B;").is_some()
}

fn contains_alt_screen_enter(buf: &[u8]) -> bool {
    find_subslice(buf, b"\x1b[?1049h").is_some()
        || find_subslice(buf, b"\x1b[?1047h").is_some()
        || find_subslice(buf, b"\x1b[?47h").is_some()
}

/// Returns `true` when `trimmed` looks like an interactive password/2FA/confirmation/pager
/// prompt or a non-POSIX network appliance CLI prompt (Cisco IOS, Huawei VRP, MikroTik, etc.).
pub fn looks_like_unsafe_or_non_shell_prompt(trimmed: &str) -> bool {
    // Interactive authentication, passphrase, 2FA, sudo, confirmation, or pager prompts.
    const UNSAFE_SUFFIXES: &[&str] = &[
        "password:",
        "passphrase:",
        "passcode:",
        "verification code:",
        "authenticator code:",
        "security code:",
        "otp:",
        "pin:",
        "login:",
        "username:",
        "user name:",
        "(yes/no)?",
        "(yes/no):",
        "(yes/no/[fingerprint])?",
        "[y/n]",
        "[y/n]?",
        "[y/n]:",
        "--more--",
        "press any key",
        "press enter to continue",
        "enter selection:",
        "select option:",
        "choice:",
    ];

    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();

    if UNSAFE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return true;
    }
    if lower.contains("password for ") && lower.ends_with(':') {
        return true;
    }
    if lower.contains("enter passphrase") {
        return true;
    }

    // Network appliance CLI prompts:
    // - Cisco IOS / NX-OS / Arista config mode: `Router(config)#`, `Switch(config-if)#`
    if lower.contains("(config") && (lower.ends_with(")#") || lower.ends_with(")>")) {
        return true;
    }
    // - Huawei VRP user view `<Huawei>` or system view `[Huawei]` (no trailing shell sigil)
    if trimmed.len() >= 3
        && !trimmed.contains(' ')
        && ((trimmed.starts_with('<') && trimmed.ends_with('>'))
            || (trimmed.starts_with('[') && trimmed.ends_with(']')))
    {
        return true;
    }
    // - MikroTik RouterOS `[admin@MikroTik] >` (brackets with `@` followed by ` >`, no path)
    if trimmed.starts_with('[')
        && trimmed.contains('@')
        && trimmed.ends_with("] >")
        && !trimmed.contains(':')
        && !trimmed.contains('/')
        && !trimmed.contains('~')
    {
        return true;
    }
    // - Bare Cisco/Juniper/Switch style `Router>` / `Switch>` / `Firewall>` (single token ending
    //   in `>` without `@`, `/`, `~`, or `:`)
    if trimmed.ends_with('>')
        && !trimmed.contains(' ')
        && !trimmed.contains('/')
        && !trimmed.contains('~')
        && !trimmed.contains(':')
        && trimmed.len() >= 2
        && trimmed[..trimmed.len() - 1]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return true;
    }

    false
}

/// Returns `true` when `raw_line` looks like a standard interactive POSIX/Bash/Zsh/Fish prompt
/// waiting for command input (e.g. `root@localhost:~# `, `user@host:~$ `, `[root@host opt]# `,
/// `user@host % `, `➜  ~ `, `❯ `, `user@host ~> `).
pub fn looks_like_interactive_shell_prompt(raw_line: &str) -> bool {
    let trimmed = raw_line.trim_end_matches([' ', '\t']);
    let core = trimmed.trim_start();
    if core.is_empty() || looks_like_unsafe_or_non_shell_prompt(core) {
        return false;
    }

    // Oh My Zsh default theme (`➜  ~ `, `➜  project git:(main) ✗ `) leads with `➜`.
    if core.starts_with('➜') {
        return true;
    }

    // Ignore obvious banner/status prose sentences that happen to end with punctuation.
    let Some(last_char) = core.chars().last() else {
        return false;
    };

    match last_char {
        // Root `#` prompt (`root@localhost:~# `, `[root@host ~]# `, `sh-5.1# `, `# `)
        '#' => {
            if core == "#" {
                return true;
            }
            // Reject comment lines starting with `# `
            if core.starts_with('#') {
                return false;
            }
            let prev = core[..core.len() - 1].chars().last();
            prev.is_some_and(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '~' | '/' | ']' | ')' | ':' | ' ' | '-' | '_' | '.')
            })
        }
        // Standard user `$` prompt (`user@host:~$ `, `[user@host ~]$ `, `bash-5.1$ `, `$ `)
        '$' => {
            if core == "$" {
                return true;
            }
            let prev = core[..core.len() - 1].chars().last();
            prev.is_some_and(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '~' | '/' | ']' | ')' | ':' | ' ' | '-' | '_' | '.')
            })
        }
        // Zsh `%` prompt (`user@host ~ % `, `host% `, `% `) — reject percentages like `100%`
        '%' => {
            if core == "%" {
                return true;
            }
            let prev = core[..core.len() - 1].chars().last();
            prev.is_some_and(|c| !c.is_ascii_digit())
        }
        // Modern prompt glyphs (Starship, Oh My Zsh, Pure, Powerlevel10k, Fish)
        '❯' | '➜' | 'λ' | '»' => true,
        // Fish / custom `>` prompt when paired with path/user context (`user@host ~> `, `~/dev> `)
        '>' => core.contains('@') || core.contains('~') || core.contains('/') || core == ">",
        _ => false,
    }
}

/// Bounded startup stream filter that removes ONLY the echoed bootstrap sequence delimited by
/// `PAWSH_S_<nonce>` .. `PAWSH_E_<nonce>\r?\n` (and `PAWSH_R_<nonce>\r?\n` on `stty -echo`
/// links), tolerating ANSI/SGR syntax-highlighting escapes and Readline/ZLE soft line-wraps,
/// while keeping all MOTD/banners before it and all prompts/OSC 133 sequences after it untouched.
pub struct BootstrapEchoFilter {
    start_token: Vec<u8>,
    ready_marker: Vec<u8>,
    end_token: Vec<u8>,
    ready_seen: bool,
    deadline: Instant,
    timeout: Duration,
    state: EchoFilterState,
    buf: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EchoFilterState {
    SeekingStart,
    SkippingLine,
    Done,
}

impl BootstrapEchoFilter {
    pub fn new(nonce: &str, timeout: Duration) -> Self {
        Self::new_with_timeout(nonce, Instant::now(), timeout)
    }

    #[cfg(test)]
    pub(crate) fn new_at(nonce: &str, deadline: Instant) -> Self {
        let now = Instant::now();
        let timeout = deadline
            .checked_duration_since(now)
            .unwrap_or(BOOTSTRAP_ECHO_FILTER_TIMEOUT);
        Self {
            start_token: format!("PAWSH_S_{nonce}").into_bytes(),
            ready_marker: format!("PAWSH_R_{nonce}").into_bytes(),
            end_token: format!("PAWSH_E_{nonce}").into_bytes(),
            ready_seen: false,
            deadline,
            timeout,
            state: EchoFilterState::SeekingStart,
            buf: Vec::new(),
        }
    }

    fn new_with_timeout(nonce: &str, now: Instant, timeout: Duration) -> Self {
        Self {
            start_token: format!("PAWSH_S_{nonce}").into_bytes(),
            ready_marker: format!("PAWSH_R_{nonce}").into_bytes(),
            end_token: format!("PAWSH_E_{nonce}").into_bytes(),
            ready_seen: false,
            deadline: now + timeout,
            timeout,
            state: EchoFilterState::SeekingStart,
            buf: Vec::new(),
        }
    }

    /// Extends the echo filter deadline when forward progress occurs (e.g. `PAWSH_R_` received
    /// or streaming chunk transmitted over a high-RTT link).
    pub fn refresh_deadline(&mut self, now: Instant) {
        if self.state != EchoFilterState::Done {
            let next = now + self.timeout;
            if next > self.deadline {
                self.deadline = next;
            }
        }
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.state != EchoFilterState::Done
    }

    /// Returns `true` once the remote shell executed line 0 and emitted `PAWSH_R_<nonce>`.
    #[inline]
    pub fn ready_seen(&self) -> bool {
        self.ready_seen
    }

    /// Processes an incoming output chunk, returning bytes safe to forward immediately.
    pub fn filter_chunk(&mut self, data: &[u8], now: Instant) -> Vec<u8> {
        if self.state == EchoFilterState::Done {
            return data.to_vec();
        }
        if now >= self.deadline {
            let mut out = self.flush();
            out.extend_from_slice(data);
            return out;
        }

        self.buf.extend_from_slice(data);
        let mut out = Vec::new();

        loop {
            match self.state {
                EchoFilterState::Done => {
                    if !self.buf.is_empty() {
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                    }
                    break;
                }
                EchoFilterState::SeekingStart => {
                    let start_hit = find_marker_tolerant(&self.buf, &self.start_token);
                    let ready_hit = (!self.ready_seen)
                        .then(|| find_marker_tolerant(&self.buf, &self.ready_marker))
                        .flatten();

                    match (start_hit, ready_hit) {
                        (Some((s_start, _)), Some((r_start, r_end))) if r_start < s_start => {
                            // `stty -echo` or out-of-order ready line appeared before any start echo.
                            self.ready_seen = true;
                            let Some(end) = consume_line_ending(&self.buf, r_end) else {
                                break;
                            };
                            out.extend_from_slice(&self.buf[..r_start]);
                            self.buf.drain(..end);
                            continue;
                        }
                        (Some((s_start, s_end)), _) => {
                            // Back up over preceding ` : ` / `: ` / ` true ` plus any wrapping
                            // ANSI SGR escape sequences (e.g. `zsh-syntax-highlighting`).
                            let cut = rewind_start_prefix(&self.buf, s_start);
                            out.extend_from_slice(&self.buf[..cut]);
                            self.buf.drain(..s_end);
                            self.state = EchoFilterState::SkippingLine;
                            continue;
                        }
                        (None, Some((r_start, r_end))) => {
                            // `stty -echo`: remote shell printed `PAWSH_R_<nonce>` without echoing
                            // `PAWSH_S_<nonce>`. Strip just the ready marker line and keep output flowing.
                            self.ready_seen = true;
                            let Some(end) = consume_line_ending(&self.buf, r_end) else {
                                break;
                            };
                            out.extend_from_slice(&self.buf[..r_start]);
                            self.buf.drain(..end);
                            continue;
                        }
                        (None, None) => {}
                    }

                    // Keep enough tail bytes to catch a start/ready marker even when split across
                    // chunks with prefix tokens, ANSI SGR sequences, or soft line-wraps.
                    let keep = self
                        .start_token
                        .len()
                        .max(self.ready_marker.len())
                        .saturating_add(40);
                    if self.buf.len() > keep {
                        let emit_len = self.buf.len() - keep;
                        out.extend_from_slice(&self.buf[..emit_len]);
                        self.buf.drain(..emit_len);
                    }
                    break;
                }
                EchoFilterState::SkippingLine => {
                    if !self.ready_seen
                        && find_marker_tolerant(&self.buf, &self.ready_marker).is_some()
                    {
                        self.ready_seen = true;
                    }
                    if let Some((_, end)) = find_marker_tolerant(&self.buf, &self.end_token) {
                        // Consume optional closing quote (used by `InstallRemote` `: '# PAWSH_E_...'`)
                        // and optional trailing ANSI SGR reset (e.g. `\x1b[39m` / `\x1b[0m`), waiting
                        // if a CSI sequence or `\r\n` line terminator is split across chunks.
                        let Some(after_sgr) = skip_optional_quote_and_sgr(&self.buf, end) else {
                            break;
                        };
                        let Some(final_end) = consume_line_ending(&self.buf, after_sgr) else {
                            break;
                        };
                        self.buf.drain(..final_end);
                        self.state = EchoFilterState::Done;
                        continue;
                    }

                    if self.buf.len() > MAX_ECHO_FILTER_BUFFER_BYTES {
                        // Safety bound: never swallow unbounded remote output if echo was mangled.
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.state = EchoFilterState::Done;
                    }
                    break;
                }
            }
        }

        out
    }

    /// Flushes any buffered bytes and permanently disables filtering.
    pub fn flush(&mut self) -> Vec<u8> {
        self.state = EchoFilterState::Done;
        std::mem::take(&mut self.buf)
    }

    /// Returns the remaining duration until timeout when actively buffering bytes or waiting.
    pub fn next_flush_deadline(&self) -> Option<Instant> {
        if self.state != EchoFilterState::Done && !self.buf.is_empty() {
            Some(self.deadline)
        } else {
            None
        }
    }
}

/// Consumes a trailing `\r\n`, `\n`, or `\r` line ending at `pos`, returning `None` if `buf`
/// ends before the terminator is complete (including right after `\r` so a split `\n` never leaks).
fn consume_line_ending(buf: &[u8], pos: usize) -> Option<usize> {
    if pos >= buf.len() {
        return None;
    }
    match buf[pos] {
        b'\r' => {
            if pos + 1 >= buf.len() {
                // Chunk ended right after `\r`; wait for the next chunk in case `\n` follows.
                None
            } else if buf[pos + 1] == b'\n' {
                Some(pos + 2)
            } else {
                Some(pos + 1)
            }
        }
        b'\n' => Some(pos + 1),
        _ => Some(pos),
    }
}

/// Skips an optional closing single quote `'` and any trailing ANSI CSI/SGR sequence immediately
/// after `PAWSH_E_<nonce>` (e.g. `zsh-syntax-highlighting` closing color `\x1b[39m`).
///
/// Returns `None` if an incomplete ESC or CSI sequence sits at the end of `buf` so the caller
/// waits for the remaining bytes in the next chunk without leaking trailing SGR garbage.
fn skip_optional_quote_and_sgr(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        if buf.get(pos) == Some(&b'\'') {
            pos += 1;
            continue;
        }
        if buf.get(pos) == Some(&0x1b) {
            match buf.get(pos + 1) {
                None => return None,
                Some(&b'[') => {
                    let after_csi = skip_csi_sequence(buf, pos)?;
                    pos = after_csi;
                    continue;
                }
                Some(_) => break,
            }
        }
        break;
    }
    Some(pos)
}

/// If `buf[pos..]` starts with a complete ANSI CSI sequence (`\x1b[...<final>`), returns the
/// index immediately after its final byte.
fn skip_csi_sequence(buf: &[u8], pos: usize) -> Option<usize> {
    if buf.get(pos) != Some(&0x1b) || buf.get(pos + 1) != Some(&b'[') {
        return None;
    }
    let mut i = pos + 2;
    while i < buf.len() {
        let b = buf[i];
        i += 1;
        if (0x40..=0x7e).contains(&b) {
            return Some(i);
        }
    }
    None
}

/// Rewinds from the start of `PAWSH_S_<nonce>` over the immediately preceding command prefix
/// (` : `, `: `, ` true `, `true `) plus any wrapping ANSI SGR color sequences (such as
/// `\x1b[32m:\x1b[39m ` emitted by `zsh-syntax-highlighting`) and Readline soft-wrap CR/LF.
fn rewind_start_prefix(buf: &[u8], s_start: usize) -> usize {
    let mut cut = s_start;

    // 1. Rewind trailing spaces, soft-wrap CR/LF, and ANSI CSI sequences right before `PAWSH_S_`.
    cut = rewind_spaces_wraps_and_csi(buf, cut);

    // 2. Rewind the command keyword (`:` for POSIX/Bash/Zsh or `true` for Fish).
    if cut >= 1 && buf[cut - 1] == b':' {
        cut -= 1;
    } else if cut >= 4 && &buf[cut - 4..cut] == b"true" {
        cut -= 4;
    } else {
        return s_start;
    }

    // 3. Rewind any ANSI SGR prefix that colored `:` / `true` (e.g. `\x1b[32m`), plus at most one
    //    leading history-ignore space `' '` right before it.
    cut = rewind_csi_only(buf, cut);
    if cut > 0 && buf[cut - 1] == b' ' {
        cut -= 1;
    }
    cut
}

fn rewind_spaces_wraps_and_csi(buf: &[u8], mut pos: usize) -> usize {
    loop {
        let before = pos;
        while pos > 0 && matches!(buf[pos - 1], b' ' | b'\r' | b'\n') {
            pos -= 1;
        }
        pos = rewind_csi_only(buf, pos);
        if pos == before {
            break;
        }
    }
    pos
}

fn rewind_csi_only(buf: &[u8], mut pos: usize) -> usize {
    loop {
        // Look backwards at most 24 bytes for an `\x1b[` ending exactly at `pos`.
        if pos < 3 || !(0x40..=0x7e).contains(&buf[pos - 1]) {
            break;
        }
        let search_from = pos.saturating_sub(24);
        let mut found = None;
        for start in (search_from..pos - 1).rev() {
            if buf[start] == 0x1b && buf[start + 1] == b'[' {
                // Ensure every intermediate byte between `\x1b[` and final byte is a valid CSI param.
                let params_ok = buf[start + 2..pos - 1]
                    .iter()
                    .all(|&b| (0x20..=0x3f).contains(&b));
                if params_ok {
                    found = Some(start);
                }
                break;
            }
        }
        if let Some(csi_start) = found {
            pos = csi_start;
        } else {
            break;
        }
    }
    pos
}

/// Locates `marker` inside `buf`, returning `(raw_start, raw_end)`.
///
/// Fast-paths exact contiguous matches, and falls back to a bounded scan tolerating:
/// - Interspersed ANSI CSI sequences (`\x1b[...m`, `\x1b[K`, etc. from `zsh-syntax-highlighting`),
/// - Soft line-wraps (`\r`, `\n`, `\x08`), and
/// - GNU Readline's last-column xenl wrap-reprint (`<ch>\r<ch>` such as `I\rI` / `l\rl`).
fn find_marker_tolerant(buf: &[u8], marker: &[u8]) -> Option<(usize, usize)> {
    if marker.is_empty() || buf.len() < marker.len() {
        return None;
    }
    if let Some(pos) = find_subslice(buf, marker) {
        return Some((pos, pos + marker.len()));
    }

    let first = marker[0];
    let mut start = 0usize;
    while start < buf.len() {
        let rel = buf[start..].iter().position(|&b| b == first)?;
        let cand_start = start + rel;
        let mut i = cand_start + 1;
        let mut m = 1usize;
        let mut matched = true;

        while m < marker.len() {
            if i >= buf.len() {
                matched = false;
                break;
            }
            if buf[i] == marker[m] {
                i += 1;
                m += 1;
                continue;
            }
            // Skip interspersed ANSI CSI sequences (e.g. SGR highlighting / erase-to-EOL).
            if let Some(after_csi) = skip_csi_sequence(buf, i) {
                i = after_csi;
                continue;
            }
            // Skip Readline/ZLE soft line-wraps (`\r`, `\n`, `\x08`) and xenl `<prev>\r<prev>` reprint.
            if matches!(buf[i], b'\r' | b'\n' | 0x08) {
                let saw_cr = buf[i] == b'\r';
                while i < buf.len() && matches!(buf[i], b'\r' | b'\n' | 0x08) {
                    i += 1;
                }
                // Handle GNU Readline xenl wrap reprint where the character right before `\r` is
                // printed a second time right after `\r` (e.g. `...PAWSH_S_abc\rcdef...`).
                if saw_cr
                    && i < buf.len()
                    && buf[i] == marker[m - 1]
                    && (buf[i] != marker[m] || (i + 1 < buf.len() && buf[i + 1] == marker[m]))
                {
                    i += 1;
                }
                continue;
            }
            matched = false;
            break;
        }

        if matched {
            return Some((cand_start, i));
        }
        start = cand_start + 1;
    }

    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encoder_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64("中文".as_bytes()), "5Lit5paH");
    }

    #[test]
    fn remote_shell_classification_and_probe_parser_cover_unix_shells_and_appliances() {
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/bash"),
            RemoteShellKind::Bash
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("-bash"),
            RemoteShellKind::Bash
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/usr/local/bin/zsh"),
            RemoteShellKind::Zsh
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/usr/bin/fish"),
            RemoteShellKind::Fish
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/ash"),
            RemoteShellKind::PosixOther
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/dash"),
            RemoteShellKind::PosixOther
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/sh"),
            RemoteShellKind::PosixOther
        );
        assert_eq!(
            RemoteShellKind::from_shell_path(""),
            RemoteShellKind::PosixOther
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/tcsh"),
            RemoteShellKind::Unsupported
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/usr/sbin/nologin"),
            RemoteShellKind::Unsupported
        );
        assert_eq!(
            RemoteShellKind::from_shell_path("/bin/rbash"),
            RemoteShellKind::Unsupported
        );

        assert!(RemoteShellKind::Bash.supports_osc133_injection());
        assert!(RemoteShellKind::Zsh.supports_osc133_injection());
        assert!(RemoteShellKind::Fish.supports_osc133_injection());
        assert!(!RemoteShellKind::PosixOther.supports_osc133_injection());
        assert!(!RemoteShellKind::Unsupported.supports_osc133_injection());

        assert_eq!(
            parse_remote_shell_probe_stdout(b"Banner line\n__PAWSH_SHELL__=/bin/bash\r\n"),
            Some(RemoteShellKind::Bash)
        );
        assert_eq!(
            parse_remote_shell_probe_stdout(b"__PAWSH_SHELL__=/usr/bin/fish\n"),
            Some(RemoteShellKind::Fish)
        );
        assert_eq!(
            parse_remote_shell_probe_stdout(b"% Invalid input detected at '^' marker.\n"),
            None
        );
    }

    #[test]
    fn bootstrap_command_builders_respect_pty_line_limits_and_chunking() {
        let mem = build_in_memory_bootstrap_command("abc123");
        assert!(mem.starts_with(" : PAWSH_S_abc123; "));
        assert!(mem.ends_with("# PAWSH_E_abc123\n"));
        assert!(mem.contains("BASH_VERSION"));
        assert!(mem.contains("ZSH_VERSION"));
        assert!(!mem.contains("mkdir"));
        assert!(!mem.contains("shell-integration.sh"));

        let lines: Vec<&str> = mem.lines().collect();
        assert!(
            lines.len() > 20,
            "base64 body must be wrapped across short lines"
        );
        assert!(
            lines[0].len() <= 512,
            "header line {} B must stay safely below macOS MAX_CANON=1024",
            lines[0].len()
        );
        // Header line must NOT contain the contiguous ready or end markers so kernel echo
        // cannot trigger ready-ack or end-of-filter prematurely.
        assert!(!lines[0].contains("PAWSH_R_abc123"));
        assert!(!lines[0].contains("# PAWSH_E_abc123"));
        for body_line in &lines[1..lines.len() - 1] {
            assert!(
                body_line.len() <= BOOTSTRAP_BASE64_LINE_WIDTH,
                "base64 line exceeded {BOOTSTRAP_BASE64_LINE_WIDTH} chars: {body_line}"
            );
        }
        assert_eq!(lines[lines.len() - 1], "# PAWSH_E_abc123");

        let chunks = split_bootstrap_chunks(&mem);
        assert!(chunks.len() > 2);
        assert_eq!(chunks[0], format!("{}\n", lines[0]).as_bytes());
        for chunk in &chunks[1..] {
            assert!(
                chunk.len() <= BOOTSTRAP_MAX_CHUNK_BYTES,
                "stream chunk exceeded {} B: {}",
                BOOTSTRAP_MAX_CHUNK_BYTES,
                chunk.len()
            );
            assert!(chunk.ends_with(b"\n"));
        }
        let rejoined: Vec<u8> = chunks.into_iter().flatten().collect();
        assert_eq!(rejoined, mem.as_bytes());

        // Fish in-memory bootstrap also obeys PTY line limits & non-contiguous markers.
        let fish_mem = build_fish_in_memory_bootstrap_command("f15h01");
        assert!(fish_mem.starts_with(" true PAWSH_S_f15h01; "));
        assert!(fish_mem.ends_with("# PAWSH_E_f15h01\n"));
        let fish_lines: Vec<&str> = fish_mem.lines().collect();
        assert!(
            fish_lines[0].len() <= 512,
            "fish header line {} B must stay <= 512",
            fish_lines[0].len()
        );
        assert!(!fish_lines[0].contains("PAWSH_R_f15h01"));
        assert!(!fish_lines[0].contains("PAWSH_E_f15h01"));

        let install = build_remote_install_exec_command();
        assert!(install.contains("mkdir -p"));
        assert!(install.contains("chmod 700"));
        assert!(install.contains("chmod 600"));
        assert!(install.contains("mv -f"));
        assert!(install.contains("shell-integration.sh"));
        assert!(install.contains("shell-integration.fish"));
        assert!(install.contains("__PAWSH_SHELL__="));

        let src = build_remote_source_command("def456");
        assert!(src.starts_with(" : PAWSH_S_def456; "));
        assert!(src.ends_with(": '# PAWSH_E_def456'\n"));
        assert!(src.contains(REMOTE_INSTALL_SUBPATH));
        assert_eq!(split_bootstrap_chunks(&src).len(), 1);

        let fish_src = build_fish_remote_source_command("f15h02");
        assert!(fish_src.starts_with(" true PAWSH_S_f15h02; "));
        assert!(fish_src.ends_with("true '# PAWSH_E_f15h02'\n"));
        assert!(fish_src.contains(REMOTE_FISH_INSTALL_SUBPATH));
        assert_eq!(split_bootstrap_chunks(&fish_src).len(), 1);
    }

    #[test]
    fn prompt_detector_handles_debian_root_slow_motd_native_osc133_and_unsafe_appliances() {
        let t0 = Instant::now();

        // 1. Slow Debian RainYun MOTD + You have new mail + Last login + root@localhost:~# prompt.
        let mut det = RemotePromptDetector::new(t0);
        assert_eq!(
            det.observe(
                b"Linux localhost 5.10.0-34-amd64 #1 SMP Debian 5.10.234-1 x86_64\r\nWelcome to RainYun Cloud Services\r\n",
                t0 + Duration::from_millis(200),
            ),
            PromptReadyAction::Wait
        );
        // Even 300ms after MOTD newline, hasn't hit newline fallback yet (450ms).
        assert_eq!(
            det.poll(t0 + Duration::from_millis(500)),
            PromptReadyAction::Wait
        );
        // More MOTD arrives (`You have new mail.` + `Last login:`), extending patience.
        assert_eq!(
            det.observe(
                b"You have new mail.\r\nLast login: Mon Dec 28 20:45:09 2026 from 142.249.36.198\r\n",
                t0 + Duration::from_millis(600),
            ),
            PromptReadyAction::Wait
        );
        // Finally `root@localhost:~# ` arrives (with bracketed paste CSI and ANSI colors).
        assert_eq!(
            det.observe(
                b"\x1b[?2004h\x1b[01;32mroot@localhost\x1b[00m:\x1b[01;34m~\x1b[00m# ",
                t0 + Duration::from_millis(900),
            ),
            PromptReadyAction::Wait
        );
        // Before 60ms settle, still waiting; right after 60ms settle, ready!
        assert_eq!(
            det.poll(t0 + Duration::from_millis(930)),
            PromptReadyAction::Wait
        );
        assert_eq!(
            det.poll(t0 + Duration::from_millis(965)),
            PromptReadyAction::InjectNow
        );

        // 2. Native OSC 133 already emitted (plain or parameterized) -> skip bootstrap immediately!
        for native_seq in [
            &b"\x1b]133;A\x07user@host:~$ \x1b]133;B\x07"[..],
            &b"\x1b]133;A;k=i\x07user@host:~$ "[..],
            &b"\x1b]133;A;cl=m;aid=42\x1b\\$ "[..],
        ] {
            let mut native = RemotePromptDetector::new(t0);
            assert_eq!(
                native.observe(native_seq, t0),
                PromptReadyAction::AlreadyIntegrated,
                "expected AlreadyIntegrated for {native_seq:?}"
            );
            assert!(!native.is_waiting());
        }

        // 2b. UTF-8 prompts (`➜  ~ ` and chunk-split `~/project ❯ `) settle in PROMPT_SETTLE_DELAY!
        for utf8_prompt in ["\x1b[32m➜\x1b[0m  \x1b[36m~\x1b[0m ", "~/project ❯ "] {
            let mut udet = RemotePromptDetector::new(t0);
            for byte in utf8_prompt.as_bytes() {
                assert_eq!(udet.observe(&[*byte], t0), PromptReadyAction::Wait);
            }
            assert_eq!(
                udet.poll(t0 + PROMPT_SETTLE_DELAY + Duration::from_millis(5)),
                PromptReadyAction::InjectNow,
                "UTF-8 prompt must settle rapidly via PROMPT_SETTLE_DELAY: {utf8_prompt:?}"
            );
        }

        // 3. Alternate screen TUI -> abort immediately!
        let mut tui = RemotePromptDetector::new(t0);
        assert_eq!(
            tui.observe(b"\x1b[?1049h\x1b[HMenu", t0),
            PromptReadyAction::AbortUnsafe
        );
        assert!(!tui.is_waiting());

        // 4. Password / 2FA / Cisco IOS / Huawei / MikroTik prompts -> NEVER inject!
        for unsafe_prompt in [
            "Password:",
            "[sudo] password for ops:",
            "Enter passphrase for key '/root/.ssh/id_rsa':",
            "Verification code:",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])?",
            "Router>",
            "Router(config)#",
            "Switch(config-if)#",
            "<Huawei>",
            "[Huawei]",
            "[admin@MikroTik] >",
            "--More--",
        ] {
            let mut d = RemotePromptDetector::new(t0);
            assert_eq!(
                d.observe(unsafe_prompt.as_bytes(), t0),
                PromptReadyAction::Wait,
                "unsafe prompt should not inject immediately: {unsafe_prompt}"
            );
            let wakeup = d.next_wakeup().expect("abort wakeup");
            assert_eq!(
                d.poll(wakeup + Duration::from_millis(1)),
                PromptReadyAction::AbortUnsafe,
                "unsafe prompt must abort rather than inject: {unsafe_prompt}"
            );
        }

        // 5. Real Unix prompts (bash/zsh/fish/root/starship) are recognized!
        for good_prompt in [
            "root@localhost:~# ",
            "root@localhost:/opt# ",
            "[root@centos ~]# ",
            "ubuntu@ip-10-0-0-1:~$ ",
            "alice@macbook ~ % ",
            "user@host ~> ",
            "➜  ~ ",
            "❯ ",
            "sh-5.1# ",
            "bash-5.2$ ",
        ] {
            assert!(
                looks_like_interactive_shell_prompt(good_prompt),
                "expected valid prompt: {good_prompt:?}"
            );
        }
        // Percentages & comments are NOT prompts!
        assert!(!looks_like_interactive_shell_prompt("Loading 100%"));
        assert!(!looks_like_interactive_shell_prompt("# comment line"));
    }

    #[test]
    fn stream_sender_gates_body_on_ready_ack_and_aborts_cleanly_on_timeout() {
        let now = Instant::now();
        let mem = build_in_memory_bootstrap_command("beef01");
        let mut sender = BootstrapStreamSender::new(&mem, now);
        assert!(sender.is_pending());
        let first = sender.take_initial_chunk().expect("header chunk");
        assert!(first.starts_with(b" : PAWSH_S_beef01; "));
        // Body must NOT be released before PAWSH_R_ arrives.
        assert!(
            sender
                .next_due_chunk(now + Duration::from_millis(50))
                .is_none()
        );

        // Once PAWSH_R_ arrives (even after a slow 4s MOTD/rc), chunks pace out cleanly.
        sender.mark_ready(now + Duration::from_secs(4));
        let mut sent = first;
        let mut t = now + Duration::from_secs(4);
        while sender.is_pending() {
            if let Some(chunk) = sender.next_due_chunk(t) {
                sent.extend_from_slice(&chunk);
            }
            t += BOOTSTRAP_CHUNK_PACE;
        }
        assert_eq!(sent, mem.as_bytes());

        // Timeout without ready ack discards body chunks rather than dumping base64.
        let mut unready = BootstrapStreamSender::new(&mem, now);
        let _ = unready.take_initial_chunk();
        assert!(unready.is_pending());
        assert!(
            unready
                .next_due_chunk(now + BOOTSTRAP_READY_WAIT_TIMEOUT + Duration::from_millis(1))
                .is_none()
        );
        assert!(!unready.is_pending());
    }

    #[test]
    fn echo_filter_strips_only_bootstrap_sequence_tracks_ready_and_handles_no_echo() {
        let now = Instant::now();
        let mut filter = BootstrapEchoFilter::new_at("deadbeef", now + Duration::from_secs(5));

        let part1 = filter.filter_chunk(
            b"Welcome to Ubuntu 24.04!\r\nuser@host:~$  : PAWSH_S_de",
            now,
        );
        assert!(!filter.ready_seen());
        let part2 = filter.filter_chunk(
            b"adbeef; printf '%s%s\\n' 'PAWSH_R_' 'deadbeef'\r\nPAWSH_R_dead",
            now,
        );
        assert!(!filter.ready_seen());
        let part3 = filter.filter_chunk(b"beef\r\nZm9v\r\n# PAWSH_E_dea", now);
        assert!(filter.ready_seen());
        let part4 = filter.filter_chunk(b"dbeef\r\n\x1b]133;A\x07user@host:~$ \x1b]133;B\x07", now);
        let tail = filter.flush();

        let mut combined = Vec::new();
        combined.extend_from_slice(&part1);
        combined.extend_from_slice(&part2);
        combined.extend_from_slice(&part3);
        combined.extend_from_slice(&part4);
        combined.extend_from_slice(&tail);

        let text = String::from_utf8_lossy(&combined);
        assert_eq!(
            text,
            "Welcome to Ubuntu 24.04!\r\nuser@host:~$ \x1b]133;A\x07user@host:~$ \x1b]133;B\x07"
        );
        assert!(!filter.is_active());

        // Also verify `stty -echo` mode where only `PAWSH_R_<nonce>` appears (no start echo).
        let mut no_echo = BootstrapEchoFilter::new_at("cafebabe", now + Duration::from_secs(5));
        let a = no_echo.filter_chunk(b"MOTD\r\nPAWSH_R_cafe", now);
        let b = no_echo.filter_chunk(b"babe\r\n\x1b]133;A\x07$ \x1b]133;B\x07", now);
        let c = no_echo.flush();
        assert!(no_echo.ready_seen());
        let mut joined = Vec::new();
        joined.extend_from_slice(&a);
        joined.extend_from_slice(&b);
        joined.extend_from_slice(&c);
        assert_eq!(
            String::from_utf8_lossy(&joined),
            "MOTD\r\n\x1b]133;A\x07$ \x1b]133;B\x07"
        );
    }

    #[test]
    fn echo_filter_handles_readline_line_wrap_xenl_reprint_zsh_highlighting_and_split_crlf() {
        let now = Instant::now();

        // 1. GNU Readline xenl wrap (`S\rS` inside start marker, `E\rE` inside end marker)
        //    plus split `\r` / `\n` across two network chunks!
        let mut wrapped =
            BootstrapEchoFilter::new_at("0123456789abcdef", now + Duration::from_secs(5));
        let c1 = wrapped.filter_chunk(
            b"root@localhost:~#  : PAWSH_S\rS_0123456789abcdef; echo\r\nPAWSH_R_0123456789abcdef\r\n",
            now,
        );
        assert!(wrapped.ready_seen());
        let c2 = wrapped.filter_chunk(b"Zm9v\r\n# PAWSH_E\rE_0123456789abcdef\r", now);
        // Must still be active waiting for `\n` after `\r`!
        assert!(wrapped.is_active());
        let c3 = wrapped.filter_chunk(b"\n\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07", now);
        assert!(!wrapped.is_active());

        let mut out = Vec::new();
        out.extend_from_slice(&c1);
        out.extend_from_slice(&c2);
        out.extend_from_slice(&c3);
        assert_eq!(
            String::from_utf8_lossy(&out),
            "root@localhost:~# \x1b]133;A\x07root@localhost:~# \x1b]133;B\x07"
        );

        // 2. Zsh with `zsh-syntax-highlighting` wrapping `:` and `'# PAWSH_E_...'` in SGR codes,
        //    including a chunk split right inside the trailing `\x1b[39m` CSI sequence!
        let mut zsh_hl = BootstrapEchoFilter::new_at("feedface", now + Duration::from_secs(5));
        let z1 = zsh_hl.filter_chunk(
            b"user@zsh %  \x1b[32m:\x1b[39m PAWSH_S_feedface; . ~/.config/pawsh/shell-integration.sh; : \x1b[33m'# PAWSH_E_feedface'\x1b[3",
            now,
        );
        assert!(
            zsh_hl.is_active(),
            "must wait for split trailing CSI + CRLF"
        );
        let z2 = zsh_hl.filter_chunk(b"9m\r\n\x1b]133;A\x07user@zsh % \x1b]133;B\x07", now);
        assert!(!zsh_hl.is_active());
        let mut z_out = z1;
        z_out.extend_from_slice(&z2);
        assert_eq!(
            String::from_utf8_lossy(&z_out),
            "user@zsh % \x1b]133;A\x07user@zsh % \x1b]133;B\x07"
        );

        // 3. Fish `true PAWSH_S_<nonce>` prefix stripping.
        let mut fish_f = BootstrapEchoFilter::new_at("f15h0001", now + Duration::from_secs(5));
        let f1 = fish_f.filter_chunk(
            b"user@host ~>  true PAWSH_S_f15h0001; source ~/.config/pawsh/shell-integration.fish; true '# PAWSH_E_f15h0001'\r\n\x1b]133;A\x07user@host ~> \x1b]133;B\x07",
            now,
        );
        assert!(!fish_f.is_active());
        assert_eq!(
            String::from_utf8_lossy(&f1),
            "user@host ~> \x1b]133;A\x07user@host ~> \x1b]133;B\x07"
        );
    }

    #[test]
    fn echo_filter_flushes_cleanly_on_timeout_when_remote_does_not_echo() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let mut filter = BootstrapEchoFilter::new_at("12345678", deadline);

        let initial = filter.filter_chunk(b"MOTD line\r\n$ ", start);
        assert!(filter.is_active());
        let after_timeout = filter.filter_chunk(b"ls\r\n", deadline + Duration::from_millis(1));
        assert!(!filter.is_active());

        let mut combined = initial;
        combined.extend_from_slice(&after_timeout);
        assert_eq!(String::from_utf8_lossy(&combined), "MOTD line\r\n$ ls\r\n");
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn remote_posix_script_parses_cleanly_and_decodes_via_openssl_multiline() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        for (shell, flag) in [("/bin/sh", "-n"), ("/bin/bash", "-n"), ("/bin/zsh", "-n")] {
            if !std::path::Path::new(shell).is_file() {
                continue;
            }
            let output = Command::new(shell)
                .arg(flag)
                .arg("-c")
                .arg(REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT)
                .output()
                .expect("spawn syntax check");
            assert!(
                output.status.success(),
                "{shell} -n failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        // Verify the 76-char wrapped base64 lines decode bit-for-bit via `openssl base64 -d`
        // (without `-A`) when `openssl` is available on the host.
        if let Ok(mut child) = Command::new("openssl")
            .args(["base64", "-d"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            let cmd = build_in_memory_bootstrap_command("ossl01");
            let lines: Vec<&str> = cmd.lines().collect();
            let b64_body = format!("{}\n", lines[1..lines.len() - 1].join("\n"));
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(b64_body.as_bytes()).expect("write b64");
            }
            let out = child.wait_with_output().expect("wait openssl");
            assert!(
                out.status.success(),
                "openssl base64 -d failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(out.stdout, REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes());
        }
    }

    #[cfg(unix)]
    #[test]
    fn real_pty_in_memory_bootstrap_activates_bash_and_zsh_without_truncation_or_leaks() {
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        fn open_pty_pair() -> (OwnedFd, OwnedFd) {
            let mut master: libc::c_int = -1;
            let mut slave: libc::c_int = -1;
            let mut ws = libc::winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            // SAFETY: valid pointers to stack-allocated file descriptors and winsize struct.
            let rc = unsafe {
                libc::openpty(
                    &raw mut master,
                    &raw mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &raw mut ws,
                )
            };
            assert_eq!(rc, 0, "openpty failed");
            // SAFETY: openpty returned fresh valid file descriptors on success.
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
        }

        fn run_shell_case(shell_path: &str, rc_file: &str, slow_rc: bool) {
            if !std::path::Path::new(shell_path).is_file() {
                return;
            }
            let nonce = generate_bootstrap_nonce();
            let bootstrap_cmd = build_in_memory_bootstrap_command(&nonce);
            let b64_prefix = encode_base64(&REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes()[..24]);

            let unique = format!(
                "pawsh-ssh-pty-test-{}-{}-{}",
                std::process::id(),
                nonce,
                if slow_rc { "slow" } else { "fast" }
            );
            let fake_home = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&fake_home).expect("create fake home");
            if slow_rc {
                std::fs::write(fake_home.join(rc_file), "sleep 0.15\n").expect("write slow rc");
            }

            let (master_fd, slave_fd) = open_pty_pair();
            let master_raw = std::os::fd::AsRawFd::as_raw_fd(&master_fd);
            let slave_raw = std::os::fd::AsRawFd::as_raw_fd(&slave_fd);
            // Set `FD_CLOEXEC` on both fds (so child never inherits master_fd) and `O_NONBLOCK`
            // on master_fd so our read/write loop never blocks.
            // SAFETY: valid owned file descriptors returned by `openpty`.
            unsafe {
                assert_eq!(libc::fcntl(master_raw, libc::F_SETFD, libc::FD_CLOEXEC), 0);
                assert_eq!(libc::fcntl(slave_raw, libc::F_SETFD, libc::FD_CLOEXEC), 0);
                let flags = libc::fcntl(master_raw, libc::F_GETFL);
                assert!(flags >= 0);
                assert_eq!(
                    libc::fcntl(master_raw, libc::F_SETFL, flags | libc::O_NONBLOCK),
                    0
                );
            }

            let slave_stdin = slave_fd.try_clone().expect("clone slave stdin");
            let slave_stdout = slave_fd.try_clone().expect("clone slave stdout");
            let slave_stderr = slave_fd;

            let mut cmd = Command::new(shell_path);
            cmd.arg("-i")
                .env_clear()
                .env("HOME", &fake_home)
                .env("ZDOTDIR", &fake_home)
                .env("TERM", "xterm-256color")
                .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
                .stdin(Stdio::from(slave_stdin))
                .stdout(Stdio::from(slave_stdout))
                .stderr(Stdio::from(slave_stderr));
            // SAFETY: pre_exec runs only async-signal-safe `setsid` and `ioctl(TIOCSCTTY)` in the child.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setsid() < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[cfg(target_os = "macos")]
                    let tiocsctty: libc::c_ulong = libc::TIOCSCTTY.into();
                    #[cfg(not(target_os = "macos"))]
                    let tiocsctty = libc::TIOCSCTTY;
                    let _ = libc::ioctl(libc::STDIN_FILENO, tiocsctty, 0);
                    Ok(())
                });
            }

            let mut child = cmd.spawn().expect("spawn interactive shell");
            drop(cmd);

            let now = Instant::now();
            let mut sender = BootstrapStreamSender::new(&bootstrap_cmd, now);
            let mut filter = BootstrapEchoFilter::new_at(&nonce, now + Duration::from_secs(6));
            let mut pending_write: Vec<u8> = sender.take_initial_chunk().expect("chunk 0");
            let mut filtered_output = Vec::new();
            let mut step = 0u8;
            let deadline = Instant::now() + Duration::from_secs(8);

            while Instant::now() < deadline {
                let mut did_io = false;

                if !pending_write.is_empty() {
                    // SAFETY: valid non-blocking master fd and slice pointer.
                    let written = unsafe {
                        libc::write(
                            master_raw,
                            pending_write.as_ptr().cast(),
                            pending_write.len(),
                        )
                    };
                    if written > 0 {
                        pending_write.drain(..written.cast_unsigned());
                        did_io = true;
                    }
                }

                let mut buf = [0u8; 8192];
                // SAFETY: valid non-blocking master fd and buffer.
                let n = unsafe { libc::read(master_raw, buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    let chunk = &buf[..n.cast_unsigned()];
                    let now = Instant::now();
                    let out = filter.filter_chunk(chunk, now);
                    if filter.ready_seen() {
                        sender.mark_ready(now);
                    }
                    filtered_output.extend_from_slice(&out);
                    did_io = true;
                } else if n == 0 {
                    break;
                }

                let now = Instant::now();
                if pending_write.is_empty()
                    && let Some(next) = sender.next_due_chunk(now)
                {
                    pending_write.extend_from_slice(&next);
                    did_io = true;
                }

                if pending_write.is_empty() && !sender.is_pending() && !filter.is_active() {
                    if step == 0 && find_subslice(&filtered_output, b"\x1b]133;B\x07").is_some() {
                        step = 1;
                        pending_write.extend_from_slice(
                            b"printf 'INTEG=%s\\n' \"$PAWSH_SHELL_INTEGRATION\"\n",
                        );
                        did_io = true;
                    } else if step == 1
                        && find_subslice(&filtered_output, b"INTEG=1").is_some()
                        && find_subslice(&filtered_output, b"\x1b]133;D;0\x07").is_some()
                    {
                        step = 2;
                        pending_write.extend_from_slice(b"false\n");
                        did_io = true;
                    } else if step == 2
                        && find_subslice(&filtered_output, b"\x1b]133;D;1\x07").is_some()
                    {
                        step = 3;
                        pending_write.extend_from_slice(b"exit\n");
                        did_io = true;
                    } else if step == 3 {
                        break;
                    }
                }

                if !did_io {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }

            // Close the PTY master BEFORE killing/waiting on the child shell: on macOS XNU,
            // a shell exiting with unread bytes in the PTY output buffer blocks inside kernel
            // `ttyclose()`/`tty_drain()` (`?Es`) until the master fd is closed, which would
            // deadlock `child.wait()` if `master_fd` were still open.
            drop(master_fd);
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&fake_home);

            let text = String::from_utf8_lossy(&filtered_output);
            assert!(
                filter.ready_seen(),
                "{shell_path} (slow_rc={slow_rc}): PAWSH_R_ ready ack was never seen; output={text:?}"
            );
            assert!(
                !filter.is_active(),
                "{shell_path} (slow_rc={slow_rc}): BootstrapEchoFilter did not complete cleanly; output={text:?}"
            );
            assert!(
                text.contains("INTEG=1"),
                "{shell_path} (slow_rc={slow_rc}): PAWSH_SHELL_INTEGRATION not set; output={text:?}"
            );
            assert!(
                text.contains("\x1b]133;A\x07")
                    && text.contains("\x1b]133;B\x07")
                    && text.contains("\x1b]133;C\x07")
                    && text.contains("\x1b]133;D;0\x07")
                    && text.contains("\x1b]133;D;1\x07"),
                "{shell_path} (slow_rc={slow_rc}): missing OSC 133 marks; output={text:?}"
            );
            assert!(
                text.contains("\x1b]7;file://"),
                "{shell_path} (slow_rc={slow_rc}): missing OSC 7 CWD; output={text:?}"
            );
            assert!(
                !text.contains(&format!("PAWSH_S_{nonce}"))
                    && !text.contains(&format!("PAWSH_R_{nonce}"))
                    && !text.contains(&format!("PAWSH_E_{nonce}"))
                    && !text.contains(&b64_prefix),
                "{shell_path} (slow_rc={slow_rc}): bootstrap marker or base64 leaked into terminal output: {text:?}"
            );
        }

        run_shell_case("/bin/bash", ".bashrc", false);
        run_shell_case("/bin/bash", ".bashrc", true);
        run_shell_case("/bin/zsh", ".zshrc", false);
        run_shell_case("/bin/zsh", ".zshrc", true);
    }
}
