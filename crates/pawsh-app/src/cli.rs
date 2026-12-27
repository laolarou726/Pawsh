//! Core CLI flag parser supporting built-in core switches, dynamic plugin-registered flags,
//! single-instance launch controls (`--reuse-instance` / `--new-instance`), and the headless
//! `pawsh cli <subcommand>` remote-control interface (`P2.2`).

use pawsh_core::{LocalShellConfig, SessionTarget};
use pawsh_plugin_api::CliFlagSpec;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Cardinal split direction accepted by `pawsh cli split-pane --direction <dir>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CliSplitDirection {
    #[default]
    Right,
    Down,
    Left,
    Up,
}

impl CliSplitDirection {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "right" | "r" => Some(Self::Right),
            "down" | "bottom" | "d" => Some(Self::Down),
            "left" | "l" => Some(Self::Left),
            "up" | "top" | "u" => Some(Self::Up),
            _ => None,
        }
    }
}

/// Headless remote-control subcommands parsed under `pawsh cli <subcommand>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliSubcommand {
    /// `pawsh cli new-window [--cwd <dir>]`
    NewWindow { cwd: Option<PathBuf> },
    /// `pawsh cli new-tab [--cwd <dir>] [--profile <name>] [--cmd <command...>]`
    NewTab {
        cwd: Option<PathBuf>,
        profile: Option<String>,
        cmd: Option<String>,
    },
    /// `pawsh cli split-pane [--direction right|down|left|up] [--cwd <dir>] [--session <id>]`
    SplitPane {
        direction: CliSplitDirection,
        cwd: Option<PathBuf>,
        session: Option<String>,
    },
    /// `pawsh cli send-text [--session <id>] [--no-newline] <text>`
    SendText {
        session: Option<String>,
        no_newline: bool,
        text: String,
    },
    /// `pawsh cli get-text [--session <id>] [--scrollback] [--lines <n>]`
    GetText {
        session: Option<String>,
        scrollback: bool,
        lines: Option<usize>,
    },
    /// `pawsh cli list-sessions [--json]`
    ListSessions { json: bool },
    /// `pawsh cli focus-session <id>`
    FocusSession { session: String },
    /// `pawsh cli set-theme <name>`
    SetTheme { name: String },
    /// `pawsh cli toggle-quake`
    ToggleQuake,
    /// `pawsh cli launch <name> [--repo <dir>]` or `pawsh cli launch --list [--repo <dir>] [--json]`
    Launch {
        name: Option<String>,
        repo: Option<PathBuf>,
        list: bool,
        json: bool,
    },
}

/// Parsed command-line launch options passed to the Pawsh Core workbench or headless CLI client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliLaunchOptions {
    /// Optional command sent to the startup local shell immediately after launch (`--cmd`).
    pub initial_command: Option<String>,
    /// Optional command argv to execute directly as the session process instead of spawning an
    /// interactive shell (`-e`, `-x`, `--execute`, `--command`, or multi-arg `-- <prog> [args...]`).
    pub exec_command: Option<Vec<String>>,
    /// Optional initial window/tab title supplied by terminal launchers (`-T`, `--title`).
    pub initial_title: Option<String>,
    /// Keep the terminal tab/window open after an `-e` / `--execute` process exits cleanly (`-H`, `--hold`).
    pub hold_on_exit: bool,
    /// Optional initial working directory for the startup local shell
    /// (`--cwd <dir>`, `--working-directory <dir>`, `--workdir <dir>`, or positional `[DIR]`).
    pub initial_cwd: Option<PathBuf>,
    /// Start in pure Core-only mode with all plugins disabled (`--no-plugins` / `--safe-mode`).
    pub no_plugins: bool,
    /// Explicit plugin IDs forced ON for this launch (`--enable-plugin <id>`).
    pub enable_plugins: Vec<String>,
    /// Explicit plugin IDs forced OFF for this launch (`--disable-plugin <id>`).
    pub disable_plugins: Vec<String>,
    /// Open Core Preferences slide-over drawer on launch (`--open-settings`).
    pub open_settings: bool,
    /// Open Core Preferences directly to a specific tab slug (`--settings-tab <slug>`).
    pub settings_tab: Option<String>,
    /// Force-open the Out-of-Box Experience (OOBE) first-run setup window (`--oobe`).
    pub force_oobe: bool,
    /// Skip the Out-of-Box Experience (OOBE) setup window on first run (`--skip-oobe`).
    pub skip_oobe: bool,
    /// Disable automatic background GitHub Release update checks (`--no-update-check`).
    pub no_update_check: bool,
    /// Reuse a running Pawsh instance over local IPC instead of spawning a new process
    /// (`--reuse-instance` / `--single-instance`).
    pub reuse_instance: bool,
    /// Always launch a fresh Pawsh instance, bypassing single-instance IPC reuse (`--new-instance`).
    pub new_instance: bool,
    /// Plugin-owned CLI flags forwarded to active plugins via `HostEvent::CliFlag`.
    pub plugin_flags: Vec<(String, Option<String>)>,
    /// Parsed `pawsh cli <subcommand>` remote-control invocation.
    pub cli_command: Option<CliSubcommand>,
    /// True when `pawsh cli --help` / `pawsh cli` usage output was requested.
    pub cli_help: bool,
    /// Parse error encountered while parsing `pawsh cli <subcommand>`.
    pub cli_error: Option<String>,
    /// True when `pawsh mcp` stdio MCP server bridge was invoked.
    pub mcp_server: bool,
    /// True when `pawsh mcp --help` was requested.
    pub mcp_help: bool,
    /// True when `-V` or `--version` was requested.
    pub show_version: bool,
    /// True when `-h` or `--help` was requested.
    pub show_help: bool,
}

/// Convenience alias for [`CliLaunchOptions`].
pub type CliArgs = CliLaunchOptions;

impl CliLaunchOptions {
    /// Resolves whether the OOBE setup window should open before the main workbench.
    ///
    /// `--oobe` always forces the setup wizard open; `--skip-oobe` or direct `-e` execution
    /// suppresses it; otherwise it opens when `is_first_run` is `true`.
    #[inline]
    pub const fn should_show_oobe(&self, is_first_run: bool) -> bool {
        if self.force_oobe {
            true
        } else if self.skip_oobe || self.exec_command.is_some() {
            false
        } else {
            is_first_run
        }
    }

    /// Returns a cloned [`CliLaunchOptions`] suitable for secondary windows (such as New Window,
    /// restored secondary windows, or torn-off tab windows), stripping one-shot launch parameters.
    #[must_use]
    pub fn for_secondary_window(&self) -> Self {
        let mut opts = self.clone();
        opts.initial_command = None;
        opts.exec_command = None;
        opts.initial_title = None;
        opts.hold_on_exit = false;
        opts.initial_cwd = None;
        opts.open_settings = false;
        opts.settings_tab = None;
        opts.plugin_flags.retain(|(flag, _)| {
            !matches!(
                flag.as_str(),
                "--open-history" | "open-history" | "--open-quick-connect" | "open-quick-connect"
            )
        });
        opts
    }

    /// Returns `true` when this launch should attempt to forward opening a tab to an already
    /// running Pawsh instance over local IPC before spawning a new GUI process.
    #[inline]
    pub const fn should_try_single_instance_reuse(&self, env_single_instance: bool) -> bool {
        if self.new_instance
            || self.show_help
            || self.show_version
            || self.cli_help
            || self.cli_command.is_some()
            || self.cli_error.is_some()
            || self.mcp_server
            || self.mcp_help
            || self.no_plugins
            || self.force_oobe
            || self.open_settings
        {
            return false;
        }
        self.reuse_instance || env_single_instance
    }
}

