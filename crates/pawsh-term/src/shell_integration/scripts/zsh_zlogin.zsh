# Pawsh automatic shell integration shim (.zlogin)
if [[ -n "${PAWSH_ORIG_ZDOTDIR_SET:-}" ]]; then
  export ZDOTDIR="$PAWSH_ORIG_ZDOTDIR"
  __pawsh_user_zdotdir="$PAWSH_ORIG_ZDOTDIR"
else
  unset ZDOTDIR
  __pawsh_user_zdotdir="$HOME"
fi

unset PAWSH_ZDOTDIR PAWSH_ORIG_ZDOTDIR PAWSH_ORIG_ZDOTDIR_SET __pawsh_zdot_self

if [[ -r "${__pawsh_user_zdotdir}/.zlogin" ]]; then
  builtin source "${__pawsh_user_zdotdir}/.zlogin"
fi

unset __pawsh_user_zdotdir
