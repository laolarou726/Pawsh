//! Cross-platform `portable-pty`-backed [`SessionTransport`] & [`TransportProvider`] for
//! Docker, Podman, and Kubernetes interactive `exec` and streaming `logs` sessions.

use crate::argv::{ContainerCommandSpec, build_container_command, build_remote_shell_command};
use crate::discovery::detect_binary_on_path;
use crate::model::ContainerTargetSpec;
use crate::plugin::ContainersSharedState;
use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionState, ConnectionTechDetail,
    DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionConnectionInfo, SessionControlEvent, SessionId,
    SessionTarget, SessionTransport, TerminalSize, TransportError, TransportStreams,
    plan_utf8_pty_locale_env,
};
use pawsh_plugin_api::TransportProvider;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
#[cfg(any(target_os = "windows", test))]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use tokio::sync::mpsc;

const PTY_READ_BUF_BYTES: usize = 64 * 1024;
const PTY_READ_SLAB_BYTES: usize = PTY_READ_BUF_BYTES * 4;
const PTY_WRITE_QUEUE_CAPACITY: usize = 256;
const PTY_WRITE_COALESCE_MAX: usize = 64 * 1024;

/// PTY-backed [`SessionTransport`] spawning a direct-argv `docker` / `podman` / `kubectl`
/// subprocess so interactive TUIs, ANSI colors, and terminal resizes work natively.
pub struct ContainerPtyTransport {
    session_id: SessionId,
    target: SessionTarget,
    command: ContainerCommandSpec,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    write_tx: Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl ContainerPtyTransport {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        command: ContainerCommandSpec,
    ) -> Self {
        Self {
            session_id,
            target,
            command,
            master: Mutex::new(None),
            write_tx: Mutex::new(None),
            child: Arc::new(Mutex::new(None)),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the validated direct-argv command specification to be spawned.
    pub fn command_spec(&self) -> &ContainerCommandSpec {
        &self.command
    }

    fn build_pty_command(&self, resolved_program: &Path) -> CommandBuilder {
        build_pty_command_for_program(resolved_program, &self.command.args)
    }
}

fn build_pty_command_for_program(program: &Path, args: &[String]) -> CommandBuilder {
    #[cfg(target_os = "windows")]
    let mut cmd = build_windows_pty_command(program, args);
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd
    };

    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Pawsh");
    cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
    crate::cli_env::apply_pty_env(&mut cmd);
    let locale_plan =
        plan_utf8_pty_locale_env(|key| cmd.get_env(key).and_then(std::ffi::OsStr::to_str));
    for key in locale_plan.remove {
        cmd.env_remove(key);
    }
    for (key, value) in locale_plan.set {
        cmd.env(key, value);
    }
    #[cfg(target_os = "windows")]
    {
        let existing_wslenv = cmd.get_env("WSLENV").and_then(std::ffi::OsStr::to_str);
        let merged_wslenv =
            pawsh_core::merge_wslenv_entries(existing_wslenv, &["LESSCHARSET/u", "COLORTERM/u"]);
        cmd.env("WSLENV", merged_wslenv);
    }
    cmd
}

/// Constructs a Windows `portable-pty` [`CommandBuilder`] from an already-resolved executable path.
///
/// Passing the resolved absolute path (e.g. `...\DockerDesktop\resources\bin\docker.exe`) bypasses
/// `portable-pty`'s `CommandBuilder::search_path`, which checks extensionless paths before
/// `PATHEXT` and otherwise picks Docker Desktop's POSIX WSL2/Git-Bash `docker` wrapper script,
/// causing `CreateProcessW` to fail with `ERROR_BAD_EXE_FORMAT` (`os error 193`). Batch shims
/// (`.cmd`/`.bat`) are routed through `COMSPEC` (`cmd.exe /D /C call`) because `CreateProcessW`
/// cannot spawn batch scripts directly when `lpApplicationName` is specified.
#[cfg(any(target_os = "windows", test))]
fn build_windows_pty_command(program: &Path, args: &[String]) -> CommandBuilder {
    let abs_program = if program.is_relative() {
        std::path::absolute(program).unwrap_or_else(|_| program.to_path_buf())
    } else {
        program.to_path_buf()
    };

    if crate::discovery::is_windows_batch_script(&abs_program) {
        let comspec = std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| detect_binary_on_path("cmd.exe"))
            .unwrap_or_else(|| PathBuf::from("cmd.exe"));
        let mut cmd = CommandBuilder::new(comspec);
        cmd.args(["/D", "/C", "call"]);
        cmd.arg(abs_program);
        cmd.args(args);
        return cmd;
    }

