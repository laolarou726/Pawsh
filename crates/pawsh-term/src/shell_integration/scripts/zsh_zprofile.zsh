# Pawsh automatic shell integration shim (.zprofile)
__pawsh_zdot_self="${PAWSH_ZDOTDIR:-${ZDOTDIR:-}}"

if [[ -n "${PAWSH_ORIG_ZDOTDIR_SET:-}" ]]; then
  export ZDOTDIR="$PAWSH_ORIG_ZDOTDIR"
  __pawsh_user_zdotdir="$PAWSH_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
  __pawsh_user_zdotdir="$HOME"
fi

if [[ -r "${__pawsh_user_zdotdir}/.zprofile" ]]; then
  builtin source "${__pawsh_user_zdotdir}/.zprofile"
fi

if [[ -n "${ZDOTDIR:-}" && "$ZDOTDIR" != "$__pawsh_zdot_self" ]]; then
  PAWSH_ORIG_ZDOTDIR="$ZDOTDIR"
  PAWSH_ORIG_ZDOTDIR_SET=1
fi

if [[ -o interactive && -n "$__pawsh_zdot_self" ]]; then
  export ZDOTDIR="$__pawsh_zdot_self"
fi
