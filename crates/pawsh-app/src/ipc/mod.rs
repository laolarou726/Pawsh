//! Single-instance local IPC server, headless client (`pawsh cli`), and authenticated
//! length-prefixed JSON RPC protocol (`P2.2`).
//!
//! Security model:
//! - On Unix (`#[cfg(unix)]`), binds a `0600` Unix domain socket under `$XDG_RUNTIME_DIR`
//!   (falling back to `<config_dir>`) paired with a 256-bit CSPRNG token stored in a `0600` file.
//! - On Windows (`#[cfg(windows)]`), binds a local-only Named Pipe (`reject_remote_clients(true)`)
//!   or falls back to `127.0.0.1` loopback TCP, always requiring constant-time verification of a
//!   per-instance 256-bit CSPRNG token stored in the user-scoped config directory.

pub mod client;
pub mod protocol;
pub mod server;

pub use client::{
    DEFAULT_IPC_CLIENT_TIMEOUT, IpcClient, IpcClientError, SINGLE_INSTANCE_PROBE_TIMEOUT,
    format_cli_response, format_sessions_table, run_cli_subcommand_blocking,
    run_cli_subcommand_with_client_blocking, subcommand_to_request,
    try_forward_single_instance_launch, try_wake_hidden_quake_instance,
};
pub use protocol::{
    IPC_PROTOCOL_VERSION, IpcDiscoveryRecord, IpcDispatchFuture, IpcEnvelope, IpcError,
    IpcErrorCode, IpcFrameError, IpcRequest, IpcRequestHandler, IpcResponse, IpcResponseData,
    IpcTransportEndpoint, LaunchConfigListItem, MAX_IPC_FRAME_BYTES, McpServerToolRequest,
    SessionSummary, SplitPaneDirection, read_json_frame, write_json_frame,
};
pub use server::{IpcServer, IpcServerHandle};

use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Discovery JSON filename storing the active IPC transport endpoint & token path.
pub const IPC_DISCOVERY_FILENAME: &str = "pawsh-ipc.json";
/// Per-instance 256-bit authentication token filename (`0600` on Unix).
pub const IPC_TOKEN_FILENAME: &str = "pawsh-ipc.token";
/// Unix domain socket filename (`0600` on Unix).
#[cfg(unix)]
pub const IPC_UNIX_SOCKET_FILENAME: &str = "pawsh-ipc.sock";

/// Resolves the directory where Pawsh stores its local IPC endpoint, socket, and token files.
///
/// - On Unix, prefers `$XDG_RUNTIME_DIR` when set and writable, falling back to `config_root`.
/// - On Windows and other targets, uses `config_root`.
pub fn resolve_ipc_runtime_dir(config_root: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
            && !runtime_dir.is_empty()
        {
            let dir = PathBuf::from(runtime_dir);
            if dir.is_dir() {
                return dir;
            }
        }
    }
    config_root.to_path_buf()
}

pub fn discovery_file_path(ipc_dir: &Path) -> PathBuf {
    ipc_dir.join(IPC_DISCOVERY_FILENAME)
}

pub fn token_file_path(ipc_dir: &Path) -> PathBuf {
    ipc_dir.join(IPC_TOKEN_FILENAME)
}

#[cfg(unix)]
pub fn unix_socket_path(ipc_dir: &Path) -> PathBuf {
    ipc_dir.join(IPC_UNIX_SOCKET_FILENAME)
}

/// Derives a deterministic, user-scoped Windows Named Pipe path for `ipc_dir`
/// (`\\.\pipe\pawsh-ipc-<16-hex-chars>`).
#[cfg(windows)]
pub fn windows_pipe_name_for_dir(ipc_dir: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ipc_dir.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let short_hex = hex::encode(&digest[..8]);
    format!(r"\\.\pipe\pawsh-ipc-{short_hex}")
}

/// Generates a cryptographically random 256-bit hex authentication token using `ring`'s OS CSPRNG.
pub fn generate_auth_token() -> String {
    let rng = SystemRandom::new();
    let mut buf = [0u8; 32];
    if rng.fill(&mut buf).is_err() {
        // Fallback entropy mix if OS CSPRNG ever returns an error in exotic environments.
        let mut hasher = Sha256::new();
        hasher.update(uuid::Uuid::new_v4().as_bytes());
        hasher.update(uuid::Uuid::new_v4().as_bytes());
        hasher.update(std::process::id().to_le_bytes());
        buf.copy_from_slice(&hasher.finalize());
    }
    hex::encode(buf)
}

