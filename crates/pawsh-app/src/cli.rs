//! Core CLI flag parser supporting built-in core switches and dynamic plugin-registered flags.

use pawsh_plugin_api::CliFlagSpec;

/// Parsed command-line launch options passed to the Pawsh Core workbench.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliLaunchOptions {
    /// Optional command sent to the startup local shell immediately after launch (`--cmd`).
    pub initial_command: Option<String>,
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
    /// Plugin-owned CLI flags forwarded to active plugins via `HostEvent::CliFlag`.
    pub plugin_flags: Vec<(String, Option<String>)>,
    /// True when `-h` or `--help` was requested.
    pub show_help: bool,
}

/// Parses raw process arguments (excluding `argv[0]`) using Core switches plus any
/// plugin-declared [`CliFlagSpec`]s.
pub fn parse_cli_args<I, S>(args: I, plugin_flag_specs: &[CliFlagSpec]) -> CliLaunchOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliLaunchOptions::default();
    let mut iter = args.into_iter().peekable();

    while let Some(raw_arg) = iter.next() {
        let arg = raw_arg.as_ref();
        match arg {
            "-h" | "--help" => {
                opts.show_help = true;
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
            _ => {
                // Support `--flag=value` syntax for both core and plugin flags.
                if let Some((flag, value)) = arg.split_once('=') {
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
           pawsh [OPTIONS]\n\n\
         CORE OPTIONS:\n  \
           --cmd <command>           Run an initial command in the startup local shell\n  \
           --no-plugins, --safe-mode Launch with all plugins disabled (pure core terminal)\n  \
           --enable-plugin <id>      Enable a plugin for this session\n  \
           --disable-plugin <id>     Disable a plugin for this session\n  \
           --open-settings           Open Preferences slide-over panel on launch\n  \
           --settings-tab <slug>     Open Preferences directly to a tab (terminal, plugins, ...)\n  \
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
            out.push_str(&format!(
                "  {label:<25} {} [{}]\n",
                spec.help,
                spec.owner.as_str()
            ));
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
        assert_eq!(
            opts.plugin_flags,
            vec![
                ("--theme".to_string(), Some("tokyo-night".to_string())),
                ("--open-quick-connect".to_string(), None),
            ]
        );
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
        assert!(help.contains("--no-plugins"));
        assert!(help.contains("--theme <value>"));
        assert!(help.contains("pawsh.themes"));
    }
}
