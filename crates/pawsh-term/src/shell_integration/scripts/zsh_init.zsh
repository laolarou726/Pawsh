# Pawsh shell integration for Zsh
# Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar.
[[ -o interactive ]] || return 0
if [[ -n "${PAWSH_SHELL_INTEGRATION:-}" ]]; then
  return 0
fi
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
        builtin printf -v ord '%d' "'$ch"
        builtin printf -v hex '%%%02X' "$(( ord & 0xFF ))"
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
    builtin printf -v b0 '%d' "'${input[i]}"
    b0=$(( b0 & 0xFF ))
    if (( i + 1 <= len )); then
      builtin printf -v b1 '%d' "'${input[i+1]}"
      b1=$(( b1 & 0xFF ))
    else
      b1=-1
    fi
    if (( i + 2 <= len )); then
      builtin printf -v b2 '%d' "'${input[i+2]}"
      b2=$(( b2 & 0xFF ))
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
  local key="${1:-}"
  local val="${2:-}"
  [[ -n "$key" ]] || return 0
  local REPLY=""
  __pawsh_b64encode "$val"
  builtin printf '\033]1337;SetUserVar=%s=%s\007' "$key" "$REPLY"
}

__pawsh_precmd() {
  local __pawsh_ec=$?
  emulate -L zsh
  __pawsh_last_ec=$__pawsh_ec
  if [[ "$__pawsh_initialized" == "1" ]]; then
    if [[ "$__pawsh_cmd_executed" == "1" ]]; then
      builtin printf '\033]133;D;%s\007' "$__pawsh_ec"
    fi
    __pawsh_cmd_executed=0
  else
    __pawsh_initialized=1
    builtin printf '\033]1337;SetUserVar=pawsh_shell=enNo\007'
    [[ -n "${USER:-}" ]] && pawsh_set_user_var "pawsh_user" "$USER"
    [[ -n "${HOST:-}" ]] && pawsh_set_user_var "pawsh_host" "$HOST"
  fi
  local REPLY=""
  __pawsh_urlencode "$PWD"
  builtin printf '\033]7;file://%s%s\007\033]133;A\007' "${HOST:-localhost}" "$REPLY"
  return $__pawsh_ec
}

__pawsh_post_precmd() {
  emulate -L zsh
  if [[ "${PROMPT:-}" != *"]133;B"* ]]; then
    PROMPT="${PROMPT:-}%{"$'\033]133;B\007'"%}"
  fi
  return "${__pawsh_last_ec:-0}"
}

__pawsh_preexec() {
  emulate -L zsh
  __pawsh_cmd_executed=1
  builtin printf '\033]133;C\007'
}

# Prepend __pawsh_precmd so it observes the exact command exit code before any user precmd
# hooks, and append __pawsh_post_precmd so dynamically generated prompts always retain 133;B.
precmd_functions=(__pawsh_precmd "${(@)precmd_functions:#__pawsh_precmd}")
precmd_functions=("${(@)precmd_functions:#__pawsh_post_precmd}" __pawsh_post_precmd)
if builtin autoload -Uz add-zsh-hook 2>/dev/null && (( $+functions[add-zsh-hook] )); then
  add-zsh-hook preexec __pawsh_preexec
else
  preexec_functions=("${(@)preexec_functions:#__pawsh_preexec}" __pawsh_preexec)
fi
