//! Cross-platform local PTY transport backed by `portable-pty`, featuring:
//! - `64 KiB` slab-pooled `BytesMut` reader (eliminates per-read heap churn)
//! - Bounded output channel (`DEFAULT_OUTPUT_CHANNEL_CAPACITY` = 64 ≈ 4 MiB OS backpressure)
//! - Dedicated priority `control_rx` channel for lifecycle & exit signals
//! - Single-hop FIFO writer thread coalescing queued keystrokes/writes without `spawn_blocking`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, OnceLock};

use crate::shell_integration::{
    PAWSH_DISABLE_SHELL_INTEGRATION_ENV, PAWSH_SHELL_INTEGRATION_ENV, default_runtime_base_dir,
    ensure_bundle_materialized, plan_shell_injection,
};
use crate::terminfo::compose_terminfo_dirs;
use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionState, ConnectionTechDetail,
    DEFAULT_OUTPUT_CHANNEL_CAPACITY, LOCAL_TRANSPORT_ID, LocalShellConfig, SessionConnectionInfo,
    SessionControlEvent, SessionId, SessionTarget, SessionTransport, TerminalSize, TransportError,
    TransportStreams, plan_utf8_pty_locale_env,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use tokio::sync::mpsc;

/// Read window size per PTY `read()` syscall (64 KiB).
const PTY_READ_BUF_BYTES: usize = 64 * 1024;
/// Slab allocation multiple so small macOS PTY reads reuse one contiguous backing buffer.
const PTY_READ_SLAB_BYTES: usize = PTY_READ_BUF_BYTES * 4;
/// Bounded capacity of the dedicated FIFO PTY writer channel.
const PTY_WRITE_QUEUE_CAPACITY: usize = 256;
/// Maximum coalesced write payload flushed in a single `write_all` call.
const PTY_WRITE_COALESCE_MAX: usize = 64 * 1024;
/// Inline capacity for small interactive writes (keystrokes, CSI/OSC replies) so
/// `LocalPtyTransport::write` avoids per-keystroke heap allocations.
const PTY_INLINE_WRITE_CAP: usize = 64;

enum PtyWriteChunk {
    Inline {
        len: u8,
        buf: [u8; PTY_INLINE_WRITE_CAP],
    },
    Heap(Vec<u8>),
}

impl PtyWriteChunk {
    #[inline]
    fn from_slice(data: &[u8]) -> Self {
        if data.len() <= PTY_INLINE_WRITE_CAP {
            let mut buf = [0u8; PTY_INLINE_WRITE_CAP];
            buf[..data.len()].copy_from_slice(data);
            Self::Inline {
                len: u8::try_from(data.len()).unwrap_or(u8::MAX),
                buf,
            }
        } else {
            Self::Heap(data.to_vec())
        }
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Inline { len, buf } => &buf[..usize::from(*len)],
            Self::Heap(v) => v.as_slice(),
        }
    }
}

/// Process-wide map of live local PTY session IDs to their spawned shell PIDs,
/// enabling single-snapshot batched foreground-process polling on Windows.
fn local_pty_pid_registry() -> &'static RwLock<FxHashMap<SessionId, u32>> {
    static REGISTRY: OnceLock<RwLock<FxHashMap<SessionId, u32>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(FxHashMap::default()))
}

fn register_local_pty_pid(session_id: SessionId, pid: u32) {
    if pid != 0 {
        local_pty_pid_registry().write().insert(session_id, pid);
    }
}

fn unregister_local_pty_pid(session_id: SessionId) {
    local_pty_pid_registry().write().remove(&session_id);
}

/// Looks up the active spawned shell PIDs for a batch of local PTY sessions under a single read lock.
#[cfg(target_os = "windows")]
pub(crate) fn lookup_local_pty_pids(session_ids: &[SessionId]) -> Vec<Option<u32>> {
    let guard = local_pty_pid_registry().read();
    session_ids
        .iter()
        .map(|sid| guard.get(sid).copied())
        .collect()
}

/// Cross-platform local PTY transport backed by `portable-pty`.
pub struct LocalPtyTransport {
    session_id: SessionId,
    target: SessionTarget,
    config: LocalShellConfig,
    resolved_program: String,
    default_term: String,
    terminfo_dir: Option<PathBuf>,
    shell_integration_auto: bool,
    shell_integration_runtime_dir: Option<PathBuf>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    write_tx: Mutex<Option<std_mpsc::SyncSender<PtyWriteChunk>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl LocalPtyTransport {
    /// Creates a new local PTY transport for the given session and shell configuration.
    pub fn new(session_id: SessionId, config: LocalShellConfig) -> Self {
        Self::new_with_shell_integration(session_id, config, false)
    }

    /// Creates a new local PTY transport with explicit control over automatic zero-rc-edit
    /// shell-integration injection (`terminal.shell_integration = "auto"`).
    pub fn new_with_shell_integration(
        session_id: SessionId,
        config: LocalShellConfig,
        shell_integration_auto: bool,
    ) -> Self {
        let (resolved_program, _) = Self::resolve_shell_command(&config);
        Self {
            session_id,
            target: SessionTarget::local(&config),
            config,
            resolved_program,
            default_term: "xterm-256color".to_string(),
            terminfo_dir: None,
            shell_integration_auto,
            shell_integration_runtime_dir: None,
            master: Mutex::new(None),
            write_tx: Mutex::new(None),
            child: Arc::new(Mutex::new(None)),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Sets the default `TERM` advertised at PTY spawn (overridden if `config.env` sets `TERM`).
    pub fn with_default_term(mut self, term: impl Into<String>) -> Self {
        let raw = term.into();
        let trimmed = raw.trim();
        if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_graphic()) {
            self.default_term = trimmed.to_string();
        }
        self
    }

    /// Prepends `dir` to `TERMINFO_DIRS` at PTY spawn so `TERM=pawsh` resolves cleanly.
    pub fn with_terminfo_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.terminfo_dir = Some(dir.into());
        self
    }

    /// Overrides the runtime/cache directory used to materialize embedded shell-integration
    /// script bundles (primarily for isolated tests).
    #[must_use]
    pub fn with_shell_integration_runtime_dir(mut self, dir: PathBuf) -> Self {
        self.shell_integration_runtime_dir = Some(dir);
        self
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
        let (program, mut args) = Self::resolve_shell_command(&self.config);
        let explicit_cwd = self
            .config
            .working_dir
            .as_deref()
            .and_then(prepare_pty_working_dir);

        if explicit_cwd.is_some() && is_wsl_program(&program) {
            args = strip_wsl_default_home_cd_args(args);
        }

        // Plan automatic zero-rc-edit shell integration injection BEFORE constructing
        // `CommandBuilder` so shell argv (e.g. bash `--rcfile`, pwsh `-NoExit -Command`)
        // can be transformed cleanly without touching user rc files.
        let injection_plan = if self.shell_integration_auto {
            let base_dir = self
                .shell_integration_runtime_dir
                .clone()
                .unwrap_or_else(default_runtime_base_dir);
            match ensure_bundle_materialized(&base_dir) {
                Ok(bundle) => {
                    let env_zdotdir = self
                        .config
                        .env
                        .get("ZDOTDIR")
                        .cloned()
                        .or_else(|| std::env::var("ZDOTDIR").ok());
                    let env_xdg_data_dirs = self
                        .config
                        .env
                        .get("XDG_DATA_DIRS")
                        .cloned()
                        .or_else(|| std::env::var("XDG_DATA_DIRS").ok());
                    let env_disable = self
                        .config
                        .env
                        .get(PAWSH_DISABLE_SHELL_INTEGRATION_ENV)
                        .cloned();
                    // Only respect an explicit `PAWSH_SHELL_INTEGRATION` inside `self.config.env`;
                    // ignore any stale value inherited from a parent Pawsh terminal process.
                    let env_guard = self.config.env.get(PAWSH_SHELL_INTEGRATION_ENV).cloned();

                    plan_shell_injection(&program, &args, &bundle, |key| match key {
                        "ZDOTDIR" => env_zdotdir.as_deref(),
                        "XDG_DATA_DIRS" => env_xdg_data_dirs.as_deref(),
                        k if k == PAWSH_DISABLE_SHELL_INTEGRATION_ENV => env_disable.as_deref(),
                        k if k == PAWSH_SHELL_INTEGRATION_ENV => env_guard.as_deref(),
                        _ => None,
                    })
                }
                Err(err) => {
                    tracing::warn!(
                        session_id = %self.session_id,
                        dir = %base_dir.display(),
                        %err,
                        "failed to materialize Pawsh shell integration bundle; spawning shell without injection"
                    );
                    None
                }
            }
        } else {
            None
        };

        if let Some(ref plan) = injection_plan {
            args.clone_from(&plan.args);
        }

        let mut cmd = CommandBuilder::new(&program);
        cmd.args(&args);

        if let Some(ref cwd) = explicit_cwd {
            cmd.cwd(cwd);
        } else if let Some(home) = default_home_dir() {
            cmd.cwd(home);
        }

        cmd.env("TERM", &self.default_term);
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Pawsh");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        if let Some(ref ti_dir) = self.terminfo_dir {
            let existing = cmd
                .get_env("TERMINFO_DIRS")
                .and_then(std::ffi::OsStr::to_str);
            let composed = compose_terminfo_dirs(ti_dir, existing);
            cmd.env("TERMINFO_DIRS", composed);
        }

        // Ensure a valid UTF-8 locale and pager charset across Windows, macOS, and Linux so
        // editors (`vim`, `nano`, `emacs`) and pagers (`less`, `git diff`, `git log`) render
        // non-English characters directly instead of escaping them as `<E6><B7><BB>` / `<4e2d>`.
        let locale_plan =
            plan_utf8_pty_locale_env(|key| cmd.get_env(key).and_then(std::ffi::OsStr::to_str));
        for key in locale_plan.remove {
            cmd.env_remove(key);
        }
        for (key, value) in locale_plan.set {
            cmd.env(key, value);
        }

        // On Windows, `wsl.exe` only propagates Windows env vars listed in `WSLENV`.
        // Forward `LESSCHARSET/u` and `COLORTERM/u` into WSL so `git diff` / `git log` / `less`
        // inside WSL distros with POSIX/C locale render UTF-8 cleanly.
        #[cfg(target_os = "windows")]
        {
            let existing_wslenv = cmd.get_env("WSLENV").and_then(std::ffi::OsStr::to_str);
            let merged_wslenv = pawsh_core::merge_wslenv_entries(
                existing_wslenv,
                &["LESSCHARSET/u", "COLORTERM/u"],
            );
            cmd.env("WSLENV", merged_wslenv);

            if let Some(ref cwd) = explicit_cwd {
                // Git Bash / MSYS2 `/etc/profile` runs `cd "$HOME"` for login shells unless
                // `CHERE_INVOKING=1` is present in the environment.
                if is_windows_msys_posix_shell(&program) {
                    cmd.env("CHERE_INVOKING", "1");
                }
                // Visual Studio `VsDevCmd.bat` changes directory to `%USERPROFILE%\source\repos`
                // unless `VSCMD_START_DIR` pins the requested working directory.
                if is_vs_dev_cmd(&program, &args) {
                    cmd.env("VSCMD_START_DIR", cwd);
                }
            }
        }

        if self.shell_integration_auto {
            // Prevent a child Pawsh session launched from inside a Pawsh terminal from
            // inheriting a stale `PAWSH_SHELL_INTEGRATION=1` guard.
            cmd.env_remove(PAWSH_SHELL_INTEGRATION_ENV);
        }
        cmd.env_remove(PAWSH_DISABLE_SHELL_INTEGRATION_ENV);

        for (key, value) in &self.config.env {
            if key == PAWSH_DISABLE_SHELL_INTEGRATION_ENV {
                continue;
            }
            cmd.env(key, value);
        }

        if let Some(plan) = injection_plan {
            for key in plan.env_remove {
                cmd.env_remove(&key);
            }
            for (key, value) in plan.env_set {
                cmd.env(key, value);
            }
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
            .map_err(|err| {
                tracing::error!(
                    session_id = %self.session_id,
                    cols = initial_size.cols,
                    rows = initial_size.rows,
                    %err,
                    "failed to open local PTY"
                );
                TransportError::Other(format!("failed to open PTY: {err}"))
            })?;

        let (program, cmd) = self.build_command();
        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            self.started.store(false, Ordering::Release);
            tracing::error!(
                session_id = %self.session_id,
                program = %program,
                %err,
                "failed to spawn local shell"
            );
            TransportError::Other(format!("failed to spawn local shell '{program}': {err}"))
        })?;