/// Reads the optional `PAWSH_SINGLE_INSTANCE` environment switch (`1` / `true` / `yes` / `on`).
pub fn env_single_instance_enabled() -> bool {
    std::env::var("PAWSH_SINGLE_INSTANCE").is_ok_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Sanitizes a raw CLI working-directory argument into a clean [`PathBuf`].
///
/// Handles the classic Windows Explorer `"%V"` drive-root quoting bug: when Explorer invokes
/// `pawsh.exe --cwd "%V"` on a drive root such as `E:\`, the command line expands to
/// `--cwd "E:\"`, where `\"` escapes the closing quote so `std::env::args()` receives `E:"`
/// (or `E:\dir"` for paths with a trailing backslash). Strips any such stray trailing quote
/// and normalizes bare Windows drive specifiers (`E:`) to drive roots (`E:\`).
pub fn sanitize_cli_cwd_arg(raw: &str) -> Option<PathBuf> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }

    // Strip matching outer quotes if explicitly passed.
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
        if s.is_empty() {
            return None;
        }
    }

    // Strip stray trailing `"` caused by Windows `CommandLineToArgvW` escaping `\"` in
    // `"E:\"` -> `E:"` or `"E:\dir\"` -> `E:\dir"` (quotes are invalid in Windows paths).
    let looks_like_windows_path = {
        let bytes = s.as_bytes();
        (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
            || s.starts_with(r"\\")
    };
    if s.ends_with('"') && (cfg!(windows) || looks_like_windows_path) {
        s = s.trim_end_matches('"').trim_end();
        if s.is_empty() {
            return None;
        }
    }

    // A bare Windows drive specifier (`E:`) refers to the process's per-drive CWD, not the
    // drive root (`E:\`); append `\` so drive roots resolve reliably.
    let bytes = s.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(PathBuf::from(format!(r"{s}\")));
    }

    Some(PathBuf::from(s))
}

/// Returns `true` when a single-element `-e` / `--execute` string should be invoked via a shell
/// (`sh -c` on Unix, `cmd.exe /C` on Windows) instead of being executed directly as a binary path.
#[must_use]
pub fn should_run_single_exec_via_shell(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || Path::new(trimmed).is_file() {
        return false;
    }
    trimmed.chars().any(|ch| {
        ch.is_whitespace()
            || matches!(
                ch,
                '|' | '&' | ';' | '<' | '>' | '$' | '`' | '\'' | '"' | '*' | '?' | '~' | '(' | ')'
            )
    })
}

/// Builds a local [`SessionTarget`] that executes `argv` directly (or via shell when a single
/// shell command string is passed) while preserving `explicit_cwd` or the inherited process cwd.
#[must_use]
pub fn build_exec_session_target(
    argv: &[String],
    explicit_cwd: Option<&Path>,
    title: Option<&str>,
) -> Option<SessionTarget> {
    let first = argv.first()?.trim();
    if first.is_empty() {
        return None;
    }

    let (program, args) = if argv.len() > 1 {
        (argv[0].clone(), argv[1..].to_vec())
    } else if should_run_single_exec_via_shell(first) {
        #[cfg(target_os = "windows")]
        {
            (
                "cmd.exe".to_string(),
                vec!["/C".to_string(), first.to_string()],
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            (
                "/bin/sh".to_string(),
                vec!["-c".to_string(), first.to_string()],
            )
        }
    } else {
        (first.to_string(), Vec::new())
    };

    let working_dir = explicit_cwd
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok().filter(|p| p.is_dir()));

    let mut env = BTreeMap::new();
    env.insert(
        pawsh_term::PAWSH_DISABLE_SHELL_INTEGRATION_ENV.to_string(),
        "1".to_string(),
    );

    let mut target = SessionTarget::local(&LocalShellConfig {
        program: Some(program),
        args,
        working_dir,
        env,
    });
    if let Some(custom_title) = title.map(str::trim).filter(|s| !s.is_empty()) {
        target.label = custom_title.to_string();
    }
    let joined = argv.join(" ");
    let subtitle = if joined.chars().count() > 160 {
        let mut s: String = joined.chars().take(159).collect();
        s.push('…');
        s
    } else {
        joined
    };
    target.subtitle = Some(subtitle);
    Some(target)
}

/// Parses raw process arguments (excluding `argv[0]`) using Core switches, `pawsh cli`
/// subcommands, and any plugin-declared [`CliFlagSpec`]s.
pub fn parse_cli_args<I, S>(args: I, plugin_flag_specs: &[CliFlagSpec]) -> CliLaunchOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliLaunchOptions::default();
    let mut explicit_cwd = false;
    let mut iter = args.into_iter().peekable();

    // Fast path: `pawsh cli <subcommand> ...` runs as a headless IPC client.
    if let Some(first) = iter.peek()
        && first.as_ref() == "cli"
    {
        let _ = iter.next();
        parse_cli_subcommand(&mut iter, &mut opts);
        return opts;
    }

    // Fast path: `pawsh mcp` runs as an opt-in stdio JSON-RPC 2.0 MCP server bridged over IPC.
    if let Some(first) = iter.peek()
        && first.as_ref() == "mcp"
    {
        let _ = iter.next();
        let rest: Vec<String> = iter.map(|s| s.as_ref().to_string()).collect();
        if rest
            .iter()
            .any(|t| matches!(t.as_str(), "-h" | "--help" | "help"))
        {
            opts.mcp_help = true;
        } else if let Some(unexpected) = rest.first() {
            opts.cli_error = Some(format!(
                "unexpected argument '{unexpected}' for `pawsh mcp` (run `pawsh mcp --help` for usage)"
            ));
        } else {
            opts.mcp_server = true;
        }
        return opts;
    }

    while let Some(raw_arg) = iter.next() {
        let arg = raw_arg.as_ref();

        if arg == "--" {
            let remaining: Vec<String> = iter.map(|s| s.as_ref().to_string()).collect();
            if remaining.len() == 1
                && !explicit_cwd
                && opts.initial_cwd.is_none()
                && opts.exec_command.is_none()
            {
                if let Some(dir) = sanitize_cli_cwd_arg(&remaining[0]) {
                    opts.initial_cwd = Some(dir);
                }
            } else if !remaining.is_empty() && opts.exec_command.is_none() {
                opts.exec_command = Some(remaining);
            }
            break;
        }

        match arg {
            "-h" | "--help" => {
                opts.show_help = true;
            }
            "-V" | "--version" => {
                opts.show_version = true;
            }
            "-H" | "--hold" => {
                opts.hold_on_exit = true;
            }
            "-T" | "--title" => {
                if let Some(val) = iter.next() {
                    let trimmed = val.as_ref().trim();
                    if !trimmed.is_empty() {
                        opts.initial_title = Some(trimmed.to_string());
                    }
                }
            }
            "-e" | "-x" | "--execute" => {
                let remaining: Vec<String> = iter.map(|s| s.as_ref().to_string()).collect();
                if remaining.first().is_some_and(|s| !s.trim().is_empty()) {
                    opts.exec_command = Some(remaining);
                }
                break;
            }
            "--command" => {
                if let Some(val) = iter.next() {
                    let cmd = val.as_ref();
                    if !cmd.trim().is_empty() {
                        opts.exec_command = Some(vec![cmd.to_string()]);
                    }
                }
            }
            "--class" | "--app-id" => {
                let _ = iter.next();
            }
            "--no-update-check" => {
                opts.no_update_check = true;
            }
            "--reuse-instance" | "--single-instance" => {
                opts.reuse_instance = true;
            }
            "--new-instance" => {
                opts.new_instance = true;
            }
            "--no-plugins" | "--safe-mode" => {
                opts.no_plugins = true;
            }
            "--enable-plugin" => {
                if let Some(val) = iter.next() {
                    let id = val.as_ref().trim();
                    if !id.is_empty() {
                        opts.enable_plugins.push(id.to_string());
                    }
                }
            }
            "--disable-plugin" => {
                if let Some(val) = iter.next() {
                    let id = val.as_ref().trim();
                    if !id.is_empty() {
                        opts.disable_plugins.push(id.to_string());
                    }
                }
            }
            "--open-settings" => {
                opts.open_settings = true;
            }
            "--oobe" => {
                opts.force_oobe = true;
            }
            "--skip-oobe" => {
                opts.skip_oobe = true;
            }
            "--settings-tab" => {
                if let Some(val) = iter.next() {
                    opts.open_settings = true;
                    let tab = val.as_ref().trim().to_ascii_lowercase();
                    if !tab.is_empty() {
                        opts.settings_tab = Some(tab);
                    }
                }
            }
            "--cmd" => {
                if let Some(val) = iter.next() {
                    opts.initial_command = Some(val.as_ref().to_string());
                }
            }
            "--cwd" | "--working-directory" | "--workdir" => {
                if let Some(val) = iter.next()
                    && let Some(dir) = sanitize_cli_cwd_arg(val.as_ref())
                {
                    opts.initial_cwd = Some(dir);
                    explicit_cwd = true;
                }
            }
            _ => {
                // Support `--flag=value` syntax for both core and plugin flags.
                if arg.starts_with("--")
                    && let Some((flag, value)) = arg.split_once('=')
                {
                    match flag {
                        "--enable-plugin" if !value.trim().is_empty() => {
                            opts.enable_plugins.push(value.trim().to_string());
                            continue;
                        }
                        "--disable-plugin" if !value.trim().is_empty() => {
                            opts.disable_plugins.push(value.trim().to_string());
                            continue;
                        }
                        "--settings-tab" if !value.trim().is_empty() => {
                            opts.open_settings = true;
                            opts.settings_tab = Some(value.trim().to_ascii_lowercase());
                            continue;
                        }
                        "--cmd" => {
                            opts.initial_command = Some(value.to_string());
                            continue;
                        }
                        "--execute" | "--command" => {
                            if !value.trim().is_empty() {
                                opts.exec_command = Some(vec![value.to_string()]);
                            }
                            continue;
                        }
                        "--title" => {
                            if !value.trim().is_empty() {
                                opts.initial_title = Some(value.trim().to_string());
                            }
                            continue;
                        }
                        "--class" | "--app-id" => {
                            continue;
                        }
                        "--cwd" | "--working-directory" | "--workdir" => {
                            if let Some(dir) = sanitize_cli_cwd_arg(value) {
                                opts.initial_cwd = Some(dir);
                                explicit_cwd = true;
                            }
                            continue;
                        }
                        _ => {
                            opts.plugin_flags
                                .push((flag.to_string(), Some(value.to_string())));
                            continue;
                        }
                    }
                }

                // Match declared plugin CLI flags first so boolean flags never consume the next flag.
                if let Some(spec) = plugin_flag_specs.iter().find(|s| s.flag == arg) {
                    let value = if spec.takes_value {
                        iter.next().map(|v| v.as_ref().to_string())
                    } else {
                        None
                    };
                    opts.plugin_flags.push((arg.to_string(), value));
                } else if arg.starts_with("--") {
                    // Forward unrecognized long flags cleanly; consume a non-flag value token if present.
                    let value = match iter.peek() {
                        Some(next) if !next.as_ref().starts_with('-') => {
                            iter.next().map(|v| v.as_ref().to_string())
                        }
                        _ => None,
                    };
                    opts.plugin_flags.push((arg.to_string(), value));
                } else if !arg.starts_with('-') && !arg.trim().is_empty() {
                    // Positional working directory argument (explicit `--cwd` always takes precedence).
                    if !explicit_cwd
                        && opts.initial_cwd.is_none()
                        && let Some(dir) = sanitize_cli_cwd_arg(arg)
                    {
                        opts.initial_cwd = Some(dir);
                    }
                }
            }
        }
    }

    opts
}

fn parse_cli_subcommand<I, S>(iter: &mut std::iter::Peekable<I>, opts: &mut CliLaunchOptions)
where
    I: Iterator<Item = S>,
    S: AsRef<str>,
{
    let Some(raw_sub) = iter.next() else {
        opts.cli_help = true;
        return;
    };
    let sub = raw_sub.as_ref();
    if matches!(sub, "-h" | "--help" | "help") {
        opts.cli_help = true;
        return;
    }

    let rest: Vec<String> = iter.map(|s| s.as_ref().to_string()).collect();
    if rest.iter().any(|t| t == "-h" || t == "--help") && sub != "send-text" {
        opts.cli_help = true;
        return;
    }

    match sub {
        "new-window" => parse_cli_new_window(&rest, opts),
        "new-tab" => parse_cli_new_tab(&rest, opts),
        "split-pane" => parse_cli_split_pane(&rest, opts),
        "send-text" => parse_cli_send_text(&rest, opts),
        "get-text" => parse_cli_get_text(&rest, opts),
        "list-sessions" => parse_cli_list_sessions(&rest, opts),
        "focus-session" => parse_cli_focus_session(&rest, opts),
        "set-theme" => parse_cli_set_theme(&rest, opts),
        "toggle-quake" => parse_cli_toggle_quake(&rest, opts),
        "launch" => parse_cli_launch(&rest, opts),
        unknown => {
            opts.cli_error = Some(format!(
                "unknown cli subcommand '{unknown}' (run `pawsh cli --help` for usage)"
            ));
        }
    }
}

fn parse_cli_new_window(args: &[String], opts: &mut CliLaunchOptions) {
    let mut cwd = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--cwd" | "--working-directory" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing directory argument after '{arg}'"));
                    return;
                };
                let Some(dir) = sanitize_cli_cwd_arg(val) else {
                    opts.cli_error = Some(format!("empty directory argument after '{arg}'"));
                    return;
                };
                cwd = Some(dir);
                i += 2;
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=')
                    && matches!(flag, "--cwd" | "--working-directory")
                {
                    let Some(dir) = sanitize_cli_cwd_arg(val) else {
                        opts.cli_error = Some(format!("empty directory argument in '{arg}'"));
                        return;
                    };
                    cwd = Some(dir);
                    i += 1;
                } else {
                    opts.cli_error = Some(format!("unexpected argument '{arg}' for `new-window`"));
                    return;
                }
            }
        }
    }
    opts.cli_command = Some(CliSubcommand::NewWindow { cwd });
}

