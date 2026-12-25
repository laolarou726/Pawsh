//! Authenticated local IPC server accepting single-instance reuse and `pawsh cli` requests.
//!
//! Transport selection:
//! - `#[cfg(unix)]`: Unix domain socket at `<ipc_dir>/pawsh-ipc.sock` with `0600` permissions
//!   and a per-instance 256-bit random auth token stored in a `0600` file.
//! - `#[cfg(windows)]`: Windows Named Pipe (`\\.\pipe\pawsh-ipc-<hash>`) with
//!   `reject_remote_clients(true)` + per-instance 256-bit random auth token; automatically falls
//!   back to authenticated `127.0.0.1` loopback TCP if Named Pipe creation is restricted by the
//!   host environment.

use crate::ipc::protocol::{
    IPC_PROTOCOL_VERSION, IpcDiscoveryRecord, IpcEnvelope, IpcError, IpcFrameError, IpcRequest,
    IpcRequestHandler, IpcResponse, IpcResponseData, IpcTransportEndpoint, read_json_frame,
    write_json_frame,
};
use crate::ipc::{
    constant_time_token_eq, discovery_file_path, generate_auth_token, resolve_ipc_runtime_dir,
    token_file_path, write_private_file,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::watch;
use uuid::Uuid;

#[cfg(unix)]
use crate::ipc::unix_socket_path;
#[cfg(windows)]
use crate::ipc::windows_pipe_name_for_dir;

/// Maximum time allowed for reading a client request or writing a response frame.
const CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Lifecycle handle for a running local [`IpcServer`].
///
/// Shuts down the listener task and removes owned socket/discovery/token files cleanly on
/// [`Self::shutdown`] or [`Drop`].
pub struct IpcServerHandle {
    instance_id: String,
    ipc_dir: PathBuf,
    discovery_path: PathBuf,
    token_path: PathBuf,
    #[cfg(unix)]
    socket_path: Option<PathBuf>,
    transport: IpcTransportEndpoint,
    token: String,
    owns_discovery_files: bool,
    shutdown_tx: watch::Sender<bool>,
    cleaned_up: AtomicBool,
}

impl std::fmt::Debug for IpcServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcServerHandle")
            .field("instance_id", &self.instance_id)
            .field("ipc_dir", &self.ipc_dir)
            .field("transport", &self.transport)
            .field("owns_discovery_files", &self.owns_discovery_files)
            .finish_non_exhaustive()
    }
}

impl IpcServerHandle {
    pub fn ipc_dir(&self) -> &Path {
        &self.ipc_dir
    }

    pub fn discovery_path(&self) -> &Path {
        &self.discovery_path
    }

    pub fn token_path(&self) -> &Path {
        &self.token_path
    }

    pub fn transport(&self) -> &IpcTransportEndpoint {
        &self.transport
    }

