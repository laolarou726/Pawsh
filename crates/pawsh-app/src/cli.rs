//! Core CLI flag parser supporting built-in core switches and dynamic plugin-registered flags.

use pawsh_plugin_api::CliFlagSpec;
use std::path::PathBuf;

/// Parsed command-line launch options passed to the Pawsh Core workbench.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliLaunchOptions {
    /// Optional command sent to the startup local shell immediately after launch (`--cmd`).
    pub initial_command: Option<String>,
    /// Optional initial working directory for the startup local shell
    /// (`--cwd <dir>`, `--working-directory <dir>`, or positional `[DIR]`).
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
    /// Plugin-owned CLI flags forwarded to active plugins via `HostEvent::CliFlag`.
    pub plugin_flags: Vec<(String, Option<String>)>,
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
    /// `--oobe` always forces the setup wizard open; `--skip-oobe` suppresses it;
    /// otherwise it opens when `is_first_run` is `true`.
    #[inline]
    pub const fn should_show_oobe(&self, is_first_run: bool) -> bool {
        if self.force_oobe {
            true
        } else if self.skip_oobe {
            false
        } else {
            is_first_run
        }
    }
}

/// Parses raw process arguments (excluding `argv[0]`) using Core switches plus any
/// plugin-declared [`CliFlagSpec`]s.
pub fn parse_cli_args<I, S>(args: I, plugin_flag_specs: &[CliFlagSpec]) -> CliLaunchOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliLaunchOptions::default();
    let mut explicit_cwd = false;
    let mut positional_only = false;
    let mut iter = args.into_iter().peekable();

    while let Some(raw_arg) = iter.next() {
        let arg = raw_arg.as_ref();

        if positional_only {
            if !explicit_cwd && opts.initial_cwd.is_none() && !arg.trim().is_empty() {
                opts.initial_cwd = Some(PathBuf::from(arg));
            }
            continue;
        }

        if arg == "--" {
            positional_only = true;
            continue;
        }

        match arg {
            "-h" | "--help" => {
                opts.show_help = true;
            }
            "-V" | "--version" => {
                opts.show_version = true;
            }
            "--no-update-check" => {
                opts.no_update_check = true;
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
            "--cwd" | "--working-directory" => {
                if let Some(val) = iter.next() {
                    let dir = val.as_ref();
                    if !dir.trim().is_empty() {
                        opts.initial_cwd = Some(PathBuf::from(dir));
                        explicit_cwd = true;
                    }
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
                        "--cwd" | "--working-directory" => {
                            if !value.trim().is_empty() {
                                opts.initial_cwd = Some(PathBuf::from(value));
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
                    if !explicit_cwd && opts.initial_cwd.is_none() {
                        opts.initial_cwd = Some(PathBuf::from(arg));
                    }
                }
            }
        }
    }

    opts
}

/// Formats CLI usage text combining Core flags and all registered plugin flags.
pub fn format_help(plugin_flag_specs: &[CliFlagSpec]) -> String {
    let mut out = String::from(
        "Pawsh — High-Performance Modular GPU Terminal Emulator\n\n\
         USAGE:\n  \
           pawsh [OPTIONS] [DIR]\n\n\
         CORE OPTIONS:\n  \
           --cwd <dir>, --working-directory <dir>\n                            \
           Start the initial local shell in <dir>\n  \
           --cmd <command>           Run an initial command in the startup local shell\n  \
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
         -h, --help                Print help\n",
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

        // `--cwd <dir>`
        let a = parse_cli_args(["--cwd", "/srv/project"], &specs);
        assert_eq!(a.initial_cwd, Some(PathBuf::from("/srv/project")));

        // `--cwd=<dir>`
        let b = parse_cli_args(["--cwd=C:\\Users\\dev\\My App"], &specs);
        assert_eq!(b.initial_cwd, Some(PathBuf::from("C:\\Users\\dev\\My App")));

        // `--working-directory <dir>` and `--working-directory=<dir>`
        let c = parse_cli_args(["--working-directory", "/var/log"], &specs);
        assert_eq!(c.initial_cwd, Some(PathBuf::from("/var/log")));

        let d = parse_cli_args(["--working-directory=/opt/pawsh"], &specs);
        assert_eq!(d.initial_cwd, Some(PathBuf::from("/opt/pawsh")));

        // Positional directory (including paths containing `=` and after boolean plugin flags)
        let pos = parse_cli_args(["--open-quick-connect", "/tmp/dir=1"], &specs);
        assert_eq!(pos.initial_cwd, Some(PathBuf::from("/tmp/dir=1")));
        assert_eq!(
            pos.plugin_flags,
            vec![("--open-quick-connect".to_string(), None)]
        );

        // Positional after `--` sentinel (even starting with `-`)
        let dashed = parse_cli_args(["--no-plugins", "--", "-weird-dir"], &specs);
        assert!(dashed.no_plugins);
        assert_eq!(dashed.initial_cwd, Some(PathBuf::from("-weird-dir")));

        // Explicit `--cwd` takes precedence over positional directory in either order
        let explicit_first = parse_cli_args(["--cwd", "/explicit", "/positional"], &specs);
        assert_eq!(explicit_first.initial_cwd, Some(PathBuf::from("/explicit")));

        let explicit_second =
            parse_cli_args(["/positional", "--working-directory=/explicit"], &specs);
        assert_eq!(
            explicit_second.initial_cwd,
            Some(PathBuf::from("/explicit"))
        );

        // Blank `--cwd=` is ignored without leaking into plugin flags
        let blank = parse_cli_args(["--cwd="], &specs);
        assert_eq!(blank.initial_cwd, None);
        assert_eq!(blank.plugin_flags, Vec::new());
    }

    #[test]
    fn help_formatter_includes_plugin_options() {
        let specs = vec![CliFlagSpec {
            flag: "--theme",
            takes_value: true,
            help: "Override active color theme",
            owner: PluginId::new("pawsh.themes"),
        }];
        let help = format_help(&specs);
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

        // Explicit `--oobe` takes precedence over `--skip-oobe`.
        let both = parse_cli_args(["--skip-oobe", "--oobe"], &[]);
        assert!(both.force_oobe);
        assert!(both.skip_oobe);
        assert!(both.should_show_oobe(false));
    }
}