        // Drop the slave handle in the parent immediately so EOF is delivered cleanly on child exit.
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                tracing::error!(
                    session_id = %self.session_id,
                    program = %program,
                    %err,
                    "failed to clone PTY reader"
                );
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
                tracing::error!(
                    session_id = %self.session_id,
                    program = %program,
                    %err,
                    "failed to acquire PTY writer"
                );
                return Err(TransportError::Other(format!(
                    "failed to acquire PTY writer: {err}"
                )));
            }
        };

        // Dedicated single-hop FIFO writer thread coalescing back-to-back writes.
        let (write_tx, write_rx) =
            std_mpsc::sync_channel::<PtyWriteChunk>(PTY_WRITE_QUEUE_CAPACITY);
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
            tracing::error!(
                session_id = %self.session_id,
                program = %program,
                %err,
                "failed to spawn PTY writer thread"
            );
            return Err(TransportError::Other(format!(
                "failed to spawn PTY writer thread: {err}"
            )));
        }

        let child_pid = child.process_id();
        *self.master.lock() = Some(pair.master);
        *self.write_tx.lock() = Some(write_tx);
        *self.child.lock() = Some(child);
        self.closed.store(false, Ordering::Release);
        if let Some(pid) = child_pid {
            register_local_pty_pid(self.session_id, pid);
        }

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let shell_basename = Path::new(&program)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&program)
            .to_string();
        let conn_info = SessionConnectionInfo {
            protocol: "Local".to_string(),
            endpoint: shell_basename,
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some("Local PTY".to_string()),
            cipher: Some(self.default_term.clone()),
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::text(ConnectionDetailKind::Protocol, "Local PTY"),
                ConnectionTechDetail::mono(ConnectionDetailKind::Shell, program.clone()),
                ConnectionTechDetail::mono(ConnectionDetailKind::Term, self.default_term.clone()),
                ConnectionTechDetail::mono(ConnectionDetailKind::Encoding, "UTF-8"),
            ],
        };
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(LOCAL_TRANSPORT_ID, self.session_id),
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
            unregister_local_pty_pid(self.session_id);
            let child = self.child.lock().take();
            let write_tx = self.write_tx.lock().take();
            let master = self.master.lock().take();
            drop(write_tx);
            terminate_and_reap(child);
            drop(master);
            self.started.store(false, Ordering::Release);
            tracing::error!(
                session_id = %self.session_id,
                program = %program,
                %err,
                "failed to spawn PTY reader thread"
            );
            return Err(TransportError::Other(format!(
                "failed to spawn PTY reader thread: {err}"
            )));
        }

        tracing::info!(
            session_id = %self.session_id,
            program = %program,
            pid = ?child_pid,
            cols = initial_size.cols,
            rows = initial_size.rows,
            "local PTY shell started"
        );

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

        // Fast single-hop FIFO enqueue without touching Tokio's blocking pool, without cloning
        // `SyncSender` on the common non-full path, and without heap allocation for small (<= 64 B)
        // interactive writes.
        let chunk = PtyWriteChunk::from_slice(data);
        let (tx, payload) = {
            let guard = self.write_tx.lock();
            let Some(tx) = guard.as_ref() else {
                return Err(TransportError::Closed);
            };
            match tx.try_send(chunk) {
                Ok(()) => return Ok(()),
                Err(std_mpsc::TrySendError::Disconnected(_)) => return Err(TransportError::Closed),
                Err(std_mpsc::TrySendError::Full(payload)) => (tx.clone(), payload),
            }
        };

        tokio::task::spawn_blocking(move || tx.send(payload).map_err(|_| TransportError::Closed))
            .await
            .map_err(|err| TransportError::Other(format!("PTY write task failed: {err}")))?
    }

    fn try_write_fast(&self, data: &[u8]) -> Option<Result<(), TransportError>> {
        if data.is_empty() {
            return Some(Ok(()));
        }
        if self.closed.load(Ordering::Acquire) {
            return Some(Err(TransportError::Closed));
        }

        let guard = self.write_tx.try_lock()?;
        let Some(tx) = guard.as_ref() else {
            return Some(Err(TransportError::Closed));
        };

        let chunk = PtyWriteChunk::from_slice(data);
        match tx.try_send(chunk) {
            Ok(()) => Some(Ok(())),
            Err(std_mpsc::TrySendError::Disconnected(_)) => Some(Err(TransportError::Closed)),
            Err(std_mpsc::TrySendError::Full(_)) => None,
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
        master.resize(to_pty_size(size)).map_err(|err| {
            tracing::warn!(
                session_id = %self.session_id,
                cols = size.cols,
                rows = size.rows,
                %err,
                "PTY resize failed"
            );
            TransportError::Other(format!("PTY resize failed: {err}"))
        })
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        unregister_local_pty_pid(self.session_id);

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

    fn foreground_process_name(&self) -> Option<String> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }

        #[cfg(target_os = "windows")]
        {
            let shell_pid = self.child_pid()?;
            windows_foreground_child_name(shell_pid)
        }

        #[cfg(target_os = "linux")]
        {
            let shell_pid = self.child_pid()?;
            let fg_pgid = {
                let guard = self.master.lock();
                guard.as_ref()?.process_group_leader()?
            };
            let Ok(fg_pid) = u32::try_from(fg_pgid) else {
                return None;
            };
            if fg_pid == 0 || fg_pid == shell_pid {
                return None;
            }
            linux_process_display_name(fg_pid)
        }

        #[cfg(target_os = "macos")]
        {
            let shell_pid = self.child_pid()?;
            let fg_pgid = {
                let guard = self.master.lock();
                guard.as_ref()?.process_group_leader()?
            };
            if fg_pgid <= 0 || fg_pgid.cast_unsigned() == shell_pid {
                return None;
            }
            macos_process_display_name(fg_pgid)
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            None
        }
    }

    fn working_directory(&self) -> Option<String> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }

        #[cfg(target_os = "linux")]
        {
            let shell_pid = self.child_pid()?;
            linux_process_cwd(shell_pid)
        }

        #[cfg(target_os = "macos")]
        {
            let shell_pid = self.child_pid()?;
            i32::try_from(shell_pid).ok().and_then(macos_process_cwd)
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            // Safe non-blocking fallback on Windows/other platforms: rely on OSC 7 / OSC 9;9 /
            // prompt-derived CWD hints rather than unsafe cross-process PEB memory reads.
            None
        }
    }

    fn resolved_shell_program(&self) -> Option<String> {
        (!self.resolved_program.is_empty()).then(|| self.resolved_program.clone())
    }
}