    let mut cmd = CommandBuilder::new(abs_program);
    cmd.args(args);
    cmd
}

#[async_trait]
impl SessionTransport for ContainerPtyTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        initial_size: TerminalSize,
    ) -> Result<TransportStreams, TransportError> {
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "container PTY transport already started".to_string(),
            ));
        }

        crate::cli_env::ensure_local_env_hydrated().await;
        let Some(resolved_program) = detect_binary_on_path(&self.command.program) else {
            self.started.store(false, Ordering::Release);
            return Err(TransportError::ConnectionFailed(format!(
                "container CLI '{}' was not found on PATH; install it or configure its path in Preferences -> Containers",
                self.command.program
            )));
        };

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(to_pty_size(initial_size))
            .map_err(|err| {
                self.started.store(false, Ordering::Release);
                TransportError::Other(format!("failed to open container PTY: {err}"))
            })?;

        let cmd = self.build_pty_command(&resolved_program);
        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            self.started.store(false, Ordering::Release);
            TransportError::ConnectionFailed(format!(
                "failed to spawn '{}': {err}",
                resolved_program.display()
            ))
        })?;
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to clone container PTY reader: {err}"
                )));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to acquire container PTY writer: {err}"
                )));
            }
        };

        let (write_tx, write_rx) = std_mpsc::sync_channel::<Vec<u8>>(PTY_WRITE_QUEUE_CAPACITY);
        let session_id = self.session_id;
        let writer_closed = Arc::clone(&self.closed);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ctr-wr-{session_id}"))
            .spawn(move || {
                run_pty_writer_loop(session_id, writer, write_rx, writer_closed);
            })
        {
            terminate_and_reap(Some(child));
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn container PTY writer thread: {err}"
            )));
        }

        *self.master.lock() = Some(pair.master);
        *self.write_tx.lock() = Some(write_tx);
        *self.child.lock() = Some(child);
        self.closed.store(false, Ordering::Release);

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        tracing::info!(session_id = %self.session_id, "container session started");
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let conn_info = build_container_connection_info(&self.target);
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(self.target.transport_id.clone(), self.session_id),
        ));

        let child_arc = Arc::clone(&self.child);
        let closed_flag = Arc::clone(&self.closed);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ctr-rd-{session_id}"))
            .spawn(move || {
                run_pty_reader_loop(
                    session_id,
                    reader,
                    child_arc,
                    closed_flag,
                    output_tx,
                    control_tx,
                );
            })
        {
            self.closed.store(true, Ordering::Release);
            let child = self.child.lock().take();
            let write_tx = self.write_tx.lock().take();
            let master = self.master.lock().take();
            drop(write_tx);
            terminate_and_reap(child);
            drop(master);
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn container PTY reader thread: {err}"
            )));
        }

        Ok(TransportStreams {
            output_rx,
            control_rx,
        })
    }

    async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
        if data.is_empty() {
            return Ok(());
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = {
            let guard = self.write_tx.lock();
            guard.clone().ok_or(TransportError::Closed)?
        };
        match tx.try_send(data.to_vec()) {
            Ok(()) => Ok(()),
            Err(std_mpsc::TrySendError::Disconnected(_)) => Err(TransportError::Closed),
            Err(std_mpsc::TrySendError::Full(payload)) => tokio::task::spawn_blocking(move || {
                tx.send(payload).map_err(|_| TransportError::Closed)
            })
            .await
            .map_err(|err| TransportError::Other(format!("container PTY write failed: {err}")))?,
        }
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let guard = self.master.lock();
        let Some(master) = guard.as_ref() else {
            return Err(TransportError::Closed);
        };
        master
            .resize(to_pty_size(size))
            .map_err(|err| TransportError::Other(format!("container PTY resize failed: {err}")))
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        let write_tx = self.write_tx.lock().take();
        let child = self.child.lock().take();
        let master = self.master.lock().take();
        tokio::task::spawn_blocking(move || {
            drop(write_tx);
            drop(master);
            terminate_and_reap(child);
        })
        .await
        .map_err(|err| TransportError::Other(format!("container PTY close failed: {err}")))?;
        Ok(())
    }
}

