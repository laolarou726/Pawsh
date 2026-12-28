//! Opt-in per-host SSH remote shell-integration bootstrap (`inject_memory` and `install_remote`).
//!
//! - `InjectMemory`: transmits a leading-space, short-line (`<= 512` B header, `76`-char base64
//!   lines, safely below macOS `MAX_CANON = 1024` and Linux `N_TTY_BUF_SIZE = 4096`) POSIX
//!   bootstrap over the interactive channel. Line 0 emits an in-band ready ack (`PAWSH_R_<nonce>`)
//!   and enters a pure-POSIX `while IFS= read -r` loop so remaining chunks stream via
//!   [`BootstrapStreamSender`] only once the remote shell has finished `.bashrc`/`.zshrc` and is
//!   actively draining stdin (bypassing Readline/ZLE and preventing `TTYHOG` overflow). Detects
//!   `zsh`/`bash` at runtime and evaluates OSC 133 + OSC 7 + OSC 1337 hooks entirely in memory
//!   (writing zero files on the remote host; cleanly draining and no-oping on `sh`/`dash`/`ash`).
//! - `InstallRemote`: atomically installs `~/.config/pawsh/shell-integration.sh` (`0700` dir /
//!   `0600` file) over a dedicated SSH `exec` channel and sources it in the interactive shell,
//!   surfacing explicit bilingual warnings if remote installation fails.
//! - [`BootstrapEchoFilter`]: bounded, timeout-aware stream filter that strips ONLY the echoed
//!   bootstrap sequence delimited by `: PAWSH_S_<nonce>` .. `# PAWSH_E_<nonce>\r?\n` (plus
//!   `PAWSH_R_<nonce>` on `stty -echo` links) while preserving MOTD and prompts.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Maximum bytes buffered while searching for the echoed bootstrap sequence before flushing safely.
const MAX_ECHO_FILTER_BUFFER_BYTES: usize = 32 * 1024;
/// Maximum duration the echo filter remains active after sending the bootstrap header.
pub(crate) const BOOTSTRAP_ECHO_FILTER_TIMEOUT: Duration = Duration::from_secs(4);
/// Maximum base64 payload characters per line (RFC 2045 standard; natively accepted by GNU/BusyBox
/// `base64 -d`, macOS/BSD `base64 -D`, and `openssl base64 -d` without `-A`).
pub const BOOTSTRAP_BASE64_LINE_WIDTH: usize = 76;
/// Maximum bytes per subsequent chunk transmitted by [`BootstrapStreamSender`] (comfortably below
/// macOS `TTYHOG = 1024` and Linux `N_TTY_BUF_SIZE = 4096`).
pub const BOOTSTRAP_MAX_CHUNK_BYTES: usize = 384;
/// Pacing interval between streamed payload chunks once `PAWSH_R_<nonce>` has been observed.
const BOOTSTRAP_CHUNK_PACE: Duration = Duration::from_millis(5);
/// Maximum time [`BootstrapStreamSender`] waits for `PAWSH_R_<nonce>` before aborting body chunks
/// (so non-POSIX remote menus never receive raw base64 lines).
const BOOTSTRAP_READY_WAIT_TIMEOUT: Duration = Duration::from_millis(2_500);

/// Remote installation path relative to `${XDG_CONFIG_HOME:-$HOME/.config}`.
pub const REMOTE_INSTALL_SUBPATH: &str = "pawsh/shell-integration.sh";

/// Compact, self-contained POSIX-parseable remote shell integration script supporting `zsh`
/// and `bash` (gracefully no-oping on other POSIX shells such as `sh`/`dash`/`ash`).
pub const REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT: &str = r#"# Pawsh remote SSH shell integration (zsh / bash)
if [ -n "${PAWSH_SHELL_INTEGRATION:-}" ]; then
  return 0 2>/dev/null || true
fi
if [ -n "${ZSH_VERSION:-}" ]; then
  eval '