impl Drop for LocalPtyTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        unregister_local_pty_pid(self.session_id);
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
    reason = "thread entry point takes ownership of moved writer resources"
)]
fn run_pty_writer_loop(
    session_id: SessionId,
    mut writer: Box<dyn Write + Send>,
    rx: std_mpsc::Receiver<PtyWriteChunk>,
    closed_flag: Arc<AtomicBool>,
) {
    let mut batch = Vec::with_capacity(1024);

    while let Ok(first) = rx.recv() {
        let payload: &[u8] = match rx.try_recv() {
            Ok(second) => {
                batch.clear();
                batch.extend_from_slice(first.as_slice());
                batch.extend_from_slice(second.as_slice());
                while batch.len() < PTY_WRITE_COALESCE_MAX {
                    match rx.try_recv() {
                        Ok(more) => batch.extend_from_slice(more.as_slice()),
                        Err(_) => break,
                    }
                }
                &batch
            }
            Err(_) => first.as_slice(),
        };

        if let Err(err) = writer.write_all(payload).and_then(|()| writer.flush()) {
            if !closed_flag.load(Ordering::Acquire) {
                tracing::warn!(%session_id, error = %err, "PTY writer loop exited on I/O error");
            }
            break;
        }
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "thread entry point takes ownership of moved reader resources"
)]
fn run_pty_reader_loop(
    session_id: SessionId,
    mut reader: Box<dyn Read + Send>,
    child_arc: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    closed_flag: Arc<AtomicBool>,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
) {
    // Persistent L1/L2-hot read buffer initialized once: avoids per-read 64 KiB `memset`
    // zero-fills and lets `BytesMut::reserve` reclaim the 256 KiB slab in place when
    // downstream consumers keep up.
    let mut read_buf = vec![0u8; PTY_READ_BUF_BYTES].into_boxed_slice();
    let mut slab = BytesMut::with_capacity(PTY_READ_SLAB_BYTES);

    loop {
        match reader.read(&mut read_buf) {
            Ok(0) => break,
            Ok(n) => {
                if slab.capacity() < n {
                    slab.reserve(PTY_READ_SLAB_BYTES.max(n));
                }
                slab.extend_from_slice(&read_buf[..n]);
                let chunk = slab.split().freeze();
                // Bounded blocking send cleanly propagates OS kernel PTY backpressure.
                if output_tx.blocking_send(chunk).is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                if !closed_flag.load(Ordering::Acquire) {
                    tracing::warn!(%session_id, error = %err, "PTY reader loop exited on I/O error");
                }
                break;
            }
        }
    }

    // Drop output sender and cloned master reader fd BEFORE waiting on child so the kernel
    // can drain/close the PTY slave immediately without deadlocking in tty_close().
    drop(output_tx);
    drop(reader);
    unregister_local_pty_pid(session_id);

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
            Err(err) => (None, Some(format!("child wait failed: {err}"))),
        }
    } else {
        (None, Some("session closed".to_string()))
    };

    closed_flag.store(true, Ordering::Release);
    if exit_code.is_some_and(|c| c != 0)
        || reason
            .as_deref()
            .is_some_and(|r| r.starts_with("child wait failed:"))
    {
        tracing::warn!(%session_id, exit_code = ?exit_code, reason = ?reason, "local PTY process exited abnormally");
    } else {
        tracing::info!(%session_id, exit_code = ?exit_code, reason = ?reason, "local PTY process exited");
    }
    let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Disconnected { reason },
    ));
}

fn terminate_and_reap(child: Option<Box<dyn Child + Send + Sync>>) {
    if let Some(mut child) = child {
        if let Ok(Some(_)) = child.try_wait() {
        } else {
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

/// Strips Windows extended-length verbatim path prefixes (`\\?\` / `\\?\UNC\`) that break
/// `cmd.exe` (falls back to `C:\Windows`), PowerShell PSDrive resolution, `wsl.exe`, and MSYS2,
/// and normalizes bare Windows drive specifiers (`E:`) to drive roots (`E:\`).
#[cfg(any(target_os = "windows", test))]
fn strip_windows_verbatim_prefix(raw: &str) -> String {
    let stripped = if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    };

    let bytes = stripped.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        format!(r"{stripped}\")
    } else {
        stripped
    }
}

/// Prepares a shell `working_dir` for `portable-pty` / `CreateProcessW`, stripping Windows
/// verbatim prefixes (`\\?\`) whenever the clean Win32 path is an accessible directory.
fn prepare_pty_working_dir(raw: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(raw_str) = raw.to_str() {
            let clean = PathBuf::from(strip_windows_verbatim_prefix(raw_str));
            if clean.is_dir() {
                return Some(clean);
            }
        }
        raw.is_dir().then(|| raw.to_path_buf())
    }
    #[cfg(not(target_os = "windows"))]
    {
        raw.is_dir().then(|| raw.to_path_buf())
    }
}

fn shell_exe_basename_lower(program: &str) -> String {
    program
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase()
}

fn is_wsl_program(program: &str) -> bool {
    matches!(
        shell_exe_basename_lower(program).as_str(),
        "wsl" | "wsl.exe"
    )
}

/// Strips default home-directory `--cd ~` / `--cd=~` arguments from `wsl.exe` invocations when
/// an explicit `working_dir` is provided so WSL opens in the requested folder.
fn strip_wsl_default_home_cd_args(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        if arg.eq_ignore_ascii_case("--cd") {
            if iter.peek().is_some_and(|next| next.trim() == "~") {
                let _ = iter.next();
                continue;
            }
            out.push(arg);
            continue;
        }
        if let Some((flag, val)) = arg.split_once('=')
            && flag.eq_ignore_ascii_case("--cd")
            && val.trim() == "~"
        {
            continue;
        }
        out.push(arg);
    }
    out
}

#[cfg(target_os = "windows")]
fn is_windows_msys_posix_shell(program: &str) -> bool {
    matches!(
        shell_exe_basename_lower(program).as_str(),
        "bash"
            | "bash.exe"
            | "sh"
            | "sh.exe"
            | "zsh"
            | "zsh.exe"
            | "fish"
            | "fish.exe"
            | "dash"
            | "dash.exe"
            | "ash"
            | "ash.exe"
            | "ksh"
            | "ksh.exe"
            | "mksh"
            | "mksh.exe"
            | "mintty"
            | "mintty.exe"
    )
}

