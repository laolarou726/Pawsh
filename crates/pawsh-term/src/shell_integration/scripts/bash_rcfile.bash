# Pawsh automatic shell integration wrapper for Bash (--rcfile)
# Preserves standard Bash login and non-login startup file order without modifying user rc files.
__pawsh_rc_dir="${BASH_SOURCE[0]%/*}"

if [[ "${PAWSH_BASH_LOGIN:-}" == "1" ]]; then
  unset PAWSH_BASH_LOGIN
  if [[ -r /etc/profile ]]; then
    builtin source /etc/profile
  fi
  # Suppress any legacy rc-patched Pawsh block while sourcing user login files.
  __pawsh_had_legacy_guard="${__pawsh_osc133_loaded+1}"
  __pawsh_osc133_loaded=1
  if [[ -r "${HOME}/.bash_profile" ]]; then
    builtin source "${HOME}/.bash_profile"
  elif [[ -r "${HOME}/.bash_login" ]]; then
    builtin source "${HOME}/.bash_login"
  elif [[ -r "${HOME}/.profile" ]]; then
    builtin source "${HOME}/.profile"
  fi
  if [[ -z "${__pawsh_had_legacy_guard:-}" ]]; then
    unset __pawsh_osc133_loaded
  fi
  unset __pawsh_had_legacy_guard
else
  if [[ -r /etc/bash.bashrc ]]; then
    builtin source /etc/bash.bashrc
  elif [[ -r /etc/bashrc ]]; then
    builtin source /etc/bashrc
  fi
  # Suppress any legacy rc-patched Pawsh block while sourcing user ~/.bashrc.
  __pawsh_had_legacy_guard="${__pawsh_osc133_loaded+1}"
  __pawsh_osc133_loaded=1
  if [[ -r "${HOME}/.bashrc" ]]; then
    builtin source "${HOME}/.bashrc"
  fi
  if [[ -z "${__pawsh_had_legacy_guard:-}" ]]; then
    unset __pawsh_osc133_loaded
  fi
  unset __pawsh_had_legacy_guard
fi

if [[ -r "${__pawsh_rc_dir}/pawsh_init.bash" ]]; then
  builtin source "${__pawsh_rc_dir}/pawsh_init.bash"
fi
unset __pawsh_rc_dir
