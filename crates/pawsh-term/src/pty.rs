//! Cross-platform local PTY transport backed by `portable-pty`, featuring:
//! - `64 KiB` slab-pooled `BytesMut` reader (eliminates per-read heap churn)
//! - Bounded output channel (`DEFAULT_OUTPUT_CHANNEL_CAPACITY` = 64 ≈ 4 MiB OS backpressure)
//! - Dedicated priority `control_rx` channel for lifecycle & exit signals
//! - Single-hop FIFO writer thread coalescing queued keystrokes/writes without `spawn_blocking`.

use std::io::{Read, Write};
#[cfg(not(target_os = "windows"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;

use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, LocalShellConfig, SessionControlEvent,
    SessionId, SessionTarget, SessionTransport, TerminalSize, TransportError, TransportStreams,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc;

/// Read window size per PTY `read()` syscall (64 KiB).
const PTY_READ_BUF_BYTES: usize = 64 * 1024;
/// Slab allocation multiple so small macOS PTY reads reuse one contiguous backing buffer.
const PTY_READ_SLAB_BYTES: usize = PTY_READ_BUF_BYTES * 4;
/// Bounded capacity of the dedicated FIFO PTY writer channel.
const PTY_WRITE_QUEUE_CAPACITY: usize = 256;
/// Maximum coalesced write payload flushed in a single `write_all` call.
const PTY_WRITE_COALESCE_MAX: usize = 64 * 1024;

/// Cross-platform local PTY transport backed by `portable-pty`.
pub struct LocalPtyTransport {
    session_id: SessionId,
    target: SessionTarget,
    config: LocalShellConfig,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    write_tx: Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl LocalPtyTransport {
    /// Creates a new local PTY transport for the given session and shell configuration.
    pub fn new(session_id: SessionId, config: LocalShellConfig) -> Self {
        Self {
            session_id,
            target: SessionTarget::local(&config),
            config,
            master: Mutex::new(None),
            write_tx: Mutex::new(None),
            child: Arc::new(Mutex::new(None)),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Detects the platform's preferred interactive shell executable.
    pub fn default_shell_program() -> String {
        #[cfg(target_os = "windows")]
        {
            for candidate in ["pwsh.exe", "powershell.exe"] {
                if executable_on_path(candidate) {
                    return candidate.to_string();
                }
            }
            if let Ok(comspec) = std::env::var("COMSPEC")
                && !comspec.trim().is_empty()
            {
                return comspec;
            }
            "cmd.exe".to_string()
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Ok(shell) = std::env::var("SHELL") {
                let trimmed = shell.trim();
                if !trimmed.is_empty() && Path::new(trimmed).exists() {
                    return trimmed.to_string();
                }
            }
            for candidate in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
                if Path::new(candidate).exists() {
                    return candidate.to_string();
                }
            }
            "/bin/sh".to_string()
        }
    }

    /// Resolves `(program, args)` from a [`LocalShellConfig`], falling back to the OS default shell.
    pub fn resolve_shell_command(config: &LocalShellConfig) -> (String, Vec<String>) {
        if let Some(program) = config
            .program
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            return (program.to_string(), config.args.clone());
        }

        let program = Self::default_shell_program();
        if !config.args.is_empty() {
            return (program, config.args.clone());
        }

        #[cfg(not(target_os = "windows"))]
        {
            let args = vec!["-l".to_string()];
            (program, args)
        }
        #[cfg(target_os = "windows")]
        {
            (program, Vec::new())
        }
    }

    /// Returns the spawned child process ID, if currently running.
    pub fn child_pid(&self) -> Option<u32> {
        self.child.lock().as_ref().and_then(|c| c.process_id())
    }

    /// Returns `true` if the transport has been closed or the child process has exited.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn build_command(&self) -> (String, CommandBuilder) {
        let (program, args) = Self::resolve_shell_command(&self.config);
        let mut cmd = CommandBuilder::new(&program);
        cmd.args(args);

        if let Some(cwd) = self.config.working_dir.as_ref().filter(|p| p.is_dir()) {
            cmd.cwd(cwd);
        } else if let Some(home) = default_home_dir() {
            cmd.cwd(home);
        }

        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Pawsh");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

        #[cfg(not(target_os = "windows"))]
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }

