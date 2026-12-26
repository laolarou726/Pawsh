# Pawsh automatic shell integration shim (.zshenv)
# Restores user's ZDOTDIR while running their .zshenv, then keeps Pawsh's shim
# active only for interactive shells so .zprofile/.zshrc/.zlogin run in standard order.
if [[ -n "${PAWSH_ZDOTDIR:-}" ]]; then
  __pawsh_zdot_self="$PAWSH_ZDOTDIR"
else
  __pawsh_zdot_self="${ZDOTDIR:-}"
fi

if [[ -n "${PAWSH_ORIG_ZDOTDIR_SET:-}" ]]; then
  export ZDOTDIR="$PAWSH_ORIG_ZDOTDIR"
  __pawsh_user_zdotdir="$PAWSH_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
  __pawsh_user_zdotdir="$HOME"
fi

if [[ -r "${__pawsh_user_zdotdir}/.zshenv" ]]; then
  builtin source "${__pawsh_user_zdotdir}/.zshenv"
fi

# Capture if user's .zshenv explicitly reassigned ZDOTDIR.
if [[ -n "${ZDOTDIR:-}" && "$ZDOTDIR" != "$__pawsh_zdot_self" ]]; then
  PAWSH_ORIG_ZDOTDIR="$ZDOTDIR"
  PAWSH_ORIG_ZDOTDIR_SET=1
fi

if [[ -o interactive && -n "$__pawsh_zdot_self" ]]; then
  export ZDOTDIR="$__pawsh_zdot_self"
else
  unset PAWSH_ZDOTDIR PAWSH_ORIG_ZDOTDIR PAWSH_ORIG_ZDOTDIR_SET __pawsh_zdot_self __pawsh_user_zdotdir
fi
