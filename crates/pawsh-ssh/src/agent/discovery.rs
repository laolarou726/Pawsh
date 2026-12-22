//! Cross-platform SSH agent endpoint discovery (System OpenSSH, Pageant, 1Password, `IdentityAgent`).

use super::SshAgentPreference;
#[cfg(unix)]
use crate::ssh_config::expand_tilde;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Category of a discovered SSH agent endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiscoveredAgentKind {
    /// Windows OpenSSH Authentication Agent (`\\.\pipe\openssh-ssh-agent`).
    OpenSshPipe,
    /// Windows PuTTY Pageant.
    Pageant,
    /// Unix `$SSH_AUTH_SOCK`.
    UnixAuthSock,
    /// 1Password SSH Agent (Unix socket or Windows named pipe backed by 1Password).
    OnePassword,
    /// Explicit user or `~/.ssh/config` `IdentityAgent` path.
    Custom,
}

/// Concrete transport address for connecting to an SSH agent.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AgentEndpoint {
    #[cfg(unix)]
    UnixSocket(PathBuf),
    #[cfg(windows)]
    NamedPipe(String),
    #[cfg(windows)]
    Pageant,
}

impl AgentEndpoint {
    /// Human-readable path or label for diagnostics and Settings UI.
    pub fn display_path(&self) -> String {
        match self {
            #[cfg(unix)]
            Self::UnixSocket(p) => p.display().to_string(),
            #[cfg(windows)]
            Self::NamedPipe(p) => p.clone(),
            #[cfg(windows)]
            Self::Pageant => "PuTTY Pageant".to_string(),
        }
    }
}

/// Metadata describing an SSH agent candidate discovered on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredAgent {
    pub kind: DiscoveredAgentKind,
    pub display_name: String,
    pub endpoint: AgentEndpoint,
    pub available: bool,
}

/// Standard Windows OpenSSH / 1Password named pipe path.
#[cfg(windows)]
pub const WINDOWS_OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// Cross-platform SSH agent endpoint discovery engine.
pub struct AgentDiscovery;

impl AgentDiscovery {
    /// Discovers ordered, deduplicated SSH agent candidates matching `preference`.
    pub fn discover(preference: &SshAgentPreference) -> Vec<DiscoveredAgent> {
        let home = dirs::home_dir();
        Self::discover_with_env(
            preference,
            home.as_deref(),
            std::env::var("SSH_AUTH_SOCK").ok().as_deref(),
            std::env::var("LOCALAPPDATA").ok().as_deref(),
        )
    }

    /// Probes all known system & 1Password agent locations for display in SSH Settings UI.
    pub fn probe_all() -> Vec<DiscoveredAgent> {
        Self::discover(&SshAgentPreference::Auto)
    }