impl Drop for ContainerPtyTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let write_tx = self.write_tx.lock().take();
        let child = self.child.lock().take();
        let master = self.master.lock().take();
        drop(write_tx);
        drop(master);
        terminate_and_reap(child);
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "background PTY writer thread owns moved channel receiver and atomic shutdown flag"
)]
fn run_pty_writer_loop(
    session_id: SessionId,
    mut writer: Box<dyn Write + Send>,
    rx: std_mpsc::Receiver<Vec<u8>>,
    closed_flag: Arc<AtomicBool>,
) {
    let mut batch = Vec::with_capacity(1024);
    while let Ok(first) = rx.recv() {
        batch.clear();
        batch.extend_from_slice(&first);
        while batch.len() < PTY_WRITE_COALESCE_MAX {
            match rx.try_recv() {
                Ok(more) => batch.extend_from_slice(&more),
                Err(_) => break,
            }
        }
        if let Err(err) = writer.write_all(&batch).and_then(|()| writer.flush()) {
            if !closed_flag.load(Ordering::Acquire) {
                tracing::debug!(%session_id, error = %err, "container PTY writer loop exited");
            }
            break;
        }
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "background PTY reader thread owns moved child handle, shutdown flag, and channel senders"
)]
fn run_pty_reader_loop(
    session_id: SessionId,
    mut reader: Box<dyn Read + Send>,
    child_arc: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    closed_flag: Arc<AtomicBool>,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
) {
    let mut slab = BytesMut::with_capacity(PTY_READ_SLAB_BYTES);
    loop {
        if slab.len() < PTY_READ_BUF_BYTES {
            if slab.capacity() < PTY_READ_BUF_BYTES {
                slab = BytesMut::with_capacity(PTY_READ_SLAB_BYTES);
            }
            slab.resize(PTY_READ_BUF_BYTES, 0);
        }
        match reader.read(&mut slab[..PTY_READ_BUF_BYTES]) {
            Ok(0) => break,
            Ok(n) => {
                let chunk = slab.split_to(n).freeze();
                if output_tx.blocking_send(chunk).is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                if !closed_flag.load(Ordering::Acquire) {
                    tracing::debug!(%session_id, error = %err, "container PTY reader loop exited");
                }
                break;
            }
        }
    }

    drop(output_tx);
    drop(reader);

    let maybe_child = child_arc.lock().take();
    let (exit_code, reason) = if let Some(mut child) = maybe_child {
        match child.wait() {
            Ok(status) => {
                let code = if status.signal().is_some() {
                    None
                } else {
                    Some(status.exit_code().cast_signed())
                };
                let reason = if status.success() {
                    None
                } else {
                    Some(status.to_string())
                };
                (code, reason)
            }
            Err(err) => (None, Some(format!("container process wait failed: {err}"))),
        }
    } else {
        (None, Some("session closed".to_string()))
    };

    closed_flag.store(true, Ordering::Release);
    let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Disconnected { reason },
    ));
}

fn terminate_and_reap(child: Option<Box<dyn Child + Send + Sync>>) {
    if let Some(mut child) = child
        && !matches!(child.try_wait(), Ok(Some(_)))
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn to_pty_size(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows.max(1),
        cols: size.cols.max(2),
        pixel_width: size.pixel_width(),
        pixel_height: size.pixel_height(),
    }
}

/// [`TransportProvider`] registered once per supported scheme (`"docker"`, `"podman"`, `"k8s"`).
pub struct ContainerTransportProvider {
    scheme: &'static str,
    shared: Arc<RwLock<ContainersSharedState>>,
}