        for (key, value) in &self.config.env {
            cmd.env(key, value);
        }

        (program, cmd)
    }
}

#[async_trait]
impl SessionTransport for LocalPtyTransport {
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
                "local PTY transport already started".to_string(),
            ));
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(to_pty_size(initial_size))
            .map_err(|err| TransportError::Other(format!("failed to open PTY: {err}")))?;

        let (program, cmd) = self.build_command();
        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            self.started.store(false, Ordering::Release);
            TransportError::Other(format!("failed to spawn local shell '{program}': {err}"))
        })?;

        // Drop the slave handle in the parent immediately so EOF is delivered cleanly on child exit.
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to clone PTY reader: {err}"
                )));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to acquire PTY writer: {err}"
                )));
            }
        };

        // Dedicated single-hop FIFO writer thread coalescing back-to-back writes.
        let (write_tx, write_rx) = std_mpsc::sync_channel::<Vec<u8>>(PTY_WRITE_QUEUE_CAPACITY);
        let session_id = self.session_id;
        let writer_closed = Arc::clone(&self.closed);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-pty-wr-{session_id}"))
            .spawn(move || {
                run_pty_writer_loop(session_id, writer, write_rx, writer_closed);
            })
        {
            terminate_and_reap(Some(child));
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn PTY writer thread: {err}"
            )));
        }

        *self.master.lock() = Some(pair.master);
        *self.write_tx.lock() = Some(write_tx);
        *self.child.lock() = Some(child);
        self.closed.store(false, Ordering::Release);

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));

        let child_arc = Arc::clone(&self.child);
        let closed_flag = Arc::clone(&self.closed);

        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-pty-rd-{session_id}"))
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
                "failed to spawn PTY reader thread: {err}"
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

        // Fast single-hop FIFO enqueue without touching Tokio's blocking pool.
        match tx.try_send(data.to_vec()) {
            Ok(()) => Ok(()),
            Err(std_mpsc::TrySendError::Disconnected(_)) => Err(TransportError::Closed),
            Err(std_mpsc::TrySendError::Full(payload)) => {
                tokio::task::spawn_blocking(move || {
                    tx.send(payload).map_err(|_| TransportError::Closed)
                })
                .await
                .map_err(|err| TransportError::Other(format!("PTY write task failed: {err}")))?
            }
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
            .map_err(|err| TransportError::Other(format!("PTY resize failed: {err}")))
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);

        let write_tx = self.write_tx.lock().take();
        let child = self.child.lock().take();
        let master = self.master.lock().take();

        tokio::task::spawn_blocking(move || {
            // Release writer & master PTY fds FIRST so the kernel delivers SIGHUP and unblocks
            // any pending tty_close/ttydrain in the child process group before reaping.
            drop(write_tx);
            drop(master);
            terminate_and_reap(child);
        })
        .await
        .map_err(|err| TransportError::Other(format!("PTY close task failed: {err}")))?;

        Ok(())
    }
}

impl Drop for LocalPtyTransport {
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

#[allow(clippy::needless_pass_by_value)] // Thread entry point owning writer resources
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
                tracing::debug!(%session_id, error = %err, "PTY writer loop exited on I/O error");
            }
            break;
        }
    }
}

