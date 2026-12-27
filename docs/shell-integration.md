# Pawsh Shell Integration Guide

Pawsh ships **automatic, zero-rc-edit shell integration** for **`zsh`**, **`bash`**, **`fish`**, **PowerShell (`pwsh` / Windows PowerShell)**, and **Nushell (`nu`)**, plus opt-in **SSH remote shell-integration bootstrap**. Out of the box, Pawsh never modifies your `~/.zshrc`, `~/.bashrc`, `config.fish`, or `$PROFILE`.

---

## 1. What Shell Integration Unlocks

When shell integration is active in a local or remote session, your shell emits lightweight terminal escape markers that power:

- **OSC 133 Prompt Navigation & Command Actions:** Jump between prompts (`Cmd+Up` / `Cmd+Down` on macOS, `Ctrl+Alt+Up` / `Ctrl+Alt+Down` on Windows & Linux), select or copy the last command's output (`Cmd+Opt+A` / `Ctrl+Alt+A`), copy the last command, or rerun it through Pawsh's `PROD`/`STAGING` command guard.
- **Semantic Command Blocks (`pawsh.command_blocks`):** Visual command gutters showing exit codes, run duration, collapse/expand, and scrollbar/minimap prompt ticks.
- **Command History & Ghost Text:** Accurate command recording into Pawsh's pure-Rust `redb` history store (`history.redb`) with exit codes, working directory, fish-style inline ghost text, `Ctrl+R` search, and the History Side Panel (`pawsh.history`).
- **Working Directory Tracking (`OSC 7`):** Powers SFTP **Follow CWD**, opening new tabs/splits in the current directory, and path-aware IntelliSense.
- **Long-Command Notifications & Context Chips:** Triggers desktop/push notifications when slow commands finish and attaches exact last-command context chips in AI Assistant 2.0.

---

## 2. Configuration Modes (`terminal.shell_integration`)

Configure shell integration in **Preferences → Terminal → Shell Integration** or in `config.toml`:

```toml
[terminal]
shell_integration = "auto" # "auto" (default) | "manual" | "off"
```

| Mode | Behavior |
| :--- | :--- |
| **`"auto"`** *(default)* | Automatically injects Pawsh's embedded shell scripts at PTY spawn time without editing any user dotfiles. |
| **`"manual"`** | Disables automatic spawn-time injection so you can manage or source shell hooks manually in your own rc files. |
| **`"off"`** | Completely disables automatic injection for local sessions. |

You can also disable automatic injection for an individual command or profile by setting `PAWSH_DISABLE_SHELL_INTEGRATION=1` in the environment. Pawsh automatically skips injection whenever a shell is invoked non-interactively (e.g., `-c`, `-f`, `--norc`, `-File`, `-NoProfile`, or executing a script file) or when `PAWSH_SHELL_INTEGRATION` is already set.

---

## 3. How Zero-RC-Edit Automatic Injection Works

At launch, Pawsh materializes its embedded shell scripts into a private, content-addressed cache directory (`<cache_dir>/pawsh/shell-integration/v-<16-char-sha256>/`, created atomically with `0700` directory and `0600` file permissions on Unix). Your dotfiles are never opened for writing.

| Shell | Injection Mechanism | User Dotfile Preservation |
| :--- | :--- | :--- |
| **Zsh (`zsh`)** | Sets `ZDOTDIR` to `<bundle>/zsh` containing `.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`, and `pawsh_init.zsh`. | Saves your existing `ZDOTDIR` in `PAWSH_ORIG_ZDOTDIR` (or defaults to `$HOME`), restores `ZDOTDIR` before sourcing your own `.zshenv`/`.zprofile`/`.zshrc`/`.zlogin` in exact Zsh startup order, and then loads `pawsh_init.zsh`. |
| **Bash (`bash`)** | Invokes `bash --rcfile <bundle>/bash/pawsh_bashrc.bash` (for `-l`/`--login` shells, strips `-l` and sets `PAWSH_BASH_LOGIN=1`). | For login shells, sources `/etc/profile` and the first existing file of `~/.bash_profile`, `~/.bash_login`, or `~/.profile`. For non-login shells, sources `/etc/bash.bashrc` (or `/etc/bashrc`) and `~/.bashrc`. Preserves existing string or Bash 5.1+ array `PROMPT_COMMAND` and existing `DEBUG` traps. |
| **Fish (`fish`)** | Prepends `<bundle>/fish` to `XDG_DATA_DIRS` (preserving your existing `XDG_DATA_DIRS` or `/usr/local/share:/usr/share`). | Fish automatically loads `fish/vendor_conf.d/pawsh_shell_integration.fish` and defers wrapping `fish_prompt` until the first prompt event so your custom `config.fish` prompt stays intact. |
| **PowerShell (`pwsh`, `powershell`)** | Appends `-NoExit -Command ". '<escaped>/pwsh/pawsh_init.ps1'"`. | Runs after your `$PROFILE` loads, wraps `function:prompt` and `PSConsoleHostReadLine`, and preserves `$?`, `$LASTEXITCODE`, and `$Error`. |
| **Nushell (`nu`)** | Passes `-e "source '<bundle>/nu/pawsh_init.nu'"`. | Appends closures to `$env.config.hooks.pre_prompt` and `$env.config.hooks.pre_execution` and wraps `$env.PROMPT_COMMAND` cleanly. |