impl ContainerTransportProvider {
    pub fn new(scheme: &'static str, shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self { scheme, shared }
    }
}

#[async_trait]
impl TransportProvider for ContainerTransportProvider {
    fn scheme(&self) -> &'static str {
        self.scheme
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let spec = ContainerTargetSpec::from_session_target(target)?;
        if spec.scheme() != self.scheme {
            return Err(TransportError::Unsupported(format!(
                "container transport provider '{}' cannot handle scheme '{}'",
                self.scheme,
                spec.scheme()
            )));
        }
        let (config, remote_runner) = {
            let st = self.shared.read();
            (st.config.clone(), st.remote_runner.clone())
        };
        if let Some(host_session_id) = spec.remote_session_id() {
            let runner = remote_runner.ok_or_else(|| {
                TransportError::ConnectionFailed(
                    "remote SSH command runner is not active; enable the SSH plugin to attach to remote containers"
                        .to_string(),
                )
            })?;
            if !runner.supports_session(host_session_id) {
                return Err(TransportError::ConnectionFailed(
                    "parent remote SSH session is no longer connected".to_string(),
                ));
            }
            let remote_cmd = build_remote_shell_command(&spec, &config)?;
            let transport = runner.create_exec_transport(
                session_id,
                host_session_id,
                target.clone(),
                remote_cmd,
                true,
            )?;
            self.shared.write().record_open_spec(session_id, spec);
            return Ok(transport);
        }
        let command = build_container_command(&spec, &config)?;
        self.shared.write().record_open_spec(session_id, spec);
        Ok(Box::new(ContainerPtyTransport::new(
            session_id,
            target.clone(),
            command,
        )))
    }
}