#[allow(clippy::needless_pass_by_value)] // Thread entry point owning reader resources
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
                // Bounded blocking send cleanly propagates OS kernel PTY backpressure.
                if output_tx.blocking_send(chunk).is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                if !closed_flag.load(Ordering::Acquire) {
                    tracing::debug!(%session_id, error = %err, "PTY reader loop exited on I/O error");
                }
                break;
            }
        }
    }

    // Drop output sender and cloned master reader fd BEFORE waiting on child so the kernel
    // can drain/close the PTY slave immediately without deadlocking in tty_close().
    drop(output_tx);
    drop(reader);

    let maybe_child = child_arc.lock().take();
    let (exit_code, reason) = if let Some(mut child) = maybe_child {
        match child.wait() {
            Ok(status) => {
                let code = if status.signal().is_some() {
                    None
                } else {
                    Some(status.exit_code() as i32)
                };
                let reason = if status.success() {
                    None
                } else {
                    Some(status.to_string())
                };
                (code, reason)
            }
            Err(err) => (None, Some(format!("child wait failed: {err}"))),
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
    if let Some(mut child) = child {
        if let Ok(Some(_)) = child.try_wait() {} else {
            let _ = child.kill();
            let _ = child.wait();
        }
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

fn default_home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let var = std::env::var_os("USERPROFILE");
    #[cfg(not(target_os = "windows"))]
    let var = std::env::var_os("HOME");

    var.map(PathBuf::from).filter(|p| p.is_dir())
}

#[cfg(target_os = "windows")]
fn executable_on_path(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(binary).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_os = "windows"))]
    use std::time::Duration;

    #[test]
    fn default_shell_resolution_is_non_empty() {
        let shell = LocalPtyTransport::default_shell_program();
        assert_ne!(shell, "");

        let (prog, args) = LocalPtyTransport::resolve_shell_command(&LocalShellConfig::default());
        assert_eq!(prog, shell);
        #[cfg(not(target_os = "windows"))]
        assert_eq!(args, vec!["-l".to_string()]);
        #[cfg(target_os = "windows")]
        assert_eq!(args, [] as [String; 0]);
    }

    #[test]
    fn custom_shell_command_resolution_preserves_program_and_args() {
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec!["-c".to_string(), "echo hi".to_string()],
            ..Default::default()
        };
        let (prog, args) = LocalPtyTransport::resolve_shell_command(&cfg);
        assert_eq!(prog, "/bin/sh");
        assert_eq!(args, vec!["-c", "echo hi"]);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn local_pty_spawns_command_streams_output_and_exits_cleanly() {
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec![
                "-c".to_string(),
                "printf 'PAWSH_PTY_OK:%s:%s:%s\\n' \"$TERM\" \"$COLORTERM\" \"$TERM_PROGRAM\""
                    .to_string(),
            ],
            ..Default::default()
        };
        let mut transport = LocalPtyTransport::new(SessionId::new(), cfg);
        let mut streams = transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("PTY start should succeed");

        let mut saw_connected = false;
        let mut saw_disconnected = false;
        let mut exit_code = None;
        let mut collected = Vec::new();
        let mut output_done = false;

        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                _ = &mut deadline => panic!("timed out waiting for PTY output; collected={:?}", String::from_utf8_lossy(&collected)),
                maybe_bytes = streams.output_rx.recv(), if !output_done => {
                    match maybe_bytes {
                        Some(bytes) => collected.extend_from_slice(&bytes),
                        None => {
                            output_done = true;
                            if saw_disconnected {
                                break;
                            }
                        }
                    }
                }
                maybe_ctrl = streams.control_rx.recv() => {
                    match maybe_ctrl {
                        Some(SessionControlEvent::StateChanged(ConnectionState::Connected)) => {
                            saw_connected = true;
                        }
                        Some(SessionControlEvent::Exited { code }) => {
                            exit_code = code;
                        }
                        Some(SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })) => {
                            saw_disconnected = true;
                            if output_done {
                                break;
                            }
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
            }
        }

        let output = String::from_utf8_lossy(&collected);
        assert!(saw_connected, "expected Connected event");
        assert!(saw_disconnected, "expected Disconnected event");
        assert_eq!(exit_code, Some(0));
        assert!(
            output.contains("PAWSH_PTY_OK:xterm-256color:truecolor:Pawsh"),
            "unexpected PTY output: {output:?}"
        );

        transport
            .close()
            .await
            .expect("close after natural exit should succeed");
        assert!(transport.is_closed());
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn local_pty_interactive_write_resize_and_force_close() {
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: Vec::new(),
            ..Default::default()
        };
        let mut transport = LocalPtyTransport::new(SessionId::new(), cfg);
        let mut streams = transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("interactive /bin/sh should start");

        transport
            .resize(TerminalSize::new(100, 30))
            .await
            .expect("live PTY resize should succeed");

        transport
            .write(b"echo PAWSH_INTERACTIVE_OK\n")
            .await
            .expect("PTY write should succeed");

        let mut collected = Vec::new();
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                _ = &mut deadline => panic!("timed out waiting for interactive PTY echo; got={:?}", String::from_utf8_lossy(&collected)),
                maybe_bytes = streams.output_rx.recv() => {
                    match maybe_bytes {
                        Some(bytes) => {
                            collected.extend_from_slice(&bytes);
                            if String::from_utf8_lossy(&collected).contains("PAWSH_INTERACTIVE_OK") {
                                break;
                            }
                        }
                        None => panic!("PTY stream closed prematurely"),
                    }
                }
            }
        }

        tokio::time::timeout(Duration::from_secs(3), transport.close())
            .await
            .expect("close must not hang on active shell")
            .expect("close should succeed");

        assert!(transport.is_closed());
        assert!(matches!(
            transport.write(b"after close\n").await,
            Err(TransportError::Closed)
        ));
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn local_pty_honors_cwd_custom_env_nonzero_exit_and_engine_e2e() {
        use crate::TerminalEngine;
        use pawsh_core::{CellFlags, ColorSpec};
        use std::collections::BTreeMap;

        let tmp_dir = std::env::temp_dir()
            .canonicalize()
            .expect("canonical temp_dir");
        let mut env = BTreeMap::new();
        env.insert("PAWSH_TEST_VAR".to_string(), "hello_env".to_string());

        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec![
                "-c".to_string(),
                "printf '\\033]0;e2e-title\\007\\033[32m%s:%s\\033[0m\\r\\n' \"$(pwd -P)\" \"$PAWSH_TEST_VAR\"; exit 7"
                    .to_string(),
            ],
            working_dir: Some(tmp_dir.clone()),
            env,
        };
        let mut transport = LocalPtyTransport::new(SessionId::new(), cfg);

        assert!(matches!(
            transport.write(b"x").await,
            Err(TransportError::Closed)
        ));
        assert!(matches!(
            transport.resize(TerminalSize::new(80, 24)).await,
            Err(TransportError::Closed)
        ));

        let mut streams = transport
            .start(TerminalSize::new(120, 24))
            .await
            .expect("PTY start should succeed");

        assert!(transport.start(TerminalSize::new(80, 24)).await.is_err());

        let mut engine = TerminalEngine::with_default_scrollback(TerminalSize::new(120, 24));
        let mut exit_code = None;
        let mut output_done = false;
        let mut saw_disconnected = false;

        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                _ = &mut deadline => panic!("timed out waiting for e2e PTY exit"),
                ev = streams.output_rx.recv(), if !output_done => {
                    match ev {
                        Some(bytes) => engine.process_bytes(&bytes),
                        None => {
                            output_done = true;
                            if saw_disconnected {
                                break;
                            }
                        }
                    }
                }
                ctrl = streams.control_rx.recv() => {
                    match ctrl {
                        Some(SessionControlEvent::Exited { code }) => exit_code = code,
                        Some(SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })) => {
                            saw_disconnected = true;
                            if output_done {
                                break;
                            }
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
            }
        }

        assert_eq!(exit_code, Some(7));
        assert_eq!(engine.title(), Some("e2e-title"));

        let snap = engine.snapshot();
        let row0: String = snap
            .row_cells(0)
            .iter()
            .filter(|c| !c.flags.contains(CellFlags::WIDE_CHAR_SPACER))
            .map(|c| c.ch)
            .collect::<String>()
            .trim_end()
            .to_string();
        let expected = format!("{}:hello_env", tmp_dir.display());
        assert_eq!(row0, expected);
        assert_eq!(
            snap.unpacked_cell_at(0, 0).unwrap().fg,
            ColorSpec::Indexed(2)
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn local_pty_force_closes_sighup_ignoring_child_cleanly() {
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec![
                "-c".to_string(),
                "trap '' HUP; echo READY; sleep 30".to_string(),
            ],
            ..Default::default()
        };
        let mut transport = LocalPtyTransport::new(SessionId::new(), cfg);
        let mut streams = transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("PTY start should succeed");

        let mut buf = Vec::new();
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => panic!("timed out waiting for READY"),
                ev = streams.output_rx.recv() => {
                    if let Some(bytes) = ev {
                        buf.extend_from_slice(&bytes);
                        if String::from_utf8_lossy(&buf).contains("READY") {
                            break;
                        }
                    }
                }
            }
        }

        tokio::time::timeout(Duration::from_secs(3), transport.close())
            .await
            .expect("close must not hang even when child ignores SIGHUP")
            .expect("close should succeed");
        assert!(transport.is_closed());
    }
}