fn is_new_tab_option(token: &str) -> bool {
    matches!(token, "--cwd" | "--working-directory" | "--profile")
        || token.starts_with("--cwd=")
        || token.starts_with("--working-directory=")
        || token.starts_with("--profile=")
}

fn parse_cli_new_tab(args: &[String], opts: &mut CliLaunchOptions) {
    let mut cwd = None;
    let mut profile = None;
    let mut cmd_parts: Vec<String> = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--cwd" | "--working-directory" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing directory argument after '{arg}'"));
                    return;
                };
                let Some(dir) = sanitize_cli_cwd_arg(val) else {
                    opts.cli_error = Some(format!("empty directory argument after '{arg}'"));
                    return;
                };
                cwd = Some(dir);
                i += 2;
            }
            "--profile" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some("missing profile name after '--profile'".to_string());
                    return;
                };
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    opts.cli_error = Some("empty profile name after '--profile'".to_string());
                    return;
                }
                profile = Some(trimmed.to_string());
                i += 2;
            }
            "--cmd" => {
                i += 1;
                let mut verbatim = false;
                let start_len = cmd_parts.len();
                while i < args.len() {
                    let tok = args[i].as_str();
                    if !verbatim && tok == "--" {
                        verbatim = true;
                        i += 1;
                        continue;
                    }
                    if !verbatim && is_new_tab_option(tok) {
                        break;
                    }
                    cmd_parts.push(args[i].clone());
                    i += 1;
                }
                if cmd_parts.len() == start_len {
                    opts.cli_error = Some("missing command after '--cmd'".to_string());
                    return;
                }
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=') {
                    match flag {
                        "--cwd" | "--working-directory" => {
                            let Some(dir) = sanitize_cli_cwd_arg(val) else {
                                opts.cli_error =
                                    Some(format!("empty directory argument in '{arg}'"));
                                return;
                            };
                            cwd = Some(dir);
                            i += 1;
                            continue;
                        }
                        "--profile" => {
                            if val.trim().is_empty() {
                                opts.cli_error = Some(format!("empty profile name in '{arg}'"));
                                return;
                            }
                            profile = Some(val.trim().to_string());
                            i += 1;
                            continue;
                        }
                        "--cmd" => {
                            if val.is_empty() {
                                opts.cli_error = Some("empty command in '--cmd='".to_string());
                                return;
                            }
                            cmd_parts.push(val.to_string());
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                opts.cli_error = Some(format!("unexpected argument '{arg}' for `new-tab`"));
                return;
            }
        }
    }

    let cmd = (!cmd_parts.is_empty()).then(|| cmd_parts.join(" "));
    opts.cli_command = Some(CliSubcommand::NewTab { cwd, profile, cmd });
}