    pub fn auth_token(&self) -> &str {
        &self.token
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    /// Signals the background listener loop to stop and removes owned discovery/token/socket files.
    pub fn shutdown(&self) {
        tracing::info!(instance_id = %self.instance_id, "local IPC server shutting down");
        let _ = self.shutdown_tx.send(true);
        self.cleanup_files();
    }

    fn cleanup_files(&self) {
        if self.cleaned_up.swap(true, Ordering::AcqRel) {
            return;
        }
        if !self.owns_discovery_files {
            return;
        }

        // Only remove discovery/token files if they still belong to THIS instance, so a closing
        // secondary instance never clobbers a newer/primary Pawsh instance's discovery files.
        let still_ours = std::fs::read(&self.discovery_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<IpcDiscoveryRecord>(&bytes).ok())
            .is_none_or(|rec| rec.instance_id == self.instance_id);

        if still_ours {
            let _ = std::fs::remove_file(&self.discovery_path);
            let _ = std::fs::remove_file(&self.token_path);
            #[cfg(unix)]
            if let Some(ref sock) = self.socket_path {
                let _ = std::fs::remove_file(sock);
            }
        }
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Local authenticated IPC server hosting Pawsh's remote-control RPC protocol.
pub struct IpcServer;

impl IpcServer {
    /// Starts the IPC server using the platform default runtime directory for `config_root`.
    pub fn start_for_config_dir(
        runtime: &TokioHandle,
        config_root: &Path,
        handler: Arc<dyn IpcRequestHandler>,
    ) -> std::io::Result<IpcServerHandle> {
        let ipc_dir = resolve_ipc_runtime_dir(config_root);
        Self::start_in_dir(runtime, &ipc_dir, handler)
    }

    /// Starts the IPC server scoped to `ipc_dir` (ideal for isolated tests and per-profile runs).
    pub fn start_in_dir(
        runtime: &TokioHandle,
        ipc_dir: &Path,
        handler: Arc<dyn IpcRequestHandler>,
    ) -> std::io::Result<IpcServerHandle> {
        std::fs::create_dir_all(ipc_dir)?;
        let instance_id = Uuid::new_v4().to_string();
        let token = generate_auth_token();
        let discovery_path = discovery_file_path(ipc_dir);
        let token_path = token_file_path(ipc_dir);

        let _guard = runtime.enter();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        #[cfg(unix)]
        let (transport, socket_path) =
            bind_unix_listener(runtime, ipc_dir, &token, handler, shutdown_rx)?;

        #[cfg(windows)]
        let transport = bind_windows_listener(runtime, ipc_dir, &token, handler, shutdown_rx)?;

        #[cfg(not(any(unix, windows)))]
        let transport = bind_loopback_listener(runtime, &token, handler, shutdown_rx)?;

        write_private_file(&token_path, token.as_bytes())?;
        let record = IpcDiscoveryRecord {
            version: IPC_PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            pid: std::process::id(),
            transport: transport.clone(),
            token_path: token_path.clone(),
        };
        let record_bytes = serde_json::to_vec_pretty(&record).map_err(std::io::Error::other)?;
        write_private_file(&discovery_path, &record_bytes)?;
        tracing::info!(
            instance_id = %instance_id,
            transport = ?transport,
            pid = std::process::id(),
            "local IPC server started"
        );

        Ok(IpcServerHandle {
            instance_id,
            ipc_dir: ipc_dir.to_path_buf(),
            discovery_path,
            token_path,
            #[cfg(unix)]
            socket_path,
            transport,
            token,
            owns_discovery_files: true,
            shutdown_tx,
            cleaned_up: AtomicBool::new(false),
        })
    }

    /// Starts an authenticated `127.0.0.1` loopback IPC server in `ipc_dir` (useful on every
    /// platform for deterministic network-free testing and fallback verification).
    pub fn start_loopback_in_dir(
        runtime: &TokioHandle,
        ipc_dir: &Path,
        handler: Arc<dyn IpcRequestHandler>,
    ) -> std::io::Result<IpcServerHandle> {
        std::fs::create_dir_all(ipc_dir)?;
        let instance_id = Uuid::new_v4().to_string();
        let token = generate_auth_token();
        let discovery_path = discovery_file_path(ipc_dir);
        let token_path = token_file_path(ipc_dir);

        let _guard = runtime.enter();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let transport = bind_loopback_listener(runtime, &token, handler, shutdown_rx)?;

        write_private_file(&token_path, token.as_bytes())?;
        let record = IpcDiscoveryRecord {
            version: IPC_PROTOCOL_VERSION,
            instance_id: instance_id.clone(),
            pid: std::process::id(),
            transport: transport.clone(),
            token_path: token_path.clone(),
        };
        let record_bytes = serde_json::to_vec_pretty(&record).map_err(std::io::Error::other)?;
        write_private_file(&discovery_path, &record_bytes)?;
        tracing::info!(
            instance_id = %instance_id,
            transport = ?transport,
            pid = std::process::id(),
            "local loopback IPC server started"
        );

        Ok(IpcServerHandle {
            instance_id,
            ipc_dir: ipc_dir.to_path_buf(),
            discovery_path,
            token_path,
            #[cfg(unix)]
            socket_path: None,
            transport,
            token,
            owns_discovery_files: true,
            shutdown_tx,
            cleaned_up: AtomicBool::new(false),
        })
    }
}

#[cfg(unix)]
fn bind_unix_listener(
    runtime: &TokioHandle,
    ipc_dir: &Path,
    token: &str,
    handler: Arc<dyn IpcRequestHandler>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<(IpcTransportEndpoint, Option<PathBuf>)> {
    use std::os::unix::fs::PermissionsExt;

    let sock_path = unix_socket_path(ipc_dir);
    if sock_path.exists() {
        let _ = std::fs::remove_file(&sock_path);
    }
    let listener = tokio::net::UnixListener::bind(&sock_path)?;
    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600))?;

    let expected_token: Arc<str> = Arc::from(token);
    runtime.spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _)) => {
                            let tok = Arc::clone(&expected_token);
                            let h = Arc::clone(&handler);
                            tokio::spawn(async move {
                                handle_client_stream(stream, tok, h).await;
                            });
                        }
                        Err(err) => {
                            tracing::debug!(%err, "IPC unix listener accept error");
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                    }
                }
            }
        }
    });

    Ok((
        IpcTransportEndpoint::Unix {
            socket_path: sock_path.clone(),
        },
        Some(sock_path),
    ))
}