#[cfg(target_os = "windows")]
fn is_vs_dev_cmd(program: &str, args: &[String]) -> bool {
    if !matches!(
        shell_exe_basename_lower(program).as_str(),
        "cmd" | "cmd.exe"
    ) {
        return false;
    }
    args.iter().any(|arg| {
        let lower = arg.to_ascii_lowercase();
        lower.contains("vsdevcmd.bat") || lower.contains("launchdevcmd.bat")
    })
}

#[cfg(target_os = "windows")]
fn executable_on_path(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(binary).is_file())
}

/// Normalizes a raw OS process path or executable image name for display in tab titles.
///
/// Strips directory prefixes, leading Unix login-shell `-`, and common Windows executable
/// extensions (`.exe`, `.cmd`, `.bat`, `.com`).
#[cfg_attr(
    not(any(target_os = "windows", target_os = "linux", target_os = "macos", test)),
    allow(dead_code, reason = "helper used on Windows, Linux, macOS, and tests")
)]
fn normalize_process_display_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches('-');
    if base.is_empty() {
        return None;
    }
    let lower = base.to_ascii_lowercase();
    let stripped = [".exe", ".cmd", ".bat", ".com"]
        .iter()
        .find_map(|ext| {
            lower
                .ends_with(ext)
                .then(|| &base[..base.len() - ext.len()])
        })
        .unwrap_or(base)
        .trim();
    (!stripped.is_empty()).then(|| stripped.to_string())
}

/// Returns `true` for OS/ConPTY infrastructure helpers that should never be reported as a
/// user's running command in a local PTY process tree.
#[cfg_attr(
    not(any(target_os = "windows", test)),
    allow(dead_code, reason = "Windows ConPTY helper process filter")
)]
fn is_ignored_helper_process(exe_name: &str) -> bool {
    let Some(norm) = normalize_process_display_name(exe_name) else {
        return true;
    };
    matches!(
        norm.to_ascii_lowercase().as_str(),
        "conhost" | "openconsole" | "werfault" | "csrss" | "dllhost" | "fontdrvhost"
    )
}

/// Walks the process tree rooted at `shell_pid` (cycle-safe BFS) and returns the normalized
/// display name of the deepest non-helper descendant process (breaking ties by highest PID).
///
/// Returns `None` when the shell has no active user child processes (idle at prompt).
#[cfg(test)]
fn select_foreground_descendant_name(
    shell_pid: u32,
    processes: &[(u32, u32, String)],
) -> Option<String> {
    use std::collections::{HashMap, HashSet, VecDeque};

    if shell_pid == 0 {
        return None;
    }

    let mut children_by_parent: HashMap<u32, Vec<(u32, &str)>> = HashMap::new();
    for (pid, ppid, name) in processes {
        if *pid == 0 || *pid == *ppid {
            continue;
        }
        children_by_parent
            .entry(*ppid)
            .or_default()
            .push((*pid, name.as_str()));
    }

    let mut visited: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<(u32, usize)> = VecDeque::new();
    visited.insert(shell_pid);
    queue.push_back((shell_pid, 0));

    let mut best: Option<(usize, u32, String)> = None;

    while let Some((parent_pid, depth)) = queue.pop_front() {
        let Some(children) = children_by_parent.get(&parent_pid) else {
            continue;
        };
        let next_depth = depth + 1;
        for &(child_pid, exe_name) in children {
            if !visited.insert(child_pid) {
                continue;
            }
            queue.push_back((child_pid, next_depth));

            if is_ignored_helper_process(exe_name) {
                continue;
            }
            let Some(display) = normalize_process_display_name(exe_name) else {
                continue;
            };
            let is_better = match &best {
                None => true,
                Some((best_depth, best_pid, _)) => {
                    next_depth > *best_depth || (next_depth == *best_depth && child_pid > *best_pid)
                }
            };
            if is_better {
                best = Some((next_depth, child_pid, display));
            }
        }
    }

    best.map(|(_, _, name)| name)
}

/// Compact raw process entry `(pid, ppid, utf16_offset, utf16_len)` indexing into a shared
/// UTF-16 pool so Windows process tree walks decode `String`s ONLY for actual descendants
/// of tracked shells (0–2 decodes per idle tab instead of ~300 per tab).
#[cfg_attr(
    not(any(target_os = "windows", test)),
    allow(dead_code, reason = "Windows Toolhelp32 compact process entry")
)]
#[derive(Clone, Copy, Debug)]
struct CompactWinProcess {
    pid: u32,
    ppid: u32,
    name_offset: u32,
    name_len: u16,
}

#[cfg_attr(
    not(any(target_os = "windows", test)),
    allow(dead_code, reason = "Windows batched UTF-16 process tree walk")
)]
fn select_foreground_descendants_utf16(
    shell_pids: &[u32],
    entries: &[CompactWinProcess],
    utf16_pool: &[u16],
) -> Vec<Option<String>> {
    use std::collections::VecDeque;

    if shell_pids.is_empty() {
        return Vec::new();
    }

    let mut children_by_parent: FxHashMap<u32, Vec<usize>> =
        FxHashMap::with_capacity_and_hasher(entries.len() / 2 + 8, FxBuildHasher);
    for (idx, proc_entry) in entries.iter().enumerate() {
        if proc_entry.pid == 0 || proc_entry.pid == proc_entry.ppid {
            continue;
        }
        children_by_parent
            .entry(proc_entry.ppid)
            .or_default()
            .push(idx);
    }

    let mut visited: FxHashSet<u32> = FxHashSet::default();
    let mut queue: VecDeque<(u32, usize)> = VecDeque::new();
    let mut results = Vec::with_capacity(shell_pids.len());

    for &shell_pid in shell_pids {
        if shell_pid == 0 || !children_by_parent.contains_key(&shell_pid) {
            results.push(None);
            continue;
        }

        visited.clear();
        queue.clear();
        visited.insert(shell_pid);
        queue.push_back((shell_pid, 0));

        let mut best: Option<(usize, u32, String)> = None;

        while let Some((parent_pid, depth)) = queue.pop_front() {
            let Some(children) = children_by_parent.get(&parent_pid) else {
                continue;
            };
            let next_depth = depth + 1;
            for &entry_idx in children {
                let child = entries[entry_idx];
                if !visited.insert(child.pid) {
                    continue;
                }
                queue.push_back((child.pid, next_depth));

                let start = child.name_offset as usize;
                let end = start.saturating_add(usize::from(child.name_len));
                let Some(raw_u16) = utf16_pool.get(start..end) else {
                    continue;
                };
                let exe_name = String::from_utf16_lossy(raw_u16);
                if is_ignored_helper_process(&exe_name) {
                    continue;
                }
                let Some(display) = normalize_process_display_name(&exe_name) else {
                    continue;
                };
                let is_better = match &best {
                    None => true,
                    Some((best_depth, best_pid, _)) => {
                        next_depth > *best_depth
                            || (next_depth == *best_depth && child.pid > *best_pid)
                    }
                };
                if is_better {
                    best = Some((next_depth, child.pid, display));
                }
            }
        }

        results.push(best.map(|(_, _, name)| name));
    }

    results
}

/// Batched multi-PID foreground-process lookup.
///
/// On Windows, takes a single `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)` across all
/// `shell_pids` and decodes UTF-16 image names only for actual descendants of those shells.
/// On non-Windows platforms (where foreground groups are read O(1) per PTY via `tcgetpgrp`),
/// returns `vec![None; shell_pids.len()]`; prefer [`crate::poll_foreground_process_names`]
/// for cross-platform worker polling.
pub fn foreground_process_names_for_pids(shell_pids: &[u32]) -> Vec<Option<String>> {
    #[cfg(target_os = "windows")]
    {
        windows_foreground_child_names_batch(shell_pids)
    }
    #[cfg(not(target_os = "windows"))]
    {
        vec![None; shell_pids.len()]
    }
}

/// Parses a NUL-delimited Linux `/proc/{pid}/cmdline` payload into a compact display command.
#[cfg_attr(
    not(any(target_os = "linux", test)),
    allow(dead_code, reason = "Linux /proc cmdline parser")
)]
fn format_unix_cmdline(raw: &[u8]) -> Option<String> {
    const MAX_CMDLINE_BYTES: usize = 128;

    let mut parts = raw
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice));

    let first = parts.next()?;
    let mut out = normalize_process_display_name(&first)?;
    for arg in parts {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if out.len().saturating_add(1 + trimmed.len()) > MAX_CMDLINE_BYTES {
            let remaining = MAX_CMDLINE_BYTES.saturating_sub(out.len() + 1);
            if remaining > 0 {
                out.push(' ');
                let prefix: String = trimmed.chars().take(remaining).collect();
                out.push_str(&prefix);
            }
            break;
        }
        out.push(' ');
        out.push_str(trimmed);
    }
    Some(out)
}

