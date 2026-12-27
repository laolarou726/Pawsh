# Fluent translation catalog `SshNoticeKey` (`ssh_notice.*`) — English (`en`)
ssh_notice-agent_forwarding_denied = SSH server denied agent forwarding for { $host }
ssh_notice-x11_forwarding_denied = SSH server denied X11 forwarding for { $host }
ssh_notice-env_vars_rejected = SSH server rejected environment variables on { $host }: { $vars }
ssh_notice-pty_allocation_denied = SSH server denied PTY allocation for { $host }
ssh_notice-credential_save_failed = Could not save SSH credential to { $backend }: { $detail }
ssh_notice-prompt_timed_out = SSH interactive prompt timed out after { $secs }s
ssh_notice-remote_shell_integration_failed = Remote shell integration install failed on { $host }: { $detail }
ssh_notice-totp_auto_filled = Auto-filled TOTP code for { $host }
ssh_notice-totp_auto_fill_rejected = Auto-filled TOTP code was rejected by { $host }. Enter code manually.
ssh_notice-fido2_pin_invalid = Incorrect FIDO2 PIN. Please try again.