[[ -o interactive ]] || return 0
export PAWSH_SHELL_INTEGRATION=1
__pawsh_osc133_loaded=1
__pawsh_initialized=0
__pawsh_cmd_executed=0
__pawsh_last_ec=0
__pawsh_urlencode() {
  emulate -L zsh
  local LC_ALL=C
  local input="$1"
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
  local input="$1"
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
  if [[ "$__pawsh_initialized" == "1" ]]; then
    if [[ "$__pawsh_cmd_executed" == "1" ]]; then
      builtin printf "\033]133;D;%s\007" "$__pawsh_ec"
    fi
    __pawsh_cmd_executed=0
  else
    __pawsh_initialized=1
    builtin printf "\033]1337;SetUserVar=pawsh_shell=enNo\007"
    [[ -n "${USER:-}" ]] && pawsh_set_user_var "pawsh_user" "$USER"
    [[ -n "${HOST:-}" ]] && pawsh_set_user_var "pawsh_host" "$HOST"
  fi
  local REPLY=""
  __pawsh_urlencode "$PWD"
  builtin printf "\033]7;file://%s%s\007\033]133;A\007" "${HOST:-localhost}" "$REPLY"
  return $__pawsh_ec
}
__pawsh_post_precmd() {
  emulate -L zsh
  if [[ "${PROMPT:-}" != *"]133;B"* ]]; then
    PROMPT="${PROMPT:-}%{$(builtin printf "\033]133;B\007")%}"
  fi
  return "${__pawsh_last_ec:-0}"
}
__pawsh_preexec() {
  emulate -L zsh
  __pawsh_cmd_executed=1
  builtin printf "\033]133;C\007"
}
precmd_functions=(__pawsh_precmd "${(@)precmd_functions:#__pawsh_precmd}")
precmd_functions=("${(@)precmd_functions:#__pawsh_post_precmd}" __pawsh_post_precmd)
if builtin autoload -Uz add-zsh-hook 2>/dev/null && (( $+functions[add-zsh-hook] )); then
  add-zsh-hook preexec __pawsh_preexec
else
  preexec_functions=("${(@)preexec_functions:#__pawsh_preexec}" __pawsh_preexec)
fi
'
elif [ -n "${BASH_VERSION:-}" ]; then
  eval '