> **Coexistence with Legacy RC Patches:** While sourcing your `.zshrc` or `.bashrc` in `auto` mode, Pawsh temporarily guards `__pawsh_osc133_loaded=1` so any old Pawsh 1.x rc-file block does not emit duplicate markers until you remove it.

---

## 4. Signals Emitted (OSC 133, OSC 7 & OSC 1337)

All five shells emit a consistent, idempotent set of escape sequences:

### OSC 133 — Semantic Prompt & Command Marks

| Sequence | Meaning | Emitted When |
| :--- | :--- | :--- |
| `ESC ] 133 ; A BEL` | **Prompt Start** | Immediately before the shell draws the prompt. |
| `ESC ] 133 ; B BEL` | **Prompt End / Command Start** | Immediately after the prompt finishes, right before user input begins. |
| `ESC ] 133 ; C BEL` | **Command Executed** | Right after pressing Enter, immediately before the command starts producing output. |
| `ESC ] 133 ; D ; <code> BEL` | **Command Finished** | After the command finishes (before the next `133;A`), carrying the exact exit status `<code>`. |

### OSC 7 — Working Directory Sync

```text
ESC ] 7 ; file://<hostname><percent-encoded-path> BEL
```

Emitted at every prompt so Pawsh tracks your exact directory (including paths containing spaces, Unicode characters, or Windows drive letters like `file:///C:/Users/Dev`).

### OSC 1337 — User Metadata (`SetUserVar`)

```text
ESC ] 1337 ; SetUserVar=<key>=<base64-utf8-value> BEL
```

On session start, Pawsh automatically reports `pawsh_shell`, `pawsh_user`, and `pawsh_host`. You can also emit custom variables from your own scripts or prompt hooks using the injected helper function:

```bash
# Zsh / Bash / Fish
pawsh_set_user_var my_env "staging"
```

```powershell
# PowerShell
Set-PawshUserVar -Name "my_env" -Value "staging"
```

```nu
# Nushell
pawsh_set_user_var "my_env" "staging"
```

---

## 5. Removing Legacy 1.x RC-File Patches

If you used an earlier Pawsh 1.x release that inserted `# >>> Pawsh OSC 133 Command Blocks >>>` … `# <<< Pawsh OSC 133 Command Blocks <<<` blocks into `~/.zshrc`, `~/.bashrc`, `~/.bash_profile`, `~/.config/fish/config.fish`, or your PowerShell `$PROFILE`, Pawsh provides a safe migration utility:

1. Open **Preferences → Terminal → Shell Integration** and click **Remove Legacy Shell Integration** — or open the Command Palette (`Cmd+K` / `Ctrl+Shift+K`) and run **`core.remove_legacy_shell_integration`**.
2. Pawsh first runs a **read-only scan** across all candidate rc files (`$ZDOTDIR/.zshrc`, `~/.zshrc`, `~/.bashrc`, `~/.bash_profile`, `$XDG_CONFIG_HOME/fish/config.fish`, PowerShell `$PROFILE`) and previews every detected block and line count.
3. Confirming removes **only** the Pawsh-managed block via atomic writes:
   - Follows symlinks so dotfile managers (GNU Stow, chezmoi, Nix, bare git repos) remain intact.
   - Preserves existing Unix file permissions, UTF-8 BOMs, and `\r\n` vs `\n` line endings.
   - Refuses to edit any file containing a malformed/unclosed marker (reporting it for manual inspection instead).