fn parse_cli_split_pane(args: &[String], opts: &mut CliLaunchOptions) {
    let mut direction = CliSplitDirection::Right;
    let mut cwd = None;
    let mut session = None;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-d" | "--direction" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!(
                        "missing direction after '{arg}' (expected right|down|left|up)"
                    ));
                    return;
                };
                let Some(parsed) = CliSplitDirection::parse(val) else {
                    opts.cli_error = Some(format!(
                        "invalid split direction '{val}' (expected right|down|left|up)"
                    ));
                    return;
                };
                direction = parsed;
                i += 2;
            }
            "--cwd" | "--working-directory" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing directory argument after '{arg}'"));
                    return;
                };
                let Some(dir) = sanitize_cli_cwd_arg(val) else {
                    opts.cli_error = Some(format!("empty directory argument after '{arg}'"));
                    return;
                };
                cwd = Some(dir);
                i += 2;
            }
            "-s" | "--session" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing session ID after '{arg}'"));
                    return;
                };
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    opts.cli_error = Some(format!("empty session ID after '{arg}'"));
                    return;
                }
                session = Some(trimmed.to_string());
                i += 2;
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=') {
                    match flag {
                        "--direction" => {
                            let Some(parsed) = CliSplitDirection::parse(val) else {
                                opts.cli_error = Some(format!(
                                    "invalid split direction '{val}' (expected right|down|left|up)"
                                ));
                                return;
                            };
                            direction = parsed;
                            i += 1;
                            continue;
                        }
                        "--cwd" | "--working-directory" => {
                            let Some(dir) = sanitize_cli_cwd_arg(val) else {
                                opts.cli_error =
                                    Some(format!("empty directory argument in '{arg}'"));
                                return;
                            };
                            cwd = Some(dir);
                            i += 1;
                            continue;
                        }
                        "--session" => {
                            if val.trim().is_empty() {
                                opts.cli_error = Some(format!("empty session ID in '{arg}'"));
                                return;
                            }
                            session = Some(val.trim().to_string());
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                opts.cli_error = Some(format!("unexpected argument '{arg}' for `split-pane`"));
                return;
            }
        }
    }

    opts.cli_command = Some(CliSubcommand::SplitPane {
        direction,
        cwd,
        session,
    });
}

fn parse_cli_send_text(args: &[String], opts: &mut CliLaunchOptions) {
    let mut session = None;
    let mut no_newline = false;
    let mut text_parts: Vec<String> = Vec::new();
    let mut positional_only = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        if positional_only {
            text_parts.push(args[i].clone());
            i += 1;
            continue;
        }
        match arg {
            "--" => {
                positional_only = true;
                i += 1;
            }
            "-h" | "--help" if text_parts.is_empty() => {
                opts.cli_help = true;
                return;
            }
            "-n" | "--no-newline" => {
                no_newline = true;
                i += 1;
            }
            "-s" | "--session" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing session ID after '{arg}'"));
                    return;
                };
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    opts.cli_error = Some(format!("empty session ID after '{arg}'"));
                    return;
                }
                session = Some(trimmed.to_string());
                i += 2;
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=')
                    && flag == "--session"
                {
                    if val.trim().is_empty() {
                        opts.cli_error = Some(format!("empty session ID in '{arg}'"));
                        return;
                    }
                    session = Some(val.trim().to_string());
                    i += 1;
                    continue;
                }
                if arg.starts_with('-') && text_parts.is_empty() {
                    opts.cli_error = Some(format!(
                        "unexpected option '{arg}' for `send-text` (use `--` before text starting with '-')"
                    ));
                    return;
                }
                text_parts.push(args[i].clone());
                i += 1;
            }
        }
    }

    if text_parts.is_empty() {
        opts.cli_error = Some("missing <text> argument for `send-text`".to_string());
        return;
    }

    opts.cli_command = Some(CliSubcommand::SendText {
        session,
        no_newline,
        text: text_parts.join(" "),
    });
}

fn parse_cli_get_text(args: &[String], opts: &mut CliLaunchOptions) {
    let mut session = None;
    let mut scrollback = false;
    let mut lines = None;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--scrollback" => {
                scrollback = true;
                i += 1;
            }
            "-s" | "--session" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing session ID after '{arg}'"));
                    return;
                };
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    opts.cli_error = Some(format!("empty session ID after '{arg}'"));
                    return;
                }
                session = Some(trimmed.to_string());
                i += 2;
            }
            "-n" | "--lines" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing line count after '{arg}'"));
                    return;
                };
                let Ok(parsed) = val.trim().parse::<usize>() else {
                    opts.cli_error = Some(format!("invalid line count '{val}' for '{arg}'"));
                    return;
                };
                lines = Some(parsed);
                i += 2;
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=') {
                    match flag {
                        "--session" => {
                            if val.trim().is_empty() {
                                opts.cli_error = Some(format!("empty session ID in '{arg}'"));
                                return;
                            }
                            session = Some(val.trim().to_string());
                            i += 1;
                            continue;
                        }
                        "--lines" => {
                            let Ok(parsed) = val.trim().parse::<usize>() else {
                                opts.cli_error =
                                    Some(format!("invalid line count '{val}' in '{arg}'"));
                                return;
                            };
                            lines = Some(parsed);
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                opts.cli_error = Some(format!("unexpected argument '{arg}' for `get-text`"));
                return;
            }
        }
    }

    opts.cli_command = Some(CliSubcommand::GetText {
        session,
        scrollback,
        lines,
    });
}

fn parse_cli_list_sessions(args: &[String], opts: &mut CliLaunchOptions) {
    let mut json = false;
    for arg in args {
        if arg == "--json" {
            json = true;
        } else {
            opts.cli_error = Some(format!("unexpected argument '{arg}' for `list-sessions`"));
            return;
        }
    }
    opts.cli_command = Some(CliSubcommand::ListSessions { json });
}