    /// Returns well-known 1Password Unix socket candidate paths for the current OS.
    pub fn one_password_unix_paths(home_dir: Option<&Path>) -> Vec<PathBuf> {
        let Some(home) = home_dir else {
            return Vec::new();
        };
        #[cfg(not(unix))]
        let _ = home;
        #[allow(
            unused_mut,
            reason = "paths is populated only inside cfg-gated Unix branches"
        )]
        let mut paths = Vec::new();
        #[cfg(target_os = "macos")]
        {
            paths.push(
                home.join("Library")
                    .join("Group Containers")
                    .join("2BUA8C4S2C.com.1password")
                    .join("t")
                    .join("agent.sock"),
            );
            paths.push(home.join(".1password").join("agent.sock"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            paths.push(home.join(".1password").join("agent.sock"));
            paths.push(
                home.join(".var")
                    .join("app")
                    .join("com.1password.1Password")
                    .join("data")
                    .join(".1password")
                    .join("agent.sock"),
            );
            paths.push(
                home.join("snap")
                    .join("1password")
                    .join("current")
                    .join(".1password")
                    .join("agent.sock"),
            );
        }
        paths
    }

    /// Deterministic discovery helper parameterized by home dir and environment variables.
    pub(crate) fn discover_with_env(
        preference: &SshAgentPreference,
        home_dir: Option<&Path>,
        ssh_auth_sock: Option<&str>,
        local_app_data: Option<&str>,
    ) -> Vec<DiscoveredAgent> {
        if matches!(preference, SshAgentPreference::Disabled) {
            return Vec::new();
        }

        let mut out = Vec::new();
        let mut seen: HashSet<AgentEndpoint> = HashSet::new();
        let mut push_unique = |agent: DiscoveredAgent| {
            if seen.insert(agent.endpoint.clone()) {
                out.push(agent);
            }
        };

        #[cfg(unix)]
        {
            let _ = local_app_data;
            let op_paths = Self::one_password_unix_paths(home_dir);

            match preference {
                SshAgentPreference::CustomPath { path } => {
                    let expanded = expand_tilde(&path.to_string_lossy(), home_dir);
                    let available = expanded.exists();
                    let is_1p = path_looks_like_one_password(&expanded);
                    push_unique(DiscoveredAgent {
                        kind: if is_1p {
                            DiscoveredAgentKind::OnePassword
                        } else {
                            DiscoveredAgentKind::Custom
                        },
                        display_name: if is_1p {
                            "1Password SSH Agent".to_string()
                        } else {
                            format!("Custom Agent ({})", expanded.display())
                        },
                        endpoint: AgentEndpoint::UnixSocket(expanded),
                        available,
                    });
                }
                SshAgentPreference::OnePassword => {
                    let mut added_any = false;
                    for p in &op_paths {
                        let available = p.exists();
                        if available || !added_any {
                            push_unique(DiscoveredAgent {
                                kind: DiscoveredAgentKind::OnePassword,
                                display_name: "1Password SSH Agent".to_string(),
                                endpoint: AgentEndpoint::UnixSocket(p.clone()),
                                available,
                            });
                            added_any = true;
                        }
                    }
                }
                SshAgentPreference::System => {
                    if let Some(sock) = ssh_auth_sock.filter(|s| !s.trim().is_empty()) {
                        let p = PathBuf::from(sock);
                        let available = p.exists();
                        push_unique(DiscoveredAgent {
                            kind: DiscoveredAgentKind::UnixAuthSock,
                            display_name: "System SSH Agent ($SSH_AUTH_SOCK)".to_string(),
                            endpoint: AgentEndpoint::UnixSocket(p),
                            available,
                        });
                    }
                }
                SshAgentPreference::Auto => {
                    if let Some(sock) = ssh_auth_sock.filter(|s| !s.trim().is_empty()) {
                        let p = PathBuf::from(sock);
                        let available = p.exists();
                        let is_1p = path_looks_like_one_password(&p);
                        push_unique(DiscoveredAgent {
                            kind: if is_1p {
                                DiscoveredAgentKind::OnePassword
                            } else {
                                DiscoveredAgentKind::UnixAuthSock
                            },
                            display_name: if is_1p {
                                "1Password SSH Agent ($SSH_AUTH_SOCK)".to_string()
                            } else {
                                "System SSH Agent ($SSH_AUTH_SOCK)".to_string()
                            },
                            endpoint: AgentEndpoint::UnixSocket(p),
                            available,
                        });
                    }
                    for p in &op_paths {
                        if p.exists() {
                            push_unique(DiscoveredAgent {
                                kind: DiscoveredAgentKind::OnePassword,
                                display_name: "1Password SSH Agent".to_string(),
                                endpoint: AgentEndpoint::UnixSocket(p.clone()),
                                available: true,
                            });
                        }
                    }
                }
                SshAgentPreference::Disabled => {}
            }
        }

        #[cfg(windows)]
        {
            let _ = ssh_auth_sock;
            let op_configured = windows_one_password_agent_configured(local_app_data, home_dir);
            let pipe_exists = windows_pipe_exists(WINDOWS_OPENSSH_PIPE);

            match preference {
                SshAgentPreference::CustomPath { path } => {
                    let raw = path.to_string_lossy().to_string();
                    let available = windows_pipe_exists(&raw);
                    push_unique(DiscoveredAgent {
                        kind: DiscoveredAgentKind::Custom,
                        display_name: format!("Custom Agent ({raw})"),
                        endpoint: AgentEndpoint::NamedPipe(raw),
                        available,
                    });
                }
                SshAgentPreference::OnePassword => {
                    // On Windows, 1Password registers directly on `\\.\pipe\openssh-ssh-agent`.
                    push_unique(DiscoveredAgent {
                        kind: DiscoveredAgentKind::OnePassword,
                        display_name: "1Password SSH Agent".to_string(),
                        endpoint: AgentEndpoint::NamedPipe(WINDOWS_OPENSSH_PIPE.to_string()),
                        available: pipe_exists && op_configured,
                    });
                }
                SshAgentPreference::System => {
                    push_unique(DiscoveredAgent {
                        kind: DiscoveredAgentKind::OpenSshPipe,
                        display_name: "OpenSSH Authentication Agent".to_string(),
                        endpoint: AgentEndpoint::NamedPipe(WINDOWS_OPENSSH_PIPE.to_string()),
                        available: pipe_exists,
                    });
                    push_unique(DiscoveredAgent {
                        kind: DiscoveredAgentKind::Pageant,
                        display_name: "PuTTY Pageant".to_string(),
                        endpoint: AgentEndpoint::Pageant,
                        available: true, // Pageant window presence checked lazily on connect
                    });
                }
                SshAgentPreference::Auto => {
                    let (kind, display_name) = if op_configured {
                        (
                            DiscoveredAgentKind::OnePassword,
                            "1Password SSH Agent (OpenSSH Pipe)".to_string(),
                        )
                    } else {
                        (
                            DiscoveredAgentKind::OpenSshPipe,
                            "OpenSSH Authentication Agent".to_string(),
                        )
                    };
                    push_unique(DiscoveredAgent {
                        kind,
                        display_name,
                        endpoint: AgentEndpoint::NamedPipe(WINDOWS_OPENSSH_PIPE.to_string()),
                        available: pipe_exists,
                    });
                    push_unique(DiscoveredAgent {
                        kind: DiscoveredAgentKind::Pageant,
                        display_name: "PuTTY Pageant".to_string(),
                        endpoint: AgentEndpoint::Pageant,
                        available: true,
                    });
                }
                SshAgentPreference::Disabled => {}
            }
        }

        #[cfg(not(any(unix, windows)))]
        let _ = (home_dir, ssh_auth_sock, local_app_data, &mut push_unique);

        out
    }
}