/// Constant-time verification of authentication tokens by comparing SHA-256 digests with a
/// full-width bitwise fold (avoids both byte-value and token-length timing side channels).
pub fn constant_time_token_eq(provided: &[u8], expected: &[u8]) -> bool {
    let a = Sha256::digest(provided);
    let b = Sha256::digest(expected);
    let mut diff = u8::from(provided.len() != expected.len());
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Writes `bytes` to `path` with owner-only `0600` permissions on Unix.
pub fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.flush()?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{CliSplitDirection, CliSubcommand};
    use parking_lot::Mutex;
    use std::sync::Arc;

    fn temp_ipc_dir(label: &str) -> PathBuf {
        let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let tag: String = label.chars().take(6).collect();
        // Keep Unix domain socket paths well under macOS's 104-byte `sun_path` limit
        // (`std::env::temp_dir()` on macOS expands to `/var/folders/.../T/`).
        #[cfg(unix)]
        let base = {
            let tmp = PathBuf::from("/tmp");
            if tmp.is_dir() {
                tmp
            } else {
                std::env::temp_dir()
            }
        };
        #[cfg(not(unix))]
        let base = std::env::temp_dir();
        let dir = base.join(format!("pw-ipc-{tag}-{}-{short_id}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp ipc dir");
        dir
    }

    struct MockWorkbenchIpc {
        recorded: Mutex<Vec<IpcRequest>>,
        sessions: Mutex<Vec<SessionSummary>>,
        active_theme: Mutex<String>,
    }

    impl MockWorkbenchIpc {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                recorded: Mutex::new(Vec::new()),
                sessions: Mutex::new(vec![SessionSummary {
                    session_id: "11111111-1111-4111-8111-111111111111".to_string(),
                    window_id: "win-1".to_string(),
                    tab_id: "tab-1".to_string(),
                    pane_id: "pane-1".to_string(),
                    title: "PowerShell".to_string(),
                    tab_title: "PowerShell".to_string(),
                    transport_id: "local".to_string(),
                    cwd: Some("/workspace/pawsh".to_string()),
                    env_tag: None,
                    connected: true,
                    focused: true,
                    cols: 120,
                    rows: 40,
                }]),
                active_theme: Mutex::new("pawsh-obsidian".to_string()),
            })
        }
    }

    impl IpcRequestHandler for MockWorkbenchIpc {
        fn handle(&self, request: IpcRequest) -> IpcDispatchFuture {
            self.recorded.lock().push(request.clone());
            let resp = match request {
                IpcRequest::Ping => IpcResponse::ok(IpcResponseData::Pong {
                    pid: std::process::id(),
                    version: env!("CARGO_PKG_VERSION").to_string(),
                }),
                IpcRequest::NewWindow { cwd } => IpcResponse::ok(IpcResponseData::WindowOpened {
                    window_id: Some("win-2".to_string()),
                    message: format!("opened window cwd={cwd:?}"),
                }),
                IpcRequest::NewTab { .. } => IpcResponse::ok(IpcResponseData::TabOpened {
                    window_id: "win-1".to_string(),
                    tab_id: "tab-2".to_string(),
                    pane_id: "pane-2".to_string(),
                    session_id: "22222222-2222-4222-8222-222222222222".to_string(),
                }),
                IpcRequest::SplitPane { .. } => IpcResponse::ok(IpcResponseData::PaneSplit {
                    window_id: "win-1".to_string(),
                    tab_id: "tab-1".to_string(),
                    pane_id: "pane-3".to_string(),
                    session_id: "33333333-3333-4333-8333-333333333333".to_string(),
                }),
                IpcRequest::SendText {
                    session_id,
                    text,
                    append_newline,
                } => {
                    let bytes = text.len() + usize::from(append_newline);
                    IpcResponse::ok(IpcResponseData::TextSent {
                        session_id: session_id
                            .unwrap_or_else(|| "11111111-1111-4111-8111-111111111111".to_string()),
                        bytes_written: bytes,
                    })
                }
                IpcRequest::GetText {
                    session_id,
                    include_scrollback,
                    lines,
                } => {
                    let all_lines = if include_scrollback {
                        vec!["hist-1", "hist-2", "view-1", "view-2"]
                    } else {
                        vec!["view-1", "view-2"]
                    };
                    let start = lines.map_or(0, |n| all_lines.len().saturating_sub(n));
                    let slice = &all_lines[start..];
                    IpcResponse::ok(IpcResponseData::TextOutput {
                        session_id: session_id
                            .unwrap_or_else(|| "11111111-1111-4111-8111-111111111111".to_string()),
                        text: slice.join("\n"),
                        line_count: slice.len(),
                    })
                }
                IpcRequest::ListSessions => IpcResponse::ok(IpcResponseData::Sessions {
                    sessions: self.sessions.lock().clone(),
                }),
                IpcRequest::FocusSession { session_id } => {
                    if self
                        .sessions
                        .lock()
                        .iter()
                        .any(|s| s.session_id == session_id)
                    {
                        IpcResponse::ok(IpcResponseData::SessionFocused {
                            window_id: "win-1".to_string(),
                            tab_id: "tab-1".to_string(),
                            pane_id: "pane-1".to_string(),
                            session_id,
                        })
                    } else {
                        IpcResponse::err(IpcError::not_found(format!(
                            "session '{session_id}' not found"
                        )))
                    }
                }
                IpcRequest::SetTheme { name } => {
                    if name == "unknown-theme" {
                        IpcResponse::err(IpcError::not_found("theme not found"))
                    } else {
                        *self.active_theme.lock() = name.clone();
                        IpcResponse::ok(IpcResponseData::ThemeUpdated { theme: name })
                    }
                }
                IpcRequest::ToggleQuake => IpcResponse::ok(IpcResponseData::QuakeToggled {
                    enabled: true,
                    visible: true,
                }),
                IpcRequest::WakeHiddenQuake => {
                    IpcResponse::ok(IpcResponseData::QuakeWoken { woken: true })
                }
                IpcRequest::DispatchCliFlags { flags } => {
                    IpcResponse::ok(IpcResponseData::CliFlagsDispatched {
                        handled: !flags.is_empty(),
                    })
                }
                IpcRequest::LaunchConfig { name, list, .. } => {
                    if list {
                        IpcResponse::ok(IpcResponseData::LaunchConfigs {
                            configs: vec![LaunchConfigListItem {
                                name: "dev".to_string(),
                                description: "Local dev layout".to_string(),
                                source: "user".to_string(),
                                tab_count: 2,
                                pane_count: 3,
                                repo_root: None,
                                trusted: true,
                                has_startup_commands: false,
                            }],
                        })
                    } else if let Some(cfg_name) = name {
                        if cfg_name == "missing" {
                            IpcResponse::err(IpcError::not_found(format!(
                                "launch config '{cfg_name}' not found"
                            )))
                        } else {
                            IpcResponse::ok(IpcResponseData::LaunchConfigOpened {
                                name: cfg_name,
                                tabs_opened: 2,
                                panes_opened: 3,
                                prompting_trust: false,
                            })
                        }
                    } else {
                        IpcResponse::err(IpcError::invalid_request(
                            "launch config name is required",
                        ))
                    }
                }
                IpcRequest::McpToolCall { .. } => {
                    IpcResponse::err(IpcError::disabled("MCP server disabled in mock"))
                }
            };
            Box::pin(async move { resp })
        }
    }

    #[test]
    fn token_generation_and_constant_time_comparison() {
        let t1 = generate_auth_token();
        let t2 = generate_auth_token();
        assert_eq!(t1.len(), 64);
        assert_eq!(t2.len(), 64);
        assert_ne!(t1, t2);
        assert!(constant_time_token_eq(t1.as_bytes(), t1.as_bytes()));
        assert!(!constant_time_token_eq(t1.as_bytes(), t2.as_bytes()));
        assert!(!constant_time_token_eq(b"short", t1.as_bytes()));
    }

    #[test]
    fn ipc_server_and_client_roundtrip_all_8_commands_auth_rejection_and_cleanup() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime");
        let dir = temp_ipc_dir("full-roundtrip");
        let mock = MockWorkbenchIpc::new();

        let server = IpcServer::start_in_dir(rt.handle(), &dir, mock.clone())
            .expect("start local IPC server");
        let disc_path = server.discovery_path().to_path_buf();
        let tok_path = server.token_path().to_path_buf();
        assert!(disc_path.is_file());
        assert!(tok_path.is_file());

        // 1. Wrong auth token MUST be rejected with Unauthorized!
        let bad_client = IpcClient::discover_in_dir(&dir)
            .expect("discover running IPC server")
            .with_token("0000000000000000000000000000000000000000000000000000000000000000");
        let bad_resp = rt
            .block_on(bad_client.send_raw(IpcRequest::ListSessions))
            .expect("receive unauthorized response");
        assert!(matches!(
            bad_resp,
            IpcResponse::Err {
                error: IpcError {
                    code: IpcErrorCode::Unauthorized,
                    ..
                }
            }
        ));

        // 2. Valid discovered client succeeds on Ping + ALL 8 RPC commands!
        let client = IpcClient::discover_in_dir(&dir).expect("discover valid client");
        let (pid, ver) = rt.block_on(client.ping()).expect("ping succeeds");
        assert_eq!(pid, std::process::id());
        assert_eq!(ver, env!("CARGO_PKG_VERSION"));

        // (1) new-window
        let r1 = rt
            .block_on(client.request(IpcRequest::NewWindow {
                cwd: Some("/tmp".to_string()),
            }))
            .expect("new-window");
        assert!(matches!(r1, IpcResponseData::WindowOpened { .. }));

        // (2) new-tab
        let r2 = rt
            .block_on(client.request(IpcRequest::NewTab {
                cwd: Some("/workspace".to_string()),
                profile: Some("PowerShell".to_string()),
                command: Some("git status".to_string()),
                exec: Some(vec!["htop".to_string(), "-d".to_string(), "10".to_string()]),
                title: Some("Monitor".to_string()),
                hold: true,
            }))
            .expect("new-tab");
        assert!(matches!(r2, IpcResponseData::TabOpened { .. }));

        // (3) split-pane
        let r3 = rt
            .block_on(client.request(IpcRequest::SplitPane {
                direction: SplitPaneDirection::Down,
                cwd: Some("/srv".to_string()),
                session_id: Some("11111111-1111-4111-8111-111111111111".to_string()),
            }))
            .expect("split-pane");
        assert!(matches!(r3, IpcResponseData::PaneSplit { .. }));

        // (4) send-text
        let r4 = rt
            .block_on(client.request(IpcRequest::SendText {
                session_id: None,
                text: "echo hello".to_string(),
                append_newline: false,
            }))
            .expect("send-text");
        assert_eq!(
            r4,
            IpcResponseData::TextSent {
                session_id: "11111111-1111-4111-8111-111111111111".to_string(),
                bytes_written: 10,
            }
        );

        // (5) get-text (scrollback + lines cap)
        let r5 = rt
            .block_on(client.request(IpcRequest::GetText {
                session_id: None,
                include_scrollback: true,
                lines: Some(3),
            }))
            .expect("get-text");
        assert_eq!(
            r5,
            IpcResponseData::TextOutput {
                session_id: "11111111-1111-4111-8111-111111111111".to_string(),
                text: "hist-2\nview-1\nview-2".to_string(),
                line_count: 3,
            }
        );

        // (6) list-sessions (both JSON and table CLI formatting)
        let r6 = rt
            .block_on(client.request(IpcRequest::ListSessions))
            .expect("list-sessions");
        let json_out = format_cli_response(&CliSubcommand::ListSessions { json: true }, &r6);
        let parsed: Vec<SessionSummary> =
            serde_json::from_str(&json_out).expect("valid JSON session list");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "PowerShell");
        let table_out = format_cli_response(&CliSubcommand::ListSessions { json: false }, &r6);
        assert!(table_out.contains("SESSION") && table_out.contains("PowerShell"));

        // (7) focus-session (valid + missing)
        let r7 = rt
            .block_on(client.request(IpcRequest::FocusSession {
                session_id: "11111111-1111-4111-8111-111111111111".to_string(),
            }))
            .expect("focus-session");
        assert!(matches!(r7, IpcResponseData::SessionFocused { .. }));
        // (toggle-quake)
        let r_quake = rt
            .block_on(client.request(IpcRequest::ToggleQuake))
            .expect("toggle-quake");
        assert_eq!(
            r_quake,
            IpcResponseData::QuakeToggled {
                enabled: true,
                visible: true,
            }
        );
        assert_eq!(
            format_cli_response(&CliSubcommand::ToggleQuake, &r_quake),
            "quake visor shown"
        );
        let r_wake = rt
            .block_on(client.request(IpcRequest::WakeHiddenQuake))
            .expect("wake-hidden-quake");
        assert_eq!(r_wake, IpcResponseData::QuakeWoken { woken: true });
        let missing = rt.block_on(client.request(IpcRequest::FocusSession {
            session_id: "missing-id".to_string(),
        }));
        assert!(matches!(
            missing,
            Err(IpcClientError::Remote(IpcError {
                code: IpcErrorCode::NotFound,
                ..
            }))
        ));

        // (8) set-theme
        let r8 = rt
            .block_on(client.request(IpcRequest::SetTheme {
                name: "tokyo-night".to_string(),
            }))
            .expect("set-theme");
        assert_eq!(
            r8,
            IpcResponseData::ThemeUpdated {
                theme: "tokyo-night".to_string()
            }
        );
        assert_eq!(*mock.active_theme.lock(), "tokyo-night");

        // (9) launch (list + launch named config + missing config error)
        let r9_list = rt
            .block_on(client.request(IpcRequest::LaunchConfig {
                name: None,
                repo: None,
                list: true,
            }))
            .expect("launch --list");
        let list_json = format_cli_response(
            &CliSubcommand::Launch {
                name: None,
                repo: None,
                list: true,
                json: true,
            },
            &r9_list,
        );
        let parsed_cfgs: Vec<LaunchConfigListItem> =
            serde_json::from_str(&list_json).expect("valid JSON launch config list");
        assert_eq!(parsed_cfgs.len(), 1);
        assert_eq!(parsed_cfgs[0].name, "dev");

        let list_table = format_cli_response(
            &CliSubcommand::Launch {
                name: None,
                repo: None,
                list: true,
                json: false,
            },
            &r9_list,
        );
        assert!(list_table.contains("NAME") && list_table.contains("dev"));

        let r9_open = rt
            .block_on(client.request(IpcRequest::LaunchConfig {
                name: Some("dev".to_string()),
                repo: None,
                list: false,
            }))
            .expect("launch dev");
        assert_eq!(
            r9_open,
            IpcResponseData::LaunchConfigOpened {
                name: "dev".to_string(),
                tabs_opened: 2,
                panes_opened: 3,
                prompting_trust: false,
            }
        );

        let r9_missing = rt.block_on(client.request(IpcRequest::LaunchConfig {
            name: Some("missing".to_string()),
            repo: None,
            list: false,
        }));
        assert!(matches!(
            r9_missing,
            Err(IpcClientError::Remote(IpcError {
                code: IpcErrorCode::NotFound,
                ..
            }))
        ));

        // Subcommand -> request mapping sanity check
        assert_eq!(
            subcommand_to_request(&CliSubcommand::Launch {
                name: Some("dev".to_string()),
                repo: Some(PathBuf::from("/tmp/project")),
                list: false,
                json: false,
            }),
            IpcRequest::LaunchConfig {
                name: Some("dev".to_string()),
                repo: Some("/tmp/project".to_string()),
                list: false,
            }
        );
        assert_eq!(
            subcommand_to_request(&CliSubcommand::SplitPane {
                direction: CliSplitDirection::Left,
                cwd: Some(PathBuf::from("/tmp")),
                session: Some("abc".to_string()),
            }),
            IpcRequest::SplitPane {
                direction: SplitPaneDirection::Left,
                cwd: Some("/tmp".to_string()),
                session_id: Some("abc".to_string()),
            }
        );

        // 3. Graceful shutdown removes discovery & token files cleanly!
        server.shutdown();
        assert!(!disc_path.exists(), "discovery file must be cleaned up");
        assert!(!tok_path.exists(), "token file must be cleaned up");
        assert!(matches!(
            IpcClient::discover_in_dir(&dir),
            Err(IpcClientError::NotRunning(_))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loopback_ipc_fallback_roundtrip_and_blocking_cli_helper() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("build tokio runtime");
        let dir = temp_ipc_dir("loopback");
        let mock = MockWorkbenchIpc::new();

        let server = IpcServer::start_loopback_in_dir(rt.handle(), &dir, mock)
            .expect("start loopback IPC server");
        assert!(matches!(
            server.transport(),
            IpcTransportEndpoint::Loopback { .. }
        ));

        let client = IpcClient::discover_in_dir(&dir).expect("discover loopback server");
        let json_text = run_cli_subcommand_with_client_blocking(
            &client,
            &CliSubcommand::ListSessions { json: true },
        )
        .expect("blocking CLI list-sessions --json");
        let parsed: Vec<SessionSummary> = serde_json::from_str(&json_text).expect("valid JSON");
        assert_eq!(parsed.len(), 1);

        drop(server);
        assert!(!discovery_file_path(&dir).exists());
        assert!(!token_file_path(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