fn parse_cli_focus_session(args: &[String], opts: &mut CliLaunchOptions) {
    let mut session = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if matches!(arg, "-s" | "--session") {
            let Some(val) = args.get(i + 1) else {
                opts.cli_error = Some(format!("missing session ID after '{arg}'"));
                return;
            };
            session = Some(val.trim().to_string());
            i += 2;
        } else if let Some((flag, val)) = arg.split_once('=')
            && flag == "--session"
        {
            session = Some(val.trim().to_string());
            i += 1;
        } else if !arg.starts_with('-') && session.is_none() {
            session = Some(arg.trim().to_string());
            i += 1;
        } else {
            opts.cli_error = Some(format!("unexpected argument '{arg}' for `focus-session`"));
            return;
        }
    }

    let Some(id) = session.filter(|s| !s.is_empty()) else {
        opts.cli_error = Some("missing <id> argument for `focus-session`".to_string());
        return;
    };
    opts.cli_command = Some(CliSubcommand::FocusSession { session: id });
}

fn parse_cli_set_theme(args: &[String], opts: &mut CliLaunchOptions) {
    let mut parts: Vec<&str> = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            opts.cli_error = Some(format!("unexpected option '{arg}' for `set-theme`"));
            return;
        }
        parts.push(arg.as_str());
    }
    let name = parts.join(" ").trim().to_string();
    if name.is_empty() {
        opts.cli_error = Some("missing <name> argument for `set-theme`".to_string());
        return;
    }
    opts.cli_command = Some(CliSubcommand::SetTheme { name });
}

fn parse_cli_toggle_quake(args: &[String], opts: &mut CliLaunchOptions) {
    if let Some(unexpected) = args.first() {
        opts.cli_error = Some(format!(
            "unexpected argument '{unexpected}' for `toggle-quake`"
        ));
        return;
    }
    opts.cli_command = Some(CliSubcommand::ToggleQuake);
}

fn parse_cli_launch(args: &[String], opts: &mut CliLaunchOptions) {
    let mut name_parts: Vec<String> = Vec::new();
    let mut repo: Option<PathBuf> = None;
    let mut list = false;
    let mut json = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--list" | "-l" => {
                list = true;
                i += 1;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            "--repo" | "--cwd" => {
                let Some(val) = args.get(i + 1) else {
                    opts.cli_error = Some(format!("missing repository directory after '{arg}'"));
                    return;
                };
                let Some(dir) = sanitize_cli_cwd_arg(val) else {
                    opts.cli_error = Some(format!("empty repository directory after '{arg}'"));
                    return;
                };
                repo = Some(dir);
                i += 2;
            }
            "--" => {
                for tok in &args[i + 1..] {
                    name_parts.push(tok.clone());
                }
                break;
            }
            _ => {
                if let Some((flag, val)) = arg.split_once('=')
                    && matches!(flag, "--repo" | "--cwd")
                {
                    let Some(dir) = sanitize_cli_cwd_arg(val) else {
                        opts.cli_error = Some(format!("empty repository directory in '{arg}'"));
                        return;
                    };
                    repo = Some(dir);
                    i += 1;
                    continue;
                }
                if arg.starts_with('-') {
                    opts.cli_error = Some(format!("unexpected option '{arg}' for `launch`"));
                    return;
                }
                name_parts.push(arg.to_string());
                i += 1;
            }
        }
    }

    let joined = name_parts.join(" ").trim().to_string();
    let name = (!joined.is_empty()).then_some(joined);
    if !list && name.is_none() {
        opts.cli_error = Some(
            "missing <name> argument for `launch` (or pass `--list` to view saved launch configs)"
                .to_string(),
        );
        return;
    }
    opts.cli_command = Some(CliSubcommand::Launch {
        name,
        repo,
        list,
        json,
    });
}

/// Formats CLI usage text for `pawsh cli --help`.
pub fn format_cli_help() -> String {
    String::from(
        "Pawsh CLI — Remote Control for a Running Pawsh Instance\n\n\
         USAGE:\n  \
           pawsh cli <SUBCOMMAND> [OPTIONS]\n\n\
         SUBCOMMANDS:\n  \
           new-window [--cwd <dir>]\n                            \
           Open a new Pawsh window\n  \
           new-tab [--cwd <dir>] [--profile <name>] [--cmd <command...>]\n                            \
           Open a new tab in the active Pawsh window\n  \
           split-pane [--direction right|down|left|up] [--cwd <dir>] [--session <id>]\n                            \
           Split the target or focused terminal pane\n  \
           send-text [--session <id>] [--no-newline] <text>\n                            \
           Write text to the target or focused terminal session\n  \
           get-text [--session <id>] [--scrollback] [--lines <n>]\n                            \
           Read plain text from viewport or scrollback buffer\n  \
           list-sessions [--json]\n                            \
           List all live sessions across open Pawsh windows\n  \
           focus-session <id>\n                            \
           Focus the window, tab, and pane owning <id>\n  \
           set-theme <name>\n                            \
           Switch the active Pawsh color theme live\n  \
           toggle-quake\n                            \
           Show or hide the Quake drop-down visor window (ideal for Wayland compositor shortcuts)\n  \
           launch <name> [--repo <dir>]\n                            \
           Open a named launch configuration or trusted project `.pawsh/workspace.toml` layout\n  \
           launch --list [--repo <dir>] [--json]\n                            \
           List available user and repository launch configurations\n",
    )
}

/// Formats CLI usage text for `pawsh mcp --help`.
pub fn format_mcp_help() -> String {
    String::from(
        "Pawsh MCP Server — Approval-Gated Stdio JSON-RPC 2.0 Bridge\n\n\
         USAGE:\n  \
           pawsh mcp\n\n\
         DESCRIPTION:\n  \
           Runs a stdio JSON-RPC 2.0 Model Context Protocol (MCP) server bridged over Pawsh's\n  \
           authenticated local IPC transport. Disabled by default — enable in\n  \
           Preferences -> Workspace & Window -> MCP Server.\n\n\
         TOOLS (ALL REQUIRE EXPLICIT IN-APP USER APPROVAL; TIMEOUT DEFAULTS TO DENY):\n  \
           list_sessions     List open terminal session metadata (ID, title, CWD, env tag)\n  \
           read_scrollback   Read bounded recent scrollback lines (strictly P1.5 secret-redacted)\n  \
           send_text         Insert/send bounded text to a terminal session (exact preview shown)\n",
    )
}