#[cfg(windows)]
fn bind_windows_listener(
    runtime: &TokioHandle,
    ipc_dir: &Path,
    token: &str,
    handler: Arc<dyn IpcRequestHandler>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<IpcTransportEndpoint> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let pipe_name = windows_pipe_name_for_dir(ipc_dir);
    let initial_server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&pipe_name);

    match initial_server {
        Ok(mut server) => {
            let expected_token: Arc<str> = Arc::from(token);
            let pipe_for_loop = pipe_name.clone();
            runtime.spawn(async move {
                loop {
                    tokio::select! {
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                        }
                        res = server.connect() => {
                            match res {
                                Ok(()) => {
                                    let connected = server;
                                    let tok = Arc::clone(&expected_token);
                                    let h = Arc::clone(&handler);
                                    tokio::spawn(async move {
                                        handle_client_stream(connected, tok, h).await;
                                    });
                                    match ServerOptions::new()
                                        .reject_remote_clients(true)
                                        .create(&pipe_for_loop)
                                    {
                                        Ok(next) => server = next,
                                        Err(err) => {
                                            tracing::warn!(%err, pipe = %pipe_for_loop, "failed to create next Windows Named Pipe instance");
                                            break;
                                        }
                                    }
                                }
                                Err(err) => {
                                    tracing::debug!(%err, "IPC named pipe connect error");
                                    tokio::time::sleep(Duration::from_millis(25)).await;
                                }
                            }
                        }
                    }
                }
            });
            Ok(IpcTransportEndpoint::NamedPipe { pipe_name })
        }
        Err(err) => {
            tracing::debug!(
                %err,
                pipe = %pipe_name,
                "Windows Named Pipe unavailable; falling back to authenticated 127.0.0.1 loopback IPC"
            );
            bind_loopback_listener(runtime, token, handler, shutdown_rx)
        }
    }
}

fn bind_loopback_listener(
    runtime: &TokioHandle,
    token: &str,
    handler: Arc<dyn IpcRequestHandler>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<IpcTransportEndpoint> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    std_listener.set_nonblocking(true)?;
    let addr = std_listener.local_addr()?;
    let listener = TcpListener::from_std(std_listener)?;

    let expected_token: Arc<str> = Arc::from(token);
    runtime.spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _)) => {
                            let _ = stream.set_nodelay(true);
                            let tok = Arc::clone(&expected_token);
                            let h = Arc::clone(&handler);
                            tokio::spawn(async move {
                                handle_client_stream(stream, tok, h).await;
                            });
                        }
                        Err(err) => {
                            tracing::debug!(%err, "IPC loopback listener accept error");
                            tokio::time::sleep(Duration::from_millis(25)).await;
                        }
                    }
                }
            }
        }
    });

    Ok(IpcTransportEndpoint::Loopback { addr })
}

async fn handle_client_stream<S>(
    mut stream: S,
    expected_token: Arc<str>,
    handler: Arc<dyn IpcRequestHandler>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let env_res = tokio::time::timeout(
        CLIENT_IO_TIMEOUT,
        read_json_frame::<_, IpcEnvelope>(&mut stream),
    )
    .await;

    let response = match env_res {
        Ok(Ok(envelope)) => {
            if envelope.version != IPC_PROTOCOL_VERSION {
                tracing::warn!(
                    client_version = envelope.version,
                    expected = IPC_PROTOCOL_VERSION,
                    "rejected IPC client with unsupported protocol version"
                );
                IpcResponse::err(IpcError::invalid_request(format!(
                    "unsupported IPC protocol version {} (expected {IPC_PROTOCOL_VERSION})",
                    envelope.version
                )))
            } else if !constant_time_token_eq(envelope.token.as_bytes(), expected_token.as_bytes())
            {
                tracing::warn!("rejected IPC client with invalid authentication token");
                IpcResponse::err(IpcError::unauthorized("invalid IPC authentication token"))
            } else if matches!(envelope.request, IpcRequest::Ping) {
                IpcResponse::ok(IpcResponseData::Pong {
                    pid: std::process::id(),
                    version: env!("CARGO_PKG_VERSION").to_string(),
                })
            } else {
                handler.handle(envelope.request).await
            }
        }
        Ok(Err(IpcFrameError::Closed)) => return,
        Ok(Err(err)) => {
            tracing::warn!(%err, "rejected malformed IPC frame");
            IpcResponse::err(IpcError::invalid_request(err.to_string()))
        }
        Err(_) => {
            tracing::warn!("timed out reading IPC client request");
            IpcResponse::err(IpcError::invalid_request("timed out reading IPC request"))
        }
    };

    let _ = tokio::time::timeout(CLIENT_IO_TIMEOUT, write_json_frame(&mut stream, &response)).await;
}