#[cfg(target_os = "windows")]
fn windows_foreground_child_name(shell_pid: u32) -> Option<String> {
    if shell_pid == 0 {
        return None;
    }
    windows_foreground_child_names_batch(&[shell_pid])
        .into_iter()
        .next()
        .flatten()
}

#[cfg(target_os = "windows")]
fn windows_foreground_child_names_batch(shell_pids: &[u32]) -> Vec<Option<String>> {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
        fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    struct SnapshotGuard(Handle);
    impl Drop for SnapshotGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid non-null, non-INVALID_HANDLE_VALUE snapshot handle
            // obtained from `CreateToolhelp32Snapshot` and closed exactly once on drop.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    if shell_pids.is_empty() || shell_pids.iter().all(|&pid| pid == 0) {
        return vec![None; shell_pids.len()];
    }

    // SAFETY: Standard Win32 Toolhelp32 snapshot of process entries with valid flags.
    let raw_handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw_handle.is_null() || raw_handle == INVALID_HANDLE_VALUE {
        return vec![None; shell_pids.len()];
    }
    let snapshot = SnapshotGuard(raw_handle);

    let mut entry = ProcessEntry32W {
        dw_size: u32::try_from(size_of::<ProcessEntry32W>()).unwrap_or(u32::MAX),
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0u16; 260],
    };

    let mut entries: Vec<CompactWinProcess> = Vec::with_capacity(256);
    let mut utf16_pool: Vec<u16> = Vec::with_capacity(4096);
    // SAFETY: `snapshot.0` is valid and `entry.dw_size` is initialized to `size_of::<ProcessEntry32W>()`.
    let mut ok = unsafe { Process32FirstW(snapshot.0, &raw mut entry) };
    while ok != 0 {
        let nul_pos = entry
            .sz_exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.sz_exe_file.len());
        let Ok(name_offset) = u32::try_from(utf16_pool.len()) else {
            break;
        };
        utf16_pool.extend_from_slice(&entry.sz_exe_file[..nul_pos]);
        entries.push(CompactWinProcess {
            pid: entry.th32_process_id,
            ppid: entry.th32_parent_process_id,
            name_offset,
            name_len: u16::try_from(nul_pos).unwrap_or(u16::MAX),
        });
        // SAFETY: `snapshot.0` is valid and `entry` remains properly sized.
        ok = unsafe { Process32NextW(snapshot.0, &raw mut entry) };
    }

    select_foreground_descendants_utf16(shell_pids, &entries, &utf16_pool)
}

