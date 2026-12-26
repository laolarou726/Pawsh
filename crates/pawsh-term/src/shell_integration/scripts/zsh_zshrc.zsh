# Pawsh automatic shell integration shim (.zshrc)
__pawsh_zdot_self="${PAWSH_ZDOTDIR:-${ZDOTDIR:-}}"

if [[ -n "${PAWSH_ORIG_ZDOTDIR_SET:-}" ]]; then
  export ZDOTDIR="$PAWSH_ORIG_ZDOTDIR"
  __pawsh_user_zdotdir="$PAWSH_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
  __pawsh_user_zdotdir="$HOME"
fi

# Suppress any legacy rc-patched Pawsh block while sourcing user's .zshrc to avoid duplicate marks.
__pawsh_had_legacy_guard="${__pawsh_osc133_loaded+1}"
__pawsh_osc133_loaded=1
if [[ -r "${__pawsh_user_zdotdir}/.zshrc" ]]; then
  builtin source "${__pawsh_user_zdotdir}/.zshrc"
fi
if [[ -z "$__pawsh_had_legacy_guard" ]]; then
  unset __pawsh_osc133_loaded
fi
unset __pawsh_had_legacy_guard

if [[ -n "${ZDOTDIR:-}" && "$ZDOTDIR" != "$__pawsh_zdot_self" ]]; then
  PAWSH_ORIG_ZDOTDIR="$ZDOTDIR"
  PAWSH_ORIG_ZDOTDIR_SET=1
fi

if [[ -r "${__pawsh_zdot_self}/pawsh_init.zsh" ]]; then
  builtin source "${__pawsh_zdot_self}/pawsh_init.zsh"
fi

# Login shells continue to .zlogin; non-login shells restore ZDOTDIR immediately.
if [[ -o login && -n "$__pawsh_zdot_self" ]]; then
  export ZDOTDIR="$__pawsh_zdot_self"
else
  unset PAWSH_ZDOTDIR PAWSH_ORIG_ZDOTDIR PAWSH_ORIG_ZDOTDIR_SET __pawsh_zdot_self __pawsh_user_zdotdir
fi
