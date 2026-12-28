# Pawsh shell integration for Bash (compatible with Bash 3.2+ and Bash 5.1+ array PROMPT_COMMAND)
# Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar.
[[ $- == *i* ]] || return 0
if [[ -n "${__pawsh_osc133_loaded:-}" ]]; then
  return 0
fi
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
        builtin printf -v ord '%d' "'$ch"
        builtin printf -v hex '%%%02X' "$(( ord & 0xFF ))"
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
    builtin printf -v b0 '%d' "'${input:i:1}"
    b0=$(( b0 & 0xFF ))
    if (( i + 1 < len )); then
      builtin printf -v b1 '%d' "'${input:i+1:1}"
      b1=$(( b1 & 0xFF ))
    else
      b1=-1
    fi
    if (( i + 2 < len )); then
      builtin printf -v b2 '%d' "'${input:i+2:1}"
      b2=$(( b2 & 0xFF ))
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
  builtin printf '\033]1337;SetUserVar=%s=%s\007' "$key" "${__PAWSH_B64:-}"
}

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
        builtin printf '\033]133;C\007'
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
      builtin printf '\033]133;D;%s\007' "$__pawsh_last_ec"
    fi
    __pawsh_cmd_executed=0
  else
    __pawsh_initialized=1
    builtin printf '\033]1337;SetUserVar=pawsh_shell=YmFzaA==\007'
    if [[ -n "${USER:-}" ]]; then pawsh_set_user_var "pawsh_user" "$USER"; fi
    if [[ -n "${HOSTNAME:-}" ]]; then pawsh_set_user_var "pawsh_host" "$HOSTNAME"; fi
  fi
  __pawsh_urlencode "${PWD:-}"
  builtin printf '\033]7;file://%s%s\007\033]133;A\007' "${HOSTNAME:-localhost}" "${__PAWSH_URLENC:-${PWD:-}}"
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

builtin trap '__pawsh_preexec' DEBUG