#[cfg(unix)]
fn path_looks_like_one_password(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains("1password") || lower.contains("2bua8c4s2c")
}

#[cfg(windows)]
fn windows_one_password_agent_configured(
    local_app_data: Option<&str>,
    home_dir: Option<&Path>,
) -> bool {
    if let Some(lad) = local_app_data {
        let p = Path::new(lad)
            .join("1Password")
            .join("config")
            .join("ssh")
            .join("agent.toml");
        if p.exists() {
            return true;
        }
    }
    if let Some(home) = home_dir {
        let p = home
            .join("AppData")
            .join("Local")
            .join("1Password")
            .join("config")
            .join("ssh")
            .join("agent.toml");
        if p.exists() {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn windows_pipe_exists(pipe_path: &str) -> bool {
    // `std::fs::metadata` returns Ok or PermissionDenied/Busy when the pipe server exists,
    // and NotFound when no agent owns the pipe.
    match std::fs::metadata(pipe_path) {
        Ok(_) => true,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_preference_yields_empty_list() {
        let list = AgentDiscovery::discover(&SshAgentPreference::Disabled);
        assert_eq!(list, []);
    }

    #[test]
    fn custom_path_preference_returns_single_endpoint() {
        let custom = SshAgentPreference::CustomPath {
            path: PathBuf::from(if cfg!(windows) {
                r"\\.\pipe\custom-ssh-agent"
            } else {
                "/tmp/pawsh-test-agent.sock"
            }),
        };
        let list = AgentDiscovery::discover_with_env(&custom, None, None, None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].kind, DiscoveredAgentKind::Custom);
    }

    #[cfg(windows)]
    #[test]
    fn windows_auto_discovery_includes_openssh_pipe_and_pageant() {
        let list = AgentDiscovery::discover_with_env(&SshAgentPreference::Auto, None, None, None);
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0].endpoint,
            AgentEndpoint::NamedPipe(WINDOWS_OPENSSH_PIPE.to_string())
        );
        assert_eq!(list[1].endpoint, AgentEndpoint::Pageant);
    }
}