fn build_container_connection_info(target: &SessionTarget) -> SessionConnectionInfo {
    match ContainerTargetSpec::from_session_target(target) {
        Ok(ContainerTargetSpec::Container {
            runtime,
            container_id,
            container_name,
            mode,
            shell,
            ..
        }) => {
            let label = runtime.display_name().to_string();
            let target_name = if container_name.trim().is_empty() {
                container_id
            } else {
                container_name
            };
            let mode_label = match mode {
                crate::model::ContainerSessionMode::Exec => "Exec PTY",
                crate::model::ContainerSessionMode::Logs => "Logs",
            };
            let mut details = vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Runtime, label.clone()),
                ConnectionTechDetail::mono(ConnectionDetailKind::Target, target_name.clone()),
                ConnectionTechDetail::text(ConnectionDetailKind::Transport, "Local Socket"),
            ];
            if let Some(sh) = shell.filter(|s| !s.trim().is_empty()) {
                details.push(ConnectionTechDetail::mono(ConnectionDetailKind::Shell, sh));
            }
            SessionConnectionInfo {
                protocol: label,
                endpoint: target_name,
                security_level: ConnectionSecurityLevel::Local,
                key_exchange: Some("Local Socket".to_string()),
                cipher: Some(mode_label.to_string()),
                mac: None,
                is_aead: false,
                host_key: None,
                warnings: Vec::new(),
                details,
            }
        }
        Ok(ContainerTargetSpec::Kubernetes {
            context,
            namespace,
            pod,
            container,
            mode,
            shell,
            ..
        }) => {
            let mode_label = match mode {
                crate::model::ContainerSessionMode::Exec => "Exec PTY",
                crate::model::ContainerSessionMode::Logs => "Logs",
            };
            let target_name = match container.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(c) => format!("{pod}/{c}"),
                None => pod,
            };
            let mut details = vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Runtime, "Kubernetes"),
                ConnectionTechDetail::mono(ConnectionDetailKind::Target, target_name.clone()),
                ConnectionTechDetail::mono(ConnectionDetailKind::Namespace, namespace),
                ConnectionTechDetail::text(ConnectionDetailKind::Transport, "Kubernetes API TLS"),
            ];
            if let Some(ctx) = context.filter(|s| !s.trim().is_empty()) {
                details.push(ConnectionTechDetail::mono(
                    ConnectionDetailKind::Endpoint,
                    ctx,
                ));
            }
            if let Some(sh) = shell.filter(|s| !s.trim().is_empty()) {
                details.push(ConnectionTechDetail::mono(ConnectionDetailKind::Shell, sh));
            }
            SessionConnectionInfo {
                protocol: "Kubernetes".to_string(),
                endpoint: target_name,
                security_level: ConnectionSecurityLevel::Modern,
                key_exchange: Some("Kube API TLS".to_string()),
                cipher: Some(mode_label.to_string()),
                mac: None,
                is_aead: false,
                host_key: None,
                warnings: Vec::new(),
                details,
            }
        }
        Err(_) => SessionConnectionInfo {
            protocol: target.transport_id.clone(),
            endpoint: target.display_label(),
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some("Local".to_string()),
            cipher: None,
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(
                    ConnectionDetailKind::Protocol,
                    target.transport_id.clone(),
                ),
                ConnectionTechDetail::mono(ConnectionDetailKind::Target, target.display_label()),
            ],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContainerRuntime, ContainerSessionMode};
    use crate::{SCHEME_DOCKER, SCHEME_K8S, SCHEME_PODMAN};

    #[tokio::test]
    async fn provider_builds_transports_rejects_mismatch_and_reports_missing_cli() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        {
            let mut st = shared.write();
            st.config.docker_binary = "pawsh-missing-docker-cli-9999".to_string();
        }
        let docker_provider = ContainerTransportProvider::new(SCHEME_DOCKER, Arc::clone(&shared));
        let k8s_provider = ContainerTransportProvider::new(SCHEME_K8S, Arc::clone(&shared));
        let podman_provider = ContainerTransportProvider::new(SCHEME_PODMAN, Arc::clone(&shared));

        let docker_target = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "web-1".to_string(),
            container_name: "web-1".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        }
        .to_session_target();

        let mut transport = docker_provider
            .create_transport(SessionId::new(), &docker_target)
            .expect("docker transport constructed");
        // Mismatched provider scheme is cleanly rejected
        assert!(
            k8s_provider
                .create_transport(SessionId::new(), &docker_target)
                .is_err()
        );
        assert!(
            podman_provider
                .create_transport(SessionId::new(), &docker_target)
                .is_err()
        );

        // Missing binary surfaces clear ConnectionFailed rather than panicking
        let start_err = transport
            .start(TerminalSize::new(80, 24))
            .await
            .err()
            .expect("missing CLI should fail cleanly");
        assert!(
            start_err
                .to_string()
                .contains("pawsh-missing-docker-cli-9999")
        );
    }

    struct StubRemoteTransport {
        session_id: SessionId,
        target: SessionTarget,
    }

    #[async_trait]
    impl SessionTransport for StubRemoteTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        async fn start(
            &mut self,
            _initial_size: TerminalSize,
        ) -> Result<TransportStreams, TransportError> {
            Err(TransportError::Unsupported("stub".to_string()))
        }

        async fn write(&self, _data: &[u8]) -> Result<(), TransportError> {
            Ok(())
        }

        async fn resize(&self, _size: TerminalSize) -> Result<(), TransportError> {
            Ok(())
        }

        async fn close(&self) -> Result<(), TransportError> {
            Ok(())
        }
    }

    struct RecordingRunner {
        supported: SessionId,
        last_command: Arc<Mutex<Option<(SessionId, String, bool)>>>,
    }

    impl pawsh_plugin_api::RemoteCommandRunner for RecordingRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            session_id == self.supported
        }

        fn exec<'a>(
            &'a self,
            _session_id: SessionId,
            _command: &'a str,
            _timeout: std::time::Duration,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>
        {
            Box::pin(async { Ok(String::new()) })
        }

        fn create_exec_transport(
            &self,
            new_session_id: SessionId,
            host_session_id: SessionId,
            target: SessionTarget,
            command: String,
            allocate_pty: bool,
        ) -> Result<Box<dyn SessionTransport>, TransportError> {
            *self.last_command.lock() = Some((host_session_id, command, allocate_pty));
            Ok(Box::new(StubRemoteTransport {
                session_id: new_session_id,
                target,
            }))
        }
    }

    #[test]
    fn provider_delegates_remote_targets_to_remote_command_runner() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let host_sid = SessionId::new();
        let remote_target = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "web-42".to_string(),
            container_name: "web-42".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: Some(host_sid),
            remote_label: Some("prod-1".to_string()),
        }
        .to_session_target();

        let docker_provider = ContainerTransportProvider::new(SCHEME_DOCKER, Arc::clone(&shared));

        // 1. Missing runner fails cleanly.
        assert!(matches!(
            docker_provider.create_transport(SessionId::new(), &remote_target),
            Err(TransportError::ConnectionFailed(_))
        ));

        // 2. Active runner with wrong/disconnected session fails cleanly.
        let recorded = Arc::new(Mutex::new(None));
        let other_sid = SessionId::new();
        shared.write().remote_runner = Some(Arc::new(RecordingRunner {
            supported: other_sid,
            last_command: Arc::clone(&recorded),
        }));
        assert!(matches!(
            docker_provider.create_transport(SessionId::new(), &remote_target),
            Err(TransportError::ConnectionFailed(_))
        ));

        // 3. Connected parent session delegates with PTY enabled and validated POSIX command.
        shared.write().remote_runner = Some(Arc::new(RecordingRunner {
            supported: host_sid,
            last_command: Arc::clone(&recorded),
        }));
        let new_sid = SessionId::new();
        let tr = docker_provider
            .create_transport(new_sid, &remote_target)
            .expect("remote transport created");
        assert_eq!(tr.session_id(), new_sid);
        let (seen_host, seen_cmd, seen_pty) = recorded.lock().take().expect("command recorded");
        assert_eq!(seen_host, host_sid);
        assert!(seen_pty);
        assert!(seen_cmd.contains("docker exec -it"));
        assert!(seen_cmd.contains("LESSCHARSET=utf-8"));
        assert!(seen_cmd.contains("web-42 /bin/sh"));
    }

    #[test]
    fn windows_pty_command_uses_resolved_exe_and_wraps_batch_scripts() {
        let exe_path = std::env::temp_dir().join("docker.exe");
        let exec_args = vec![
            "exec".to_string(),
            "-it".to_string(),
            "cc5bbbdbbf05".to_string(),
            "/bin/sh".to_string(),
        ];

        let exe_cmd = build_windows_pty_command(&exe_path, &exec_args);
        let exe_argv = exe_cmd.get_argv();
        assert_eq!(exe_argv[0], exe_path.as_os_str());
        assert_eq!(exe_argv[1], "exec");
        assert_eq!(exe_argv[2], "-it");
        assert_eq!(exe_argv[3], "cc5bbbdbbf05");
        assert_eq!(exe_argv[4], "/bin/sh");

        let cmd_path = std::env::temp_dir().join("kubectl.cmd");
        let batch_cmd = build_windows_pty_command(&cmd_path, &exec_args);
        let batch_argv = batch_cmd.get_argv();
        let launcher = batch_argv[0].to_string_lossy().to_ascii_lowercase();
        assert!(
            launcher.ends_with("cmd.exe") || launcher == "cmd.exe",
            "expected cmd.exe launcher for .cmd wrapper, got {launcher}"
        );
        assert_eq!(batch_argv[1], "/D");
        assert_eq!(batch_argv[2], "/C");
        assert_eq!(batch_argv[3], "call");
        assert_eq!(batch_argv[4], cmd_path.as_os_str());
        assert_eq!(batch_argv[5], "exec");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_pty_transport_spawns_batch_wrapper_script() {
        let unique = format!(
            "pawsh-ctr-batch-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("fake-docker.cmd");
        std::fs::write(&script, b"@echo off\r\necho PAWSH_BATCH_OK:%*\r\n")
            .expect("write batch wrapper");

        let spec = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "demo".to_string(),
            container_name: "demo".to_string(),
            mode: ContainerSessionMode::Logs,
            shell: None,
            fallback_shell: None,
            user: None,
            tail_lines: 10,
            follow: false,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let command = ContainerCommandSpec {
            program: script.to_string_lossy().into_owned(),
            args: vec!["logs".to_string(), "demo".to_string()],
            display_command: "fake-docker.cmd logs demo".to_string(),
        };
        let mut transport =
            ContainerPtyTransport::new(SessionId::new(), spec.to_session_target(), command);
        let mut streams = transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("batch wrapper should start via COMSPEC without os error 193");

        let mut collected = String::new();
        let mut answered_dsr = false;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(
                std::time::Duration::from_millis(500),
                streams.output_rx.recv(),
            )
            .await
            {
                Ok(Some(chunk)) => {
                    let text = String::from_utf8_lossy(&chunk);
                    if !answered_dsr && text.contains("\x1b[6n") {
                        answered_dsr = true;
                        let _ = transport.write(b"\x1b[1;1R").await;
                    }
                    collected.push_str(&text);
                    if collected.contains("PAWSH_BATCH_OK:logs demo") {
                        break;
                    }
                }
                Ok(None) => break,
                Err(_) => {}
            }
        }
        let _ = transport.close().await;
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            collected.contains("PAWSH_BATCH_OK:logs demo"),
            "expected batch output in PTY stream, got: {collected:?}"
        );
    }

    #[tokio::test]
    #[ignore = "requires a local running Docker daemon with at least one running container"]
    async fn live_local_docker_exec_and_logs_connect_cleanly() {
        let cfg = crate::model::ContainersPluginConfig::default();
        let snap = crate::discovery::discover_all(&cfg).await;
        assert!(snap.docker_available, "docker CLI must be available");
        assert!(
            snap.docker_error.is_none(),
            "docker discovery error: {:?}",
            snap.docker_error
        );
        let container = snap
            .docker_containers
            .iter()
            .find(|c| c.state.is_running())
            .expect("expected at least one running Docker container");

        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let provider = ContainerTransportProvider::new(SCHEME_DOCKER, shared);

        // 1. Interactive exec session (exact same target built by sidebar / quick-connect)
        let exec_target = container
            .to_target_spec(ContainerSessionMode::Exec, &cfg)
            .to_session_target();
        let mut exec_tr = provider
            .create_transport(SessionId::new(), &exec_target)
            .expect("create exec transport");
        let mut exec_streams = exec_tr
            .start(TerminalSize::new(100, 30))
            .await
            .expect("start docker exec PTY");

        exec_tr
            .resize(TerminalSize::new(120, 40))
            .await
            .expect("resize docker exec PTY");

        let mut output = String::new();
        let mut answered_dsr = false;
        let mut sent_echo = false;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(
                std::time::Duration::from_millis(500),
                exec_streams.output_rx.recv(),
            )
            .await
            {
                Ok(Some(chunk)) => {
                    let text = String::from_utf8_lossy(&chunk);
                    if !answered_dsr && text.contains("\x1b[6n") {
                        answered_dsr = true;
                        let _ = exec_tr.write(b"\x1b[1;1R").await;
                    }
                    output.push_str(&text);
                    if !sent_echo && (answered_dsr || !output.is_empty()) {
                        sent_echo = true;
                        exec_tr
                            .write(b"echo PAWSH_WSL_DOCKER_$((20+22))_OK\r")
                            .await
                            .expect("write echo command");
                    }
                    if output.contains("PAWSH_WSL_DOCKER_42_OK") {
                        break;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    if !sent_echo {
                        sent_echo = true;
                        exec_tr
                            .write(b"echo PAWSH_WSL_DOCKER_$((20+22))_OK\r")
                            .await
                            .expect("write echo command");
                    }
                }
            }
        }
        assert!(
            output.contains("PAWSH_WSL_DOCKER_42_OK"),
            "expected interactive container shell execution output, got: {output:?}"
        );
        exec_tr.write(b"exit\r").await.expect("write exit");
        let _ = exec_tr.close().await;

        // 2. Streaming logs session
        let logs_target = container
            .to_target_spec(ContainerSessionMode::Logs, &cfg)
            .to_session_target();
        let mut logs_tr = provider
            .create_transport(SessionId::new(), &logs_target)
            .expect("create logs transport");
        let _logs_streams = logs_tr
            .start(TerminalSize::new(100, 30))
            .await
            .expect("start docker logs PTY");
        logs_tr.close().await.expect("close docker logs PTY");
    }
}