---

## 6. SSH Remote Shell Integration Bootstrap

Remote SSH sessions default to **`Off`** so Pawsh never sends unexpected input to routers, switches, or restricted menu shells. You can opt in per SSH host in **SSH Host Editor → Remote Shell Integration** (`remote_shell_integration`):

| Mode | Config Value | How It Works |
| :--- | :--- | :--- |
| **Off** *(default)* | `off` | Sends nothing automatically; remote shells still work if they emit OSC 133 / OSC 7 natively. |
| **In-Memory** | `inject_memory` | Writes **zero files** on the remote host. Streams a leading-space, short-line (`<= 384` B chunks, 76-char RFC 2045 base64 lines safely below `MAX_CANON = 1024`) POSIX bootstrap after receiving an in-band ready acknowledgement (`PAWSH_R_<nonce>`). A bounded timeout-aware echo filter hides only the bootstrap sequence while keeping MOTD and prompts intact. Activates `zsh`/`bash` OSC 133/7/1337 hooks in memory and cleanly no-ops on `sh`/`dash`/`ash`. |
| **Install to `~/.config/pawsh`** | `install_remote` | Atomically installs `~/.config/pawsh/shell-integration.sh` (`0700` dir / `0600` file) over a dedicated SSH `exec` channel and sources it in the interactive shell. Surfaces an explicit bilingual session warning if remote installation fails (without breaking the SSH connection). |

---

## 7. Troubleshooting

### Verify Shell Integration Is Active

Inside a Pawsh terminal tab, check:

```bash
echo "PAWSH_SHELL_INTEGRATION=${PAWSH_SHELL_INTEGRATION:-unset}"
```

If it prints `1`, Pawsh's embedded script loaded cleanly.

### Custom Prompt Themes (Starship, Powerlevel10k, Oh My Posh)

- **Zsh (`precmd_functions`):** Pawsh prepends `__pawsh_precmd` (so `$?` is captured before prompt themes run) and appends `__pawsh_post_precmd` (so dynamically rewritten `$PROMPT` values still end with `133;B`). If you use Powerlevel10k instant prompt or Starship and notice missing command boundaries, verify your prompt does not overwrite `precmd_functions` completely rather than appending to it.
- **Bash (`PROMPT_COMMAND`):** Pawsh preserves both string and Bash 5.1+ array `PROMPT_COMMAND` entries as well as pre-existing `DEBUG` traps. If an external tool replaces `trap ... DEBUG` *after* `.bashrc` finishes, wrap or chain it instead of clobbering `DEBUG`.
- **Fish:** Pawsh wraps `fish_prompt` lazily on the first prompt event so custom `fish_prompt` functions defined in `config.fish` are preserved.

### Custom `ZDOTDIR` in Zsh

If you set a custom `ZDOTDIR` in `~/.zshenv` or your login environment, Pawsh detects it before launch (`PAWSH_ORIG_ZDOTDIR`), sources `${PAWSH_ORIG_ZDOTDIR}/.zshrc`, and restores `ZDOTDIR` automatically when startup finishes.

### `tmux` and Nested Multiplexers

Inside `tmux`, ensure passthrough or standard OSC handling is enabled if you want OSC 7/133 markers from inner panes to reach Pawsh, or use Pawsh's native `tmux -CC` control-mode integration (`pawsh.mux`).

### Non-POSIX Remote SSH Targets (Network Gear, Bastion Menus)

Keep **Remote Shell Integration** set to **`Off`** for switches, firewalls, serial-over-SSH consoles, or forced-command jump hosts. In `InjectMemory` mode, Pawsh waits at most 2.5 seconds for the POSIX ready ack (`PAWSH_R_<nonce>`) and aborts streaming body chunks if a non-POSIX menu does not respond, but keeping `Off` is cleanest for non-shell appliances.

### Temporarily Bypassing Automatic Injection

Launch a shell with `PAWSH_DISABLE_SHELL_INTEGRATION=1` in its profile environment or set `terminal.shell_integration = "off"` in `config.toml` to isolate whether an issue is caused by shell integration vs. your own dotfiles.