/// Formats CLI usage text combining Core flags, `pawsh cli` summary, and all registered plugin flags.
pub fn format_help(plugin_flag_specs: &[CliFlagSpec]) -> String {
    let mut out = String::from(
        "Pawsh — High-Performance Modular GPU Terminal Emulator\n\n\
         USAGE:\n  \
           pawsh [OPTIONS] [DIR]\n  \
           pawsh cli <SUBCOMMAND> [OPTIONS]\n  \
           pawsh mcp\n\n\
         CORE OPTIONS:\n  \
           -e, -x, --execute <command> [args...]\n                            \
           Execute <command> directly instead of starting an interactive shell\n  \
           --command <command>       Execute a command string instead of starting a shell\n  \
           -T, --title <title>       Set the initial tab/window title\n  \
           -H, --hold                Keep the tab open after an executed command exits\n  \
           --cwd <dir>, --working-directory <dir>, --workdir <dir>\n                            \
           Start the initial local shell or command in <dir>\n  \
           --cmd <command>           Run an initial command in the startup local shell\n  \
           --reuse-instance          Forward launch to a running Pawsh instance over IPC if available\n  \
           --new-instance            Always launch a new Pawsh process (bypass single-instance reuse)\n  \
           --no-plugins, --safe-mode Launch with all plugins disabled (pure core terminal)\n  \
           --enable-plugin <id>      Enable a plugin for this session\n  \
           --disable-plugin <id>     Disable a plugin for this session\n  \
           --open-settings           Open Preferences slide-over panel on launch\n  \
           --settings-tab <slug>     Open Preferences directly to a tab (terminal, plugins, about, ...)\n  \
           --oobe                    Open the First-Run Setup (OOBE) wizard on launch\n  \
           --skip-oobe               Skip the First-Run Setup (OOBE) wizard on first launch\n",
    );
    if crate::updater::is_current_platform_auto_updater_supported() {
        out.push_str(
            "  --no-update-check         Disable automatic background update checks for this session\n",
        );
    }
    out.push_str(
        "  -V, --version             Print version\n  \
         -h, --help                Print help (use `pawsh cli --help` for remote-control commands)\n",
    );

    if !plugin_flag_specs.is_empty() {
        out.push_str("\nPLUGIN OPTIONS:\n");
        for spec in plugin_flag_specs {
            let label = if spec.takes_value {
                format!("{} <value>", spec.flag)
            } else {
                spec.flag.to_string()
            };
            let _ = std::fmt::Write::write_fmt(
                &mut out,
                format_args!("  {label:<25} {} [{}]\n", spec.help, spec.owner.as_str()),
            );
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::PluginId;

    #[test]
    fn parses_core_and_plugin_flags_cleanly() {
        let specs = vec![
            CliFlagSpec {
                flag: "--theme",
                takes_value: true,
                help: "Override theme",
                owner: PluginId::new("pawsh.themes"),
            },
            CliFlagSpec {
                flag: "--open-quick-connect",
                takes_value: false,
                help: "Open command palette",
                owner: PluginId::new("pawsh.command_palette"),
            },
        ];

        let opts = parse_cli_args(
            [
                "--no-plugins",
                "--enable-plugin",
                "pawsh.themes",
                "--disable-plugin=pawsh.ssh",
                "--settings-tab",
                "Plugins",
                "--cmd",
                "echo hi",
                "--theme",
                "tokyo-night",
                "--open-quick-connect",
            ],
            &specs,
        );

        assert!(opts.no_plugins);
        assert_eq!(opts.enable_plugins, vec!["pawsh.themes"]);
        assert_eq!(opts.disable_plugins, vec!["pawsh.ssh"]);
        assert!(opts.open_settings);
        assert_eq!(opts.settings_tab.as_deref(), Some("plugins"));
        assert_eq!(opts.initial_command.as_deref(), Some("echo hi"));
        assert_eq!(opts.initial_cwd, None);
        assert_eq!(
            opts.plugin_flags,
            vec![
                ("--theme".to_string(), Some("tokyo-night".to_string())),
                ("--open-quick-connect".to_string(), None),
            ]
        );
    }

    #[test]
    fn parses_cwd_working_directory_equals_and_positional_dir() {
        let specs = vec![CliFlagSpec {
            flag: "--open-quick-connect",
            takes_value: false,
            help: "Open command palette",
            owner: PluginId::new("pawsh.command_palette"),
        }];

        let a = parse_cli_args(["--cwd", "/srv/project"], &specs);
        assert_eq!(a.initial_cwd, Some(PathBuf::from("/srv/project")));

        let b = parse_cli_args(["--cwd=C:\\Users\\dev\\My App"], &specs);
        assert_eq!(b.initial_cwd, Some(PathBuf::from("C:\\Users\\dev\\My App")));

        let c = parse_cli_args(["--working-directory", "/var/log"], &specs);
        assert_eq!(c.initial_cwd, Some(PathBuf::from("/var/log")));

        let d = parse_cli_args(["--working-directory=/opt/pawsh"], &specs);
        assert_eq!(d.initial_cwd, Some(PathBuf::from("/opt/pawsh")));

        let pos = parse_cli_args(["--open-quick-connect", "/tmp/dir=1"], &specs);
        assert_eq!(pos.initial_cwd, Some(PathBuf::from("/tmp/dir=1")));
        assert_eq!(
            pos.plugin_flags,
            vec![("--open-quick-connect".to_string(), None)]
        );

        let dashed = parse_cli_args(["--no-plugins", "--", "-weird-dir"], &specs);
        assert!(dashed.no_plugins);
        assert_eq!(dashed.initial_cwd, Some(PathBuf::from("-weird-dir")));

        let explicit_first = parse_cli_args(["--cwd", "/explicit", "/positional"], &specs);
        assert_eq!(explicit_first.initial_cwd, Some(PathBuf::from("/explicit")));

        let explicit_second =
            parse_cli_args(["/positional", "--working-directory=/explicit"], &specs);
        assert_eq!(
            explicit_second.initial_cwd,
            Some(PathBuf::from("/explicit"))
        );

        let blank = parse_cli_args(["--cwd="], &specs);
        assert_eq!(blank.initial_cwd, None);
        assert_eq!(blank.plugin_flags, Vec::new());
    }

    #[test]
    fn parses_all_pawsh_cli_subcommands_and_options() {
        // 1. new-window
        let nw = parse_cli_args(["cli", "new-window", "--cwd", "/srv/app"], &[]);
        assert_eq!(
            nw.cli_command,
            Some(CliSubcommand::NewWindow {
                cwd: Some(PathBuf::from("/srv/app")),
            })
        );
        assert_eq!(nw.cli_error, None);

        // 2. new-tab with --cwd, --profile, and multi-token --cmd
        let nt = parse_cli_args(
            [
                "cli",
                "new-tab",
                "--cwd",
                "/repo",
                "--profile",
                "PowerShell",
                "--cmd",
                "git",
                "status",
                "-sb",
            ],
            &[],
        );
        assert_eq!(
            nt.cli_command,
            Some(CliSubcommand::NewTab {
                cwd: Some(PathBuf::from("/repo")),
                profile: Some("PowerShell".to_string()),
                cmd: Some("git status -sb".to_string()),
            })
        );

        // new-tab with --cmd followed by --cwd
        let nt2 = parse_cli_args(["cli", "new-tab", "--cmd", "echo hi", "--cwd=/tmp"], &[]);
        assert_eq!(
            nt2.cli_command,
            Some(CliSubcommand::NewTab {
                cwd: Some(PathBuf::from("/tmp")),
                profile: None,
                cmd: Some("echo hi".to_string()),
            })
        );

        // 3. split-pane (all 4 directions + defaults)
        for (raw, expected) in [
            ("right", CliSplitDirection::Right),
            ("down", CliSplitDirection::Down),
            ("left", CliSplitDirection::Left),
            ("up", CliSplitDirection::Up),
        ] {
            let sp = parse_cli_args(
                [
                    "cli",
                    "split-pane",
                    "--direction",
                    raw,
                    "--cwd",
                    "/work",
                    "--session",
                    "abc-123",
                ],
                &[],
            );
            assert_eq!(
                sp.cli_command,
                Some(CliSubcommand::SplitPane {
                    direction: expected,
                    cwd: Some(PathBuf::from("/work")),
                    session: Some("abc-123".to_string()),
                })
            );
        }
        let sp_default = parse_cli_args(["cli", "split-pane"], &[]);
        assert_eq!(
            sp_default.cli_command,
            Some(CliSubcommand::SplitPane {
                direction: CliSplitDirection::Right,
                cwd: None,
                session: None,
            })
        );
        let sp_bad = parse_cli_args(["cli", "split-pane", "--direction", "diagonal"], &[]);
        assert!(sp_bad.cli_command.is_none());
        assert!(sp_bad.cli_error.is_some());

        // 4. send-text (--session, --no-newline, -- sentinel)
        let st = parse_cli_args(
            [
                "cli",
                "send-text",
                "--session",
                "s-42",
                "--no-newline",
                "echo hello",
            ],
            &[],
        );
        assert_eq!(
            st.cli_command,
            Some(CliSubcommand::SendText {
                session: Some("s-42".to_string()),
                no_newline: true,
                text: "echo hello".to_string(),
            })
        );
        let st_dash = parse_cli_args(["cli", "send-text", "--", "-la"], &[]);
        assert_eq!(
            st_dash.cli_command,
            Some(CliSubcommand::SendText {
                session: None,
                no_newline: false,
                text: "-la".to_string(),
            })
        );

        // 5. get-text (--session, --scrollback, --lines)
        let gt = parse_cli_args(
            [
                "cli",
                "get-text",
                "--session=s-7",
                "--scrollback",
                "--lines",
                "50",
            ],
            &[],
        );
        assert_eq!(
            gt.cli_command,
            Some(CliSubcommand::GetText {
                session: Some("s-7".to_string()),
                scrollback: true,
                lines: Some(50),
            })
        );

        // 6. list-sessions (--json & table)
        let ls_json = parse_cli_args(["cli", "list-sessions", "--json"], &[]);
        assert_eq!(
            ls_json.cli_command,
            Some(CliSubcommand::ListSessions { json: true })
        );
        let ls_plain = parse_cli_args(["cli", "list-sessions"], &[]);
        assert_eq!(
            ls_plain.cli_command,
            Some(CliSubcommand::ListSessions { json: false })
        );

        // 7. focus-session
        let fs = parse_cli_args(["cli", "focus-session", "a1b2c3d4"], &[]);
        assert_eq!(
            fs.cli_command,
            Some(CliSubcommand::FocusSession {
                session: "a1b2c3d4".to_string(),
            })
        );

        // 8. set-theme
        let theme = parse_cli_args(["cli", "set-theme", "Tokyo", "Night"], &[]);
        assert_eq!(
            theme.cli_command,
            Some(CliSubcommand::SetTheme {
                name: "Tokyo Night".to_string(),
            })
        );

        // Help & error cases
        let help = parse_cli_args(["cli", "--help"], &[]);
        assert!(help.cli_help);
        assert!(help.cli_error.is_none());

        let unknown = parse_cli_args(["cli", "bogus"], &[]);
        assert!(unknown.cli_error.is_some());
    }

    #[test]
    fn parses_reuse_instance_and_new_instance_flags_with_precedence() {
        let plain = parse_cli_args(["/srv/work"], &[]);
        assert!(!plain.reuse_instance);
        assert!(!plain.new_instance);
        assert!(!plain.should_try_single_instance_reuse(false));
        assert!(plain.should_try_single_instance_reuse(true));

        let reuse = parse_cli_args(["--reuse-instance", "--cwd", "/srv/work"], &[]);
        assert!(reuse.reuse_instance);
        assert!(!reuse.new_instance);
        assert_eq!(reuse.initial_cwd, Some(PathBuf::from("/srv/work")));
        assert!(reuse.should_try_single_instance_reuse(false));

        // `--new-instance` strictly overrides both `--reuse-instance` and env setting.
        let forced_new = parse_cli_args(["--reuse-instance", "--new-instance", "/srv/work"], &[]);
        assert!(forced_new.reuse_instance);
        assert!(forced_new.new_instance);
        assert!(!forced_new.should_try_single_instance_reuse(false));
        assert!(!forced_new.should_try_single_instance_reuse(true));
    }

    #[test]
    fn help_formatter_includes_cli_and_plugin_options() {
        let specs = vec![CliFlagSpec {
            flag: "--theme",
            takes_value: true,
            help: "Override active color theme",
            owner: PluginId::new("pawsh.themes"),
        }];
        let help = format_help(&specs);
        assert!(help.contains("pawsh cli <SUBCOMMAND>"));
        assert!(help.contains("--reuse-instance"));
        assert!(help.contains("--new-instance"));
        assert!(help.contains("--cwd <dir>"));
        assert!(help.contains("--working-directory <dir>"));
        assert!(help.contains("--no-plugins"));
        assert!(help.contains("--oobe"));
        assert!(help.contains("--skip-oobe"));
        #[cfg(not(target_os = "linux"))]
        assert!(help.contains("--no-update-check"));
        #[cfg(target_os = "linux")]
        assert!(!help.contains("--no-update-check"));
        assert!(help.contains("--version"));
        assert!(help.contains("--theme <value>"));
        assert!(help.contains("pawsh.themes"));

        let cli_help = format_cli_help();
        for sub in [
            "new-window",
            "new-tab",
            "split-pane",
            "send-text",
            "get-text",
            "list-sessions",
            "focus-session",
            "set-theme",
            "toggle-quake",
        ] {
            assert!(
                cli_help.contains(sub),
                "cli help missing subcommand `{sub}`"
            );
        }
    }

    #[test]
    fn parses_version_and_no_update_check_flags() {
        let short = parse_cli_args(["-V"], &[]);
        assert!(short.show_version);
        assert!(!short.no_update_check);

        let long = parse_cli_args(["--version", "--no-update-check"], &[]);
        assert!(long.show_version);
        assert!(long.no_update_check);
    }

    #[test]
    fn parses_oobe_and_skip_oobe_flags_and_precedence() {
        let default_opts = parse_cli_args(Vec::<&str>::new(), &[]);
        assert!(!default_opts.force_oobe);
        assert!(!default_opts.skip_oobe);
        assert!(default_opts.should_show_oobe(true));
        assert!(!default_opts.should_show_oobe(false));

        let forced = parse_cli_args(["--oobe"], &[]);
        assert!(forced.force_oobe);
        assert!(!forced.skip_oobe);
        assert!(forced.should_show_oobe(false));
        assert!(forced.should_show_oobe(true));

        let skipped = parse_cli_args(["--skip-oobe"], &[]);
        assert!(!skipped.force_oobe);
        assert!(skipped.skip_oobe);
        assert!(!skipped.should_show_oobe(true));
        assert!(!skipped.should_show_oobe(false));

        let both = parse_cli_args(["--skip-oobe", "--oobe"], &[]);
        assert!(both.force_oobe);
        assert!(both.skip_oobe);
        assert!(both.should_show_oobe(false));
    }

    #[test]
    fn parses_cli_toggle_quake_subcommand() {
        let ok = parse_cli_args(["cli", "toggle-quake"], &[]);
        assert_eq!(ok.cli_command, Some(CliSubcommand::ToggleQuake));
        assert!(ok.cli_error.is_none());

        let extra = parse_cli_args(["cli", "toggle-quake", "--extra"], &[]);
        assert!(extra.cli_command.is_none());
        assert!(extra.cli_error.is_some());
    }

    #[test]
    fn sanitizes_windows_explorer_drive_root_and_trailing_quote_cwd_args() {
        // Explorer expands `--cwd "%V"` on drive roots to `--cwd "E:\"`, where `\"` escapes the
        // closing quote so argv receives `E:"`.
        let drive_root = parse_cli_args(["--cwd", r#"E:""#], &[]);
        assert_eq!(drive_root.initial_cwd, Some(PathBuf::from(r"E:\")));

        let drive_eq = parse_cli_args([r#"--cwd=C:""#], &[]);
        assert_eq!(drive_eq.initial_cwd, Some(PathBuf::from(r"C:\")));

        let bare_drive = parse_cli_args(["--cwd", "D:"], &[]);
        assert_eq!(bare_drive.initial_cwd, Some(PathBuf::from(r"D:\")));

        let trailing_quote_dir = parse_cli_args(["--cwd", r#"E:\My Projects""#], &[]);
        assert_eq!(
            trailing_quote_dir.initial_cwd,
            Some(PathBuf::from(r"E:\My Projects"))
        );

        let cli_tab = parse_cli_args(["cli", "new-tab", "--cwd", r#"C:""#], &[]);
        assert_eq!(
            cli_tab.cli_command,
            Some(CliSubcommand::NewTab {
                cwd: Some(PathBuf::from(r"C:\")),
                profile: None,
                cmd: None,
            })
        );
    }

    #[test]
    fn parses_desktop_terminal_exec_flags_and_preserves_trailing_args_verbatim() {
        for flag in ["-e", "-x", "--execute"] {
            let parsed = parse_cli_args([flag, "nvim", "-u", "NONE", "--clean", "notes.md"], &[]);
            assert_eq!(
                parsed.exec_command,
                Some(vec![
                    "nvim".to_string(),
                    "-u".to_string(),
                    "NONE".to_string(),
                    "--clean".to_string(),
                    "notes.md".to_string(),
                ])
            );
            assert_eq!(parsed.initial_cwd, None);
            assert!(!parsed.show_help);
            assert!(!parsed.should_show_oobe(true));
        }

        let with_opts = parse_cli_args(
            [
                "--title",
                "System Monitor",
                "--workdir",
                "/var/log",
                "--hold",
                "--class",
                "htop.desktop",
                "-e",
                "htop",
                "-d",
                "10",
            ],
            &[],
        );
        assert_eq!(with_opts.initial_title.as_deref(), Some("System Monitor"));
        assert_eq!(with_opts.initial_cwd, Some(PathBuf::from("/var/log")));
        assert!(with_opts.hold_on_exit);
        assert_eq!(
            with_opts.exec_command,
            Some(vec!["htop".to_string(), "-d".to_string(), "10".to_string()])
        );

        let cmd_flag = parse_cli_args(["--command", "htop -d 10", "-T", "HTop"], &[]);
        assert_eq!(cmd_flag.exec_command, Some(vec!["htop -d 10".to_string()]));
        assert_eq!(cmd_flag.initial_title.as_deref(), Some("HTop"));

        let eq_flag = parse_cli_args(
            [
                "--execute=vim file.txt",
                "--title=Editor",
                "--workdir=/tmp",
                "--app-id=vim",
            ],
            &[],
        );
        assert_eq!(eq_flag.exec_command, Some(vec!["vim file.txt".to_string()]));
        assert_eq!(eq_flag.initial_title.as_deref(), Some("Editor"));
        assert_eq!(eq_flag.initial_cwd, Some(PathBuf::from("/tmp")));

        let double_dash = parse_cli_args(["--", "top", "-b", "-n", "1"], &[]);
        assert_eq!(
            double_dash.exec_command,
            Some(vec![
                "top".to_string(),
                "-b".to_string(),
                "-n".to_string(),
                "1".to_string(),
            ])
        );

        let secondary = with_opts.for_secondary_window();
        assert!(secondary.exec_command.is_none());
        assert!(secondary.initial_title.is_none());
        assert!(!secondary.hold_on_exit);
    }

    #[test]
    fn build_exec_session_target_handles_direct_argv_and_shell_strings() {
        let explicit_dir = PathBuf::from("/srv/work");
        let direct = build_exec_session_target(
            &["htop".to_string(), "-d".to_string(), "10".to_string()],
            Some(&explicit_dir),
            Some("Monitor"),
        )
        .expect("direct target");
        let cfg = direct.as_local_config().expect("local config");
        assert_eq!(cfg.program.as_deref(), Some("htop"));
        assert_eq!(cfg.args, vec!["-d", "10"]);
        assert_eq!(cfg.working_dir, Some(explicit_dir.clone()));
        assert_eq!(
            cfg.env
                .get(pawsh_term::PAWSH_DISABLE_SHELL_INTEGRATION_ENV)
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(direct.label, "Monitor");
        assert_eq!(direct.subtitle.as_deref(), Some("htop -d 10"));

        let shell_str = build_exec_session_target(
            &["echo hello && sleep 1".to_string()],
            Some(&explicit_dir),
            None,
        )
        .expect("shell target");
        let shell_cfg = shell_str.as_local_config().expect("local config");
        #[cfg(target_os = "windows")]
        {
            assert_eq!(shell_cfg.program.as_deref(), Some("cmd.exe"));
            assert_eq!(shell_cfg.args, vec!["/C", "echo hello && sleep 1"]);
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert_eq!(shell_cfg.program.as_deref(), Some("/bin/sh"));
            assert_eq!(shell_cfg.args, vec!["-c", "echo hello && sleep 1"]);
        }

        let single_bin = build_exec_session_target(&["btop".to_string()], None, None)
            .expect("single bin target");
        let bin_cfg = single_bin.as_local_config().expect("local config");
        assert_eq!(bin_cfg.program.as_deref(), Some("btop"));
        assert_eq!(bin_cfg.args, Vec::<String>::new());
        assert!(bin_cfg.working_dir.is_some());

        assert!(build_exec_session_target(&[], None, None).is_none());
        assert!(build_exec_session_target(&["   ".to_string()], None, None).is_none());
    }

    #[test]
    fn cli_launch_parses_name_repo_list_json_and_rejects_invalid_args() {
        let simple = parse_cli_args(["cli", "launch", "dev"], &[]);
        assert!(simple.cli_error.is_none());
        assert_eq!(
            simple.cli_command,
            Some(CliSubcommand::Launch {
                name: Some("dev".to_string()),
                repo: None,
                list: false,
                json: false,
            })
        );

        let with_repo = parse_cli_args(
            ["cli", "launch", "ops", "--repo", "/srv/my-app", "--json"],
            &[],
        );
        assert!(with_repo.cli_error.is_none());
        assert_eq!(
            with_repo.cli_command,
            Some(CliSubcommand::Launch {
                name: Some("ops".to_string()),
                repo: Some(PathBuf::from("/srv/my-app")),
                list: false,
                json: true,
            })
        );

        let list_eq = parse_cli_args(["cli", "launch", "--list", "--repo=/tmp/repo"], &[]);
        assert!(list_eq.cli_error.is_none());
        assert_eq!(
            list_eq.cli_command,
            Some(CliSubcommand::Launch {
                name: None,
                repo: Some(PathBuf::from("/tmp/repo")),
                list: true,
                json: false,
            })
        );

        let missing = parse_cli_args(["cli", "launch"], &[]);
        assert!(missing.cli_error.is_some());
        assert!(missing.cli_command.is_none());

        let unknown = parse_cli_args(["cli", "launch", "--bogus"], &[]);
        assert!(unknown.cli_error.is_some());

        let dashed_name = parse_cli_args(["cli", "launch", "--", "--repo=/evil"], &[]);
        assert!(dashed_name.cli_error.is_none());
        assert_eq!(
            dashed_name.cli_command,
            Some(CliSubcommand::Launch {
                name: Some("--repo=/evil".to_string()),
                repo: None,
                list: false,
                json: false,
            })
        );

        let help = format_cli_help();
        assert!(help.contains("launch <name>"));
    }
}