[[ $- == *i* ]] || return 0
export PAWSH_SHELL_INTEGRATION=1
__pawsh_osc133_loaded=1
__pawsh_initialized=0
__pawsh_at_prompt=0
__pawsh_cmd_executed=0
__pawsh_last_ec=0
__pawsh_urlencode() {
  local LC_ALL=C
  local input="$1" out="" i len=${#1} ch ord hex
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
  local input="$1" len=${#1} i=0 b0 b1 b2 o0 o1 o2 o3 out=""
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
  [[ -n "$key" ]] || return 0
  __pawsh_b64encode "$val"
  builtin printf "\033]1337;SetUserVar=%s=%s\007" "$key" "${__PAWSH_B64:-}"
}
__pawsh_preexec() {
  local __pawsh_ec=$?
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
  return $__pawsh_ec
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
    builtin printf "\033]1337;SetUserVar=pawsh_shell=YmFzaA==\007"
    [[ -n "${USER:-}" ]] && pawsh_set_user_var "pawsh_user" "$USER"
    [[ -n "${HOSTNAME:-}" ]] && pawsh_set_user_var "pawsh_host" "$HOSTNAME"
  fi
  __pawsh_urlencode "$PWD"
  builtin printf "\033]7;file://%s%s\007\033]133;A\007" "${HOSTNAME:-localhost}" "${__PAWSH_URLENC:-$PWD}"
  return $__pawsh_last_ec
}
__pawsh_ready() {
  if [[ "${PS1:-}" != *"]133;B"* ]]; then
    PS1="${PS1:-}\[\033]133;B\007\]"
  fi
  __pawsh_at_prompt=1
  return "${__pawsh_last_ec:-0}"
}
builtin trap "__pawsh_preexec" DEBUG
if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
  PROMPT_COMMAND=("__pawsh_precmd" "${PROMPT_COMMAND[@]}" "__pawsh_ready")
else
  __pawsh_pc="${PROMPT_COMMAND:-}"
  while [[ "$__pawsh_pc" == [[:space:]\;]* ]]; do __pawsh_pc="${__pawsh_pc#?}"; done
  while [[ "$__pawsh_pc" == *[[:space:]\;] ]]; do __pawsh_pc="${__pawsh_pc%?}"; done
  if [[ -n "$__pawsh_pc" ]]; then
    PROMPT_COMMAND="__pawsh_precmd;${__pawsh_pc};__pawsh_ready"
  else
    PROMPT_COMMAND="__pawsh_precmd;__pawsh_ready"
  fi
  unset __pawsh_pc
fi
'
fi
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
/// - Line 0 (`~430` bytes): starts with a leading space (respecting `ignorespace` /
///   `HIST_IGNORE_SPACE`), prints `PAWSH_R_<nonce>` once actually executed by the remote shell,
///   then reads base64 lines via POSIX `while IFS= read -r` until `# PAWSH_E_<nonce>` (bypassing
///   Readline/ZLE and avoiding `zsh` `nointeractivecomments` parse errors).
/// - Body lines (`76` chars each): standard MIME-wrapped base64 decoded by GNU/BusyBox `base64 -d`,
///   macOS/BSD `base64 -D`, or `openssl base64 -d` (no `-A` required).
/// - Final line (`# PAWSH_E_<nonce>\n`): terminates the `read` loop and [`BootstrapEchoFilter`].
///
/// Writes zero files to the remote host and cleanly drains + no-ops on non-bash/zsh POSIX shells.
pub fn build_in_memory_bootstrap_command(nonce: &str) -> String {
    let b64 = encode_base64(REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes());
    let wrapped = wrap_ascii_lines(&b64, BOOTSTRAP_BASE64_LINE_WIDTH);
    format!(
        " : PAWSH_S_{nonce}; printf '%s%s\\n' 'PAWSH_R_' '{nonce}'; __pawsh_s=\"$(while IFS= read -r __pawsh_l; do [ \"$__pawsh_l\" = '# PAWSH''_E_{nonce}' ] && break; printf '%s\\n' \"$__pawsh_l\"; done | tr -d '\\r' | (command base64 -d 2>/dev/null || command base64 -D 2>/dev/null || command openssl base64 -d 2>/dev/null))\"; [ -n \"${{BASH_VERSION:-}}${{ZSH_VERSION:-}}\" ] && eval \"$__pawsh_s\" 2>/dev/null; unset __pawsh_s\n{wrapped}\n# PAWSH_E_{nonce}\n"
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
/// Sends chunk 0 (the compact POSIX header line) immediately after `request_shell`, waits for
/// `PAWSH_R_<nonce>` (proving the remote shell finished startup and entered `while IFS= read -r`),
/// and then streams remaining `<= 384`-byte chunks paced cleanly so remote PTY queues never overflow.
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

    /// Pops chunk 0 (` : PAWSH_S_<nonce>; ...`) for immediate transmission after `request_shell`.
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

/// Builds the dedicated SSH `exec` command for `InstallRemote` that atomically writes
/// `${XDG_CONFIG_HOME:-$HOME/.config}/pawsh/shell-integration.sh` with private `0700`/`0600`
/// permissions and exits non-zero with stderr diagnostics on failure.
pub fn build_remote_install_exec_command() -> String {
    let b64 = encode_base64(REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT.as_bytes());
    format!(
        "sh -c 'dir=\"${{XDG_CONFIG_HOME:-$HOME/.config}}/pawsh\" && mkdir -p \"$dir\" && chmod 700 \"$dir\" && tmp=\"$dir/.shell-integration.sh.tmp.$$\" && (printf \"%s\" \"{b64}\" | (command base64 -d 2>/dev/null || command base64 -D 2>/dev/null || command openssl base64 -d -A 2>/dev/null)) > \"$tmp\" && [ -s \"$tmp\" ] && chmod 600 \"$tmp\" && mv -f \"$tmp\" \"$dir/shell-integration.sh\"'"
    )
}

/// Builds the leading-space single-line interactive command that sources the installed
/// `~/.config/pawsh/shell-integration.sh` script for `InstallRemote`.
pub fn build_remote_source_command(nonce: &str) -> String {
    format!(
        " : PAWSH_S_{nonce}; [ -n \"${{BASH_VERSION:-}}${{ZSH_VERSION:-}}\" ] && [ -r \"${{XDG_CONFIG_HOME:-$HOME/.config}}/{REMOTE_INSTALL_SUBPATH}\" ] && . \"${{XDG_CONFIG_HOME:-$HOME/.config}}/{REMOTE_INSTALL_SUBPATH}\" 2>/dev/null; : '# PAWSH_E_{nonce}'\n"
    )
}

/// Bounded startup stream filter that removes ONLY the echoed bootstrap sequence delimited by
/// `: PAWSH_S_<nonce>` .. `# PAWSH_E_<nonce>\r?\n` (and `PAWSH_R_<nonce>\r?\n` on `stty -echo`
/// links), keeping all MOTD/banners before it and all prompts/OSC 133 sequences after it untouched.
pub struct BootstrapEchoFilter {
    start_marker: Vec<u8>,
    ready_marker: Vec<u8>,
    end_marker: Vec<u8>,
    ready_seen: bool,
    deadline: Instant,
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
        Self::new_at(nonce, Instant::now() + timeout)
    }

    pub(crate) fn new_at(nonce: &str, deadline: Instant) -> Self {
        Self {
            start_marker: format!(": PAWSH_S_{nonce}").into_bytes(),
            ready_marker: format!("PAWSH_R_{nonce}").into_bytes(),
            end_marker: format!("# PAWSH_E_{nonce}").into_bytes(),
            ready_seen: false,
            deadline,
            state: EchoFilterState::SeekingStart,
            buf: Vec::new(),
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
                    let start_pos = find_subslice(&self.buf, &self.start_marker);
                    let ready_pos = (!self.ready_seen)
                        .then(|| find_subslice(&self.buf, &self.ready_marker))
                        .flatten();

                    match (start_pos, ready_pos) {
                        (Some(pos), Some(rpos)) if rpos < pos => {
                            // `stty -echo` or out-of-order ready line appeared before any start echo.
                            self.ready_seen = true;
                            out.extend_from_slice(&self.buf[..rpos]);
                            let mut end = rpos + self.ready_marker.len();
                            if self.buf.get(end) == Some(&b'\r') {
                                end += 1;
                            }
                            if self.buf.get(end) == Some(&b'\n') {
                                end += 1;
                            }
                            self.buf.drain(..end);
                            continue;
                        }
                        (Some(pos), _) => {
                            // Also swallow a single leading space preceding `: PAWSH_S_<nonce>`.
                            let cut = if pos > 0 && self.buf[pos - 1] == b' ' {
                                pos - 1
                            } else {
                                pos
                            };
                            out.extend_from_slice(&self.buf[..cut]);
                            self.buf.drain(..pos + self.start_marker.len());
                            self.state = EchoFilterState::SkippingLine;
                            continue;
                        }
                        (None, Some(rpos)) => {
                            // `stty -echo`: remote shell printed `PAWSH_R_<nonce>` without echoing
                            // `: PAWSH_S_<nonce>`. Strip just the ready marker line and keep output flowing.
                            self.ready_seen = true;
                            let mut end = rpos + self.ready_marker.len();
                            if end == self.buf.len() {
                                // Wait for trailing CR/LF before draining.
                                break;
                            }
                            out.extend_from_slice(&self.buf[..rpos]);
                            if self.buf.get(end) == Some(&b'\r') {
                                end += 1;
                            }
                            if self.buf.get(end) == Some(&b'\n') {
                                end += 1;
                            }
                            self.buf.drain(..end);
                            continue;
                        }
                        (None, None) => {}
                    }

                    // Keep only enough tail bytes to catch a split start or ready marker.
                    let keep = self
                        .start_marker
                        .len()
                        .max(self.ready_marker.len())
                        .saturating_add(1);
                    if self.buf.len() > keep {
                        let emit_len = self.buf.len() - keep;
                        out.extend_from_slice(&self.buf[..emit_len]);
                        self.buf.drain(..emit_len);
                    }
                    break;
                }
                EchoFilterState::SkippingLine => {
                    if !self.ready_seen && find_subslice(&self.buf, &self.ready_marker).is_some() {
                        self.ready_seen = true;
                    }
                    if let Some(pos) = find_subslice(&self.buf, &self.end_marker) {
                        let mut end = pos + self.end_marker.len();
                        // Consume optional closing quote (used by `InstallRemote` `: '# PAWSH_E_...'`)
                        // plus trailing CR/LF (and wait if chunk ended right before them).
                        if self.buf.get(end) == Some(&b'\'') {
                            end += 1;
                        }
                        if end == self.buf.len() {
                            break;
                        }
                        if self.buf.get(end) == Some(&b'\r') {
                            end += 1;
                        }
                        if self.buf.get(end) == Some(&b'\n') {
                            end += 1;
                        }
                        self.buf.drain(..end);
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

    /// Returns the remaining duration until timeout when actively buffering bytes.
    pub fn next_flush_deadline(&self) -> Option<Instant> {
        if self.state != EchoFilterState::Done && !self.buf.is_empty() {
            Some(self.deadline)
        } else {
            None
        }
    }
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
                "base64 line exceeded {} chars: {}",
                BOOTSTRAP_BASE64_LINE_WIDTH,
                body_line.len()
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

        let install = build_remote_install_exec_command();
        assert!(install.contains("mkdir -p"));
        assert!(install.contains("chmod 700"));
        assert!(install.contains("chmod 600"));
        assert!(install.contains("mv -f"));
        assert!(install.contains("shell-integration.sh"));

        let src = build_remote_source_command("def456");
        assert!(src.starts_with(" : PAWSH_S_def456; "));
        assert!(src.ends_with(": '# PAWSH_E_def456'\n"));
        assert!(src.contains(REMOTE_INSTALL_SUBPATH));
        assert_eq!(split_bootstrap_chunks(&src).len(), 1);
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

        // Once PAWSH_R_ arrives, chunks pace out cleanly and drain to empty.
        sender.mark_ready(now + Duration::from_millis(60));
        let mut sent = first;
        let mut t = now + Duration::from_millis(60);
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