#[cfg(target_os = "linux")]
fn linux_process_display_name(pid: u32) -> Option<String> {
    if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline"))
        && let Some(parsed) = format_unix_cmdline(&cmdline)
    {
        return Some(parsed);
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    normalize_process_display_name(&comm)
}

#[cfg(target_os = "linux")]
fn linux_process_cwd(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(target_os = "macos")]
fn macos_process_display_name(pid: i32) -> Option<String> {
    use std::ffi::c_void;

    #[link(name = "System")]
    unsafe extern "C" {
        fn proc_name(pid: i32, buffer: *mut c_void, buffersize: u32) -> i32;
    }

    let mut buf = [0u8; 256];
    let buf_len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    // SAFETY: `buf` is a writable stack buffer of length 256 bytes passed to libSystem `proc_name`.
    let written = unsafe { proc_name(pid, buf.as_mut_ptr().cast::<c_void>(), buf_len) };
    if written <= 0 {
        return None;
    }
    let end = usize::try_from(written).unwrap_or(0).min(buf.len());
    let nul_pos = buf[..end].iter().position(|&b| b == 0).unwrap_or(end);
    let raw = String::from_utf8_lossy(&buf[..nul_pos]);
    normalize_process_display_name(&raw)
}

#[cfg(target_os = "macos")]
fn macos_process_cwd(pid: i32) -> Option<String> {
    use std::ffi::c_void;

    const PROC_PIDVNODEPATHINFO: i32 = 9;
    const MAXPATHLEN: usize = 1024;

    #[repr(C)]
    #[allow(
        clippy::struct_field_names,
        reason = "field names match macOS XNU sys/proc_info.h struct vinfo_stat ABI (`vst_*`)"
    )]
    struct VinfoStat {
        vst_dev: u32,
        vst_mode: u16,
        vst_nlink: u16,
        vst_ino: u64,
        vst_uid: u32,
        vst_gid: u32,
        vst_atime: i64,
        vst_atimensec: i64,
        vst_mtime: i64,
        vst_mtimensec: i64,
        vst_ctime: i64,
        vst_ctimensec: i64,
        vst_birthtime: i64,
        vst_birthtimensec: i64,
        vst_size: i64,
        vst_blocks: i64,
        vst_blksize: i32,
        vst_flags: u32,
        vst_gen: u32,
        vst_rdev: u32,
        vst_qspare: [i64; 2],
    }

    #[repr(C)]
    #[allow(
        clippy::struct_field_names,
        reason = "field names match macOS XNU sys/proc_info.h struct vnode_info ABI (`vi_*`)"
    )]
    struct VnodeInfo {
        vi_stat: VinfoStat,
        vi_type: i32,
        vi_pad: i32,
        vi_fsid: [i32; 2],
    }

    #[repr(C)]
    struct VnodeInfoPath {
        vip_vi: VnodeInfo,
        vip_path: [u8; MAXPATHLEN],
    }

    #[repr(C)]
    struct ProcVnodePathInfo {
        pvi_cdir: VnodeInfoPath,
        pvi_rdir: VnodeInfoPath,
    }

    // Compile-time ABI verification against macOS XNU `sys/proc_info.h` (`sizeof(struct proc_vnodepathinfo)`).
    const _: () = assert!(size_of::<ProcVnodePathInfo>() == 2352);

    #[link(name = "System")]
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buffer: *mut c_void,
            buffersize: i32,
        ) -> i32;
    }

    if pid <= 0 {
        return None;
    }

    let mut info = std::mem::MaybeUninit::<ProcVnodePathInfo>::zeroed();
    let expected = i32::try_from(size_of::<ProcVnodePathInfo>()).unwrap_or(i32::MAX);
    // SAFETY: `info` is a zero-initialized writable buffer matching Apple's `proc_vnodepathinfo` ABI.
    let written = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast::<c_void>(),
            expected,
        )
    };
    if written < expected {
        return None;
    }
    // SAFETY: `proc_pidinfo` populated the full `ProcVnodePathInfo` struct.
    let info = unsafe { info.assume_init() };
    let raw_path = &info.pvi_cdir.vip_path;
    let nul_pos = raw_path
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_path.len());
    if nul_pos == 0 {
        return None;
    }
    let path = String::from_utf8_lossy(&raw_path[..nul_pos]).into_owned();
    (!path.is_empty()).then_some(path)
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

    #[test]
    fn normalize_process_display_name_strips_paths_login_dash_and_windows_exts() {
        assert_eq!(
            normalize_process_display_name("C:\\Program Files\\Git\\usr\\bin\\ssh.EXE"),
            Some("ssh".to_string())
        );
        assert_eq!(
            normalize_process_display_name("/usr/local/bin/cargo"),
            Some("cargo".to_string())
        );
        assert_eq!(
            normalize_process_display_name("-zsh"),
            Some("zsh".to_string())
        );
        assert_eq!(
            normalize_process_display_name("npm.cmd"),
            Some("npm".to_string())
        );
        assert_eq!(normalize_process_display_name("   \0 "), None);
    }

    #[test]
    fn select_foreground_descendant_handles_idle_helpers_nesting_and_cycles() {
        // Idle shell with only ConPTY helpers returns None.
        let idle = vec![
            (100, 1, "pwsh.exe".to_string()),
            (101, 100, "conhost.exe".to_string()),
            (102, 100, "OpenConsole.exe".to_string()),
            (103, 100, "WerFault.exe".to_string()),
        ];
        assert_eq!(select_foreground_descendant_name(100, &idle), None);

        // Nested child picks deepest non-helper descendant; ties pick highest PID.
        let nested = vec![
            (100, 1, "pwsh.exe".to_string()),
            (101, 100, "conhost.exe".to_string()),
            (200, 100, "cargo.exe".to_string()),
            (201, 200, "rustc.exe".to_string()),
            (205, 200, "link.exe".to_string()),
        ];
        assert_eq!(
            select_foreground_descendant_name(100, &nested),
            Some("link".to_string())
        );

        // Cycle in parent table never loops infinitely.
        let cyclic = vec![
            (100, 300, "pwsh.exe".to_string()),
            (200, 100, "python.exe".to_string()),
            (300, 200, "node.exe".to_string()),
        ];
        assert_eq!(
            select_foreground_descendant_name(100, &cyclic),
            Some("node".to_string())
        );
    }

    #[test]
    fn select_foreground_descendants_utf16_batches_multiple_shells_and_skips_helpers() {
        let raw = [
            (100u32, 1u32, "pwsh.exe"),
            (101, 100, "conhost.exe"),
            (200, 100, "cargo.exe"),
            (201, 200, "rustc.exe"),
            (205, 200, "link.exe"),
            (300, 1, "pwsh.exe"),
            (301, 300, "OpenConsole.exe"),
            (400, 402, "cmd.exe"),
            (401, 400, "python.exe"),
            (402, 401, "pytest.exe"),
            (999, 1, "unrelated_app.exe"),
        ];
        let mut pool: Vec<u16> = Vec::new();
        let mut entries: Vec<CompactWinProcess> = Vec::new();
        for (pid, ppid, name) in raw {
            let off = u32::try_from(pool.len()).expect("test UTF-16 pool fits in u32");
            let u16s: Vec<u16> = name.encode_utf16().collect();
            pool.extend_from_slice(&u16s);
            entries.push(CompactWinProcess {
                pid,
                ppid,
                name_offset: off,
                name_len: u16::try_from(u16s.len()).expect("test process name fits in u16"),
            });
        }

        let out = select_foreground_descendants_utf16(&[100, 300, 400, 0, 777], &entries, &pool);
        assert_eq!(
            out,
            vec![
                Some("link".to_string()),
                None,
                Some("pytest".to_string()),
                None,
                None,
            ]
        );
    }

    #[test]
    fn pty_write_chunk_handles_inline_and_heap_payloads() {
        let small = b"\x1b[A";
        let chunk_small = PtyWriteChunk::from_slice(small);
        assert!(matches!(chunk_small, PtyWriteChunk::Inline { .. }));
        assert_eq!(chunk_small.as_slice(), small);

        let exact = [b'x'; PTY_INLINE_WRITE_CAP];
        let chunk_exact = PtyWriteChunk::from_slice(&exact);
        assert!(matches!(chunk_exact, PtyWriteChunk::Inline { .. }));
        assert_eq!(chunk_exact.as_slice(), &exact);

        let large = vec![b'y'; PTY_INLINE_WRITE_CAP + 17];
        let chunk_large = PtyWriteChunk::from_slice(&large);
        assert!(matches!(chunk_large, PtyWriteChunk::Heap(_)));
        assert_eq!(chunk_large.as_slice(), large.as_slice());
    }

    #[test]
    fn format_unix_cmdline_normalizes_argv0_and_joins_args() {
        assert_eq!(
            format_unix_cmdline(b"/usr/bin/cargo\0test\0--workspace\0"),
            Some("cargo test --workspace".to_string())
        );
        assert_eq!(
            format_unix_cmdline(b"/usr/bin/vim\0"),
            Some("vim".to_string())
        );
        assert_eq!(format_unix_cmdline(b"\0\0"), None);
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
                () = &mut deadline => panic!("timed out waiting for PTY output; collected={:?}", String::from_utf8_lossy(&collected)),
                maybe_bytes = streams.output_rx.recv(), if !output_done => {
                    if let Some(bytes) = maybe_bytes {
                        collected.extend_from_slice(&bytes);
                    } else {
                        output_done = true;
                        if saw_disconnected {
                            break;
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
                () = &mut deadline => panic!("timed out waiting for interactive PTY echo; got={:?}", String::from_utf8_lossy(&collected)),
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

        assert!(matches!(
            transport.start(TerminalSize::new(80, 24)).await,
            Err(TransportError::Other(_))
        ));

        let mut engine = TerminalEngine::with_default_scrollback(TerminalSize::new(120, 24));
        let mut exit_code = None;
        let mut output_done = false;
        let mut saw_disconnected = false;

        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for e2e PTY exit"),
                ev = streams.output_rx.recv(), if !output_done => {
                    if let Some(bytes) = ev {
                        engine.process_bytes(&bytes);
                    } else {
                        output_done = true;
                        if saw_disconnected {
                            break;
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
                () = &mut deadline => panic!("timed out waiting for READY"),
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

    #[test]
    fn build_command_injects_utf8_locale_and_lesscharset_and_honors_overrides() {
        let default_transport =
            LocalPtyTransport::new(SessionId::new(), LocalShellConfig::default());
        let (_, cmd) = default_transport.build_command();
        let lang = cmd
            .get_env("LANG")
            .and_then(std::ffi::OsStr::to_str)
            .expect("LANG must be set for UTF-8 editors/pagers");
        assert!(
            pawsh_core::is_valid_utf8_locale(lang),
            "expected valid UTF-8 LANG, got {lang:?}"
        );
        let lesscharset = cmd
            .get_env("LESSCHARSET")
            .and_then(std::ffi::OsStr::to_str)
            .expect("LESSCHARSET must be set for git log / less");
        assert_ne!(lesscharset.trim(), "");
        #[cfg(target_os = "windows")]
        {
            let wslenv = cmd
                .get_env("WSLENV")
                .and_then(std::ffi::OsStr::to_str)
                .expect("WSLENV must forward LESSCHARSET/u into WSL on Windows");
            assert!(
                wslenv
                    .split(':')
                    .any(|e| e.eq_ignore_ascii_case("LESSCHARSET/u")),
                "expected LESSCHARSET/u in WSLENV, got {wslenv:?}"
            );
        }

        // Explicit `LocalShellConfig.env` overrides always win over defaults.
        let mut custom_env = std::collections::BTreeMap::new();
        custom_env.insert("LANG".to_string(), "zh_CN.UTF-8".to_string());
        custom_env.insert("LESSCHARSET".to_string(), "latin1".to_string());
        let custom_transport = LocalPtyTransport::new(
            SessionId::new(),
            LocalShellConfig {
                env: custom_env,
                ..LocalShellConfig::default()
            },
        );
        let (_, custom_cmd) = custom_transport.build_command();
        assert_eq!(
            custom_cmd.get_env("LANG").and_then(std::ffi::OsStr::to_str),
            Some("zh_CN.UTF-8")
        );
        assert_eq!(
            custom_cmd
                .get_env("LESSCHARSET")
                .and_then(std::ffi::OsStr::to_str),
            Some("latin1")
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_conpty_vim_and_less_render_utf8_without_escaping() {
        use crate::TerminalEngine;
        use pawsh_core::CellFlags;
        use std::path::Path;
        use std::time::Duration;

        async fn run_conpty_until<F: Fn(&str) -> bool>(cfg: LocalShellConfig, ready: F) -> String {
            let mut transport = LocalPtyTransport::new(SessionId::new(), cfg);
            let mut streams = transport
                .start(TerminalSize::new(100, 24))
                .await
                .expect("ConPTY process should start");
            let mut engine = TerminalEngine::with_default_scrollback(TerminalSize::new(100, 24));
            let mut raw_collected = Vec::new();
            let mut snapshot_text = String::new();

            let deadline = tokio::time::sleep(Duration::from_secs(10));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    () = &mut deadline => panic!(
                        "timed out waiting for ConPTY output; snapshot={snapshot_text:?} raw={:?}",
                        String::from_utf8_lossy(&raw_collected)
                    ),
                    maybe_bytes = streams.output_rx.recv() => {
                        let Some(bytes) = maybe_bytes else {
                            break;
                        };
                        raw_collected.extend_from_slice(&bytes);
                        engine.process_bytes(&bytes);
                        // Answer ConPTY's initial DSR (`\x1b[6n`) / DA queries just like SessionWorker.
                        for reply in engine.take_pty_writes() {
                            let _ = transport.write(&reply).await;
                        }
                        let snap = engine.snapshot();
                        snapshot_text.clear();
                        for r in 0..snap.size.rows as usize {
                            let line: String = snap
                                .row_cells(r)
                                .iter()
                                .filter(|c| !c.flags.contains(CellFlags::WIDE_CHAR_SPACER))
                                .map(|c| c.ch)
                                .collect();
                            snapshot_text.push_str(line.trim_end());
                            snapshot_text.push('\n');
                        }
                        if ready(&snapshot_text) {
                            break;
                        }
                    }
                }
            }

            let _ = transport.close().await;
            snapshot_text
        }

        // 1. Verify live ConPTY shell receives UTF-8 `LANG` and `LESSCHARSET`.
        let out = run_conpty_until(
            LocalShellConfig {
                program: Some("cmd.exe".to_string()),
                args: vec![
                    "/C".to_string(),
                    "echo PAWSH_LOCALE:%LANG%:%LESSCHARSET%".to_string(),
                ],
                ..Default::default()
            },
            |text| text.contains("PAWSH_LOCALE:"),
        )
        .await;
        assert!(
            out.contains("UTF-8") || out.contains("utf8") || out.contains("utf-8"),
            "expected UTF-8 locale in ConPTY output, got: {out:?}"
        );
        assert!(
            out.contains("utf-8"),
            "expected LESSCHARSET=utf-8 in ConPTY output, got: {out:?}"
        );

        // 2. When Git for Windows `vim.exe` is installed, verify Vim opens in UTF-8 mode
        //    (`encoding=utf-8`) instead of `latin1` inside Pawsh's ConPTY.
        let git_vim = Path::new(r"C:\Program Files\Git\usr\bin\vim.exe");
        if git_vim.is_file() {
            let vim_out = run_conpty_until(
                LocalShellConfig {
                    program: Some(git_vim.to_string_lossy().into_owned()),
                    args: vec![
                        "--clean".to_string(),
                        "-Nu".to_string(),
                        "NONE".to_string(),
                        "-es".to_string(),
                        "-c".to_string(),
                        "redir => out | silent set encoding? | redir END | put =out | %print | q!"
                            .to_string(),
                    ],
                    ..Default::default()
                },
                |text| text.contains("encoding="),
            )
            .await;
            assert!(
                vim_out.contains("encoding=utf-8"),
                "expected Vim to initialize encoding=utf-8 in Pawsh ConPTY, got: {vim_out:?}"
            );
        }

        // 3. When Git for Windows `less.exe` is installed, verify `less` renders UTF-8 CJK
        //    characters directly in ConPTY instead of escaping them as `<E4><B8><AD>`.
        let git_less = Path::new(r"C:\Program Files\Git\usr\bin\less.exe");
        if git_less.is_file() {
            let tmp_path = std::env::temp_dir()
                .join(format!("pawsh_utf8_less_test_{}.txt", std::process::id()));
            std::fs::write(&tmp_path, "中文测试 UTF8_OK\n").expect("write temp utf8 file");
            let less_out = run_conpty_until(
                LocalShellConfig {
                    program: Some(git_less.to_string_lossy().into_owned()),
                    args: vec!["-FX".to_string(), tmp_path.to_string_lossy().into_owned()],
                    ..Default::default()
                },
                |text| text.contains("UTF8_OK"),
            )
            .await;
            let _ = std::fs::remove_file(&tmp_path);
            assert!(
                less_out.contains("中文测试") && !less_out.contains("<E4>"),
                "expected less to render UTF-8 Chinese characters without <E4> escaping, got: {less_out:?}"
            );
        }

        // 4. When Git for Windows `git.exe` is installed, verify `git log` and `git diff`
        //    (invoking Git's default `less` pager inside ConPTY) render CJK text directly
        //    instead of escaping bytes as `<E6><B7><BB>`.
        let git_exe = Path::new(r"C:\Program Files\Git\cmd\git.exe");
        if git_exe.is_file() {
            let repo_dir = std::env::temp_dir()
                .join(format!("pawsh_utf8_git_diff_test_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&repo_dir);
            std::fs::create_dir_all(&repo_dir).expect("create temp git repo dir");

            let run_git = |args: &[&str]| {
                let status = std::process::Command::new(git_exe)
                    .current_dir(&repo_dir)
                    .args(args)
                    .status()
                    .expect("spawn git helper");
                assert!(status.success(), "git {args:?} failed: {status}");
            };
            run_git(&["init", "-q"]);
            run_git(&["config", "user.name", "Pawsh Test"]);
            run_git(&["config", "user.email", "test@pawsh.dev"]);
            std::fs::write(repo_dir.join("demo.txt"), "line1\n").expect("write initial demo.txt");
            run_git(&["add", "demo.txt"]);
            run_git(&["commit", "-q", "-m", "fix(login): wegame添加好友测试"]);
            std::fs::write(
                repo_dir.join("demo.txt"),
                "line1\n中文差异展示 UTF8_DIFF_OK\n",
            )
            .expect("update demo.txt");

            let mut clear_pager_env = std::collections::BTreeMap::new();
            clear_pager_env.insert("GIT_PAGER".to_string(), "less -FRX".to_string());
            clear_pager_env.insert("PAGER".to_string(), "less -FRX".to_string());

            let log_out = run_conpty_until(
                LocalShellConfig {
                    program: Some(git_exe.to_string_lossy().into_owned()),
                    args: vec![
                        "-p".to_string(),
                        "log".to_string(),
                        "-n".to_string(),
                        "1".to_string(),
                    ],
                    working_dir: Some(repo_dir.clone()),
                    env: clear_pager_env.clone(),
                },
                |text| text.contains("wegame"),
            )
            .await;
            assert!(
                log_out.contains("添加好友测试") && !log_out.contains("<E6>"),
                "expected git log pager to render UTF-8 Chinese characters without <E6> escaping, got: {log_out:?}"
            );

            let diff_out = run_conpty_until(
                LocalShellConfig {
                    program: Some(git_exe.to_string_lossy().into_owned()),
                    args: vec!["-p".to_string(), "diff".to_string()],
                    working_dir: Some(repo_dir.clone()),
                    env: clear_pager_env,
                },
                |text| text.contains("UTF8_DIFF_OK"),
            )
            .await;
            let _ = std::fs::remove_dir_all(&repo_dir);
            assert!(
                diff_out.contains("中文差异展示") && !diff_out.contains("<E4>"),
                "expected git diff pager to render UTF-8 Chinese characters without <E4> escaping, got: {diff_out:?}"
            );
        }
    }

    #[test]
    fn local_pty_transport_exposes_resolved_shell_program_and_cwd_contract() {
        let (default_prog, _) =
            LocalPtyTransport::resolve_shell_command(&LocalShellConfig::default());
        assert!(
            !default_prog.is_empty(),
            "default shell resolution should produce a non-empty program"
        );

        let default_transport =
            LocalPtyTransport::new(SessionId::new(), LocalShellConfig::default());
        assert_eq!(
            default_transport.resolved_shell_program().as_deref(),
            Some(default_prog.as_str())
        );

        #[cfg(target_os = "windows")]
        let cfg = LocalShellConfig {
            program: Some("cmd.exe".to_string()),
            args: vec!["/C".to_string(), "echo ok".to_string()],
            ..Default::default()
        };
        #[cfg(not(target_os = "windows"))]
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec!["-c".to_string(), "echo ok".to_string()],
            ..Default::default()
        };

        let transport = LocalPtyTransport::new(SessionId::new(), cfg);
        let resolved = transport
            .resolved_shell_program()
            .expect("resolved_shell_program must be populated");
        #[cfg(target_os = "windows")]
        assert!(
            resolved.to_ascii_lowercase().ends_with("cmd.exe"),
            "expected cmd.exe resolved program, got {resolved:?}"
        );
        #[cfg(not(target_os = "windows"))]
        assert!(
            resolved.ends_with("sh"),
            "expected sh resolved program, got {resolved:?}"
        );
        // Before `connect()`, no shell child PID exists so OS CWD safely returns None.
        assert!(transport.working_directory().is_none());
    }

    #[test]
    fn pty_cwd_helpers_strip_windows_verbatim_wsl_home_cd_and_configure_shells() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\E:\GitHub\Pawsh"),
            r"E:\GitHub\Pawsh"
        );
        assert_eq!(strip_windows_verbatim_prefix(r"\\?\C:\"), r"C:\");
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\repo"),
            r"\\server\share\repo"
        );
        assert_eq!(strip_windows_verbatim_prefix("E:"), r"E:\");

        assert_eq!(
            strip_wsl_default_home_cd_args(vec![
                "-d".into(),
                "Ubuntu".into(),
                "--cd".into(),
                "~".into(),
            ]),
            vec!["-d".to_string(), "Ubuntu".to_string()]
        );
        assert_eq!(
            strip_wsl_default_home_cd_args(vec!["-d".into(), "Ubuntu".into(), "--cd=~".into()]),
            vec!["-d".to_string(), "Ubuntu".to_string()]
        );
        // Preserve explicit non-home `--cd` when not overridden via `apply_cwd_to_local_target`.
        assert_eq!(
            strip_wsl_default_home_cd_args(vec![
                "-d".into(),
                "Ubuntu".into(),
                "--cd".into(),
                "/opt/app".into(),
            ]),
            vec![
                "-d".to_string(),
                "Ubuntu".to_string(),
                "--cd".to_string(),
                "/opt/app".to_string(),
            ]
        );

        let wsl_transport = LocalPtyTransport::new(
            SessionId::new(),
            LocalShellConfig {
                program: Some("wsl.exe".to_string()),
                args: vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "~".to_string(),
                ],
                working_dir: Some(std::env::temp_dir()),
                env: std::collections::BTreeMap::new(),
            },
        );
        let (_, wsl_cmd) = wsl_transport.build_command();
        let argv: Vec<String> = wsl_cmd
            .get_argv()
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv, vec!["wsl.exe", "-d", "Ubuntu"]);

        #[cfg(target_os = "windows")]
        {
            let existing_dir = std::env::temp_dir();
            let bash_transport = LocalPtyTransport::new(
                SessionId::new(),
                LocalShellConfig {
                    program: Some(r"C:\Program Files\Git\bin\bash.exe".to_string()),
                    args: vec!["--login".to_string(), "-i".to_string()],
                    working_dir: Some(existing_dir.clone()),
                    env: std::collections::BTreeMap::new(),
                },
            );
            let (_, bash_cmd) = bash_transport.build_command();
            assert_eq!(
                bash_cmd.get_env("CHERE_INVOKING").and_then(|v| v.to_str()),
                Some("1")
            );

            let vs_transport = LocalPtyTransport::new(
                SessionId::new(),
                LocalShellConfig {
                    program: Some("cmd.exe".to_string()),
                    args: vec![
                        "/k".to_string(),
                        "call".to_string(),
                        r"C:\VS\Common7\Tools\VsDevCmd.bat".to_string(),
                    ],
                    working_dir: Some(existing_dir),
                    env: std::collections::BTreeMap::new(),
                },
            );
            let (_, vs_cmd) = vs_transport.build_command();
            assert!(
                vs_cmd
                    .get_env("VSCMD_START_DIR")
                    .and_then(|v| v.to_str())
                    .is_some_and(|v| !v.starts_with(r"\\?\"))
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_conpty_honors_verbatim_cwd_for_cmd_and_powershell() {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-win-cwd-test-{}-{}",
            std::process::id(),
            SessionId::new().as_u64()
        ));
        std::fs::create_dir_all(&dir).expect("create temp cwd test dir");
        // `std::fs::canonicalize()` on Windows returns a verbatim `\\?\...` path.
        let verbatim = dir.canonicalize().expect("canonicalize temp dir");
        let expected_clean = strip_windows_verbatim_prefix(&verbatim.to_string_lossy());
        assert!(
            !expected_clean.starts_with(r"\\?\"),
            "clean expected path must not keep verbatim prefix: {expected_clean}"
        );

        let run_one = |program: &'static str, args: Vec<String>, cwd: PathBuf| async move {
            let mut transport = LocalPtyTransport::new(
                SessionId::new(),
                LocalShellConfig {
                    program: Some(program.to_string()),
                    args,
                    working_dir: Some(cwd),
                    env: std::collections::BTreeMap::new(),
                },
            );
            let mut streams = transport
                .start(TerminalSize::new(160, 24))
                .await
                .expect("ConPTY start should succeed");
            let mut engine =
                crate::TerminalEngine::with_default_scrollback(TerminalSize::new(160, 24));
            let deadline = tokio::time::sleep(std::time::Duration::from_secs(25));
            tokio::pin!(deadline);
            let mut output_done = false;
            let mut child_exited = false;
            let mut raw_collected = Vec::new();
            loop {
                tokio::select! {
                    () = &mut deadline => break,
                    maybe_bytes = streams.output_rx.recv(), if !output_done => {
                        if let Some(bytes) = maybe_bytes {
                            raw_collected.extend_from_slice(&bytes);
                            engine.process_bytes(&bytes);
                            // Answer ConPTY's initial DSR (`\x1b[6n`) / DA queries just like SessionWorker.
                            for reply in engine.take_pty_writes() {
                                let _ = transport.write(&reply).await;
                            }
                            let text = engine.export_plain_text(crate::ExportScope::All);
                            if text.contains("PAWSH_CWD_END") {
                                break;
                            }
                        } else {
                            output_done = true;
                            if child_exited {
                                break;
                            }
                        }
                    }
                    maybe_ctrl = streams.control_rx.recv(), if !child_exited => {
                        if matches!(
                            maybe_ctrl,
                            Some(SessionControlEvent::Exited { .. }) | None
                        ) {
                            child_exited = true;
                            if output_done {
                                break;
                            }
                        }
                    }
                }
            }
            let _ = transport.close().await;
            let rendered = engine.export_plain_text(crate::ExportScope::All);
            if rendered.trim().is_empty() && !raw_collected.is_empty() {
                String::from_utf8_lossy(&raw_collected).into_owned()
            } else {
                rendered
            }
        };

        let cmd_out = run_one(
            "cmd.exe",
            vec!["/C".to_string(), "cd && echo PAWSH_CWD_END".to_string()],
            verbatim.clone(),
        )
        .await;
        assert!(
            cmd_out
                .to_ascii_lowercase()
                .contains(&expected_clean.to_ascii_lowercase()),
            "cmd.exe must open in requested folder {expected_clean:?}, got: {cmd_out:?}"
        );
        assert!(
            !cmd_out.contains("UNC paths are not supported"),
            "cmd.exe must not hit UNC verbatim path error, got: {cmd_out:?}"
        );

        // Prefer native `pwsh.exe` when available (matches `default_shell_program()` and avoids
        // emulated x64 Windows PowerShell 5.1 ConPTY stalls on Windows 11 ARM64).
        let ps_program = if executable_on_path("pwsh.exe") {
            "pwsh.exe"
        } else {
            "powershell.exe"
        };
        let ps_out = run_one(
            ps_program,
            vec![
                "-NoProfile".to_string(),
                "-NoLogo".to_string(),
                "-NonInteractive".to_string(),
                "-InputFormat".to_string(),
                "None".to_string(),
                "-Command".to_string(),
                "Write-Output $PWD.Path; Write-Output PAWSH_CWD_END".to_string(),
            ],
            verbatim,
        )
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            ps_out
                .to_ascii_lowercase()
                .contains(&expected_clean.to_ascii_lowercase()),
            "{ps_program} must open in requested folder {expected_clean:?}, got: {ps_out:?}"
        );
        assert!(
            !ps_out.contains(r"\\?\"),
            "{ps_program} must not receive verbatim \\\\?\\ prefix, got: {ps_out:?}"
        );
    }

    #[test]
    fn local_pty_build_command_propagates_configured_term_and_terminfo_dirs() {
        let mut cfg = LocalShellConfig::default();
        let ti_dir = PathBuf::from("/tmp/pawsh-test-terminfo");
        let transport = LocalPtyTransport::new(SessionId::new(), cfg.clone())
            .with_default_term("pawsh")
            .with_terminfo_dir(&ti_dir);
        let (_, cmd) = transport.build_command();
        assert_eq!(
            cmd.get_env("TERM").and_then(std::ffi::OsStr::to_str),
            Some("pawsh")
        );
        let ti_env = cmd
            .get_env("TERMINFO_DIRS")
            .and_then(std::ffi::OsStr::to_str)
            .expect("TERMINFO_DIRS should be set");
        assert!(ti_env.starts_with("/tmp/pawsh-test-terminfo"));
        let sep = if cfg!(windows) { ';' } else { ':' };
        assert!(
            ti_env.ends_with(sep),
            "TERMINFO_DIRS must end with separator for system fallback: {ti_env}"
        );

        // Explicit per-profile `config.env["TERM"]` overrides the global default_term.
        cfg.env
            .insert("TERM".to_string(), "xterm-direct".to_string());
        let overridden = LocalPtyTransport::new(SessionId::new(), cfg).with_default_term("pawsh");
        let (_, cmd2) = overridden.build_command();
        assert_eq!(
            cmd2.get_env("TERM").and_then(std::ffi::OsStr::to_str),
            Some("xterm-direct")
        );
    }
}
