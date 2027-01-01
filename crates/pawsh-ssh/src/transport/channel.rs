//! Async SSH connection lifecycle, multi-hop `ProxyJump` + HTTP CONNECT / SOCKS5 proxy
//! establishment, PTY/shell channel I/O pump with bounded flow-control backpressure,
//! live session registration, and in-place seamless reconnect across sleep/network drops.

use crate::agent::Fido2Provider;
use crate::credentials::{
    CredentialKey, CredentialPolicy, CredentialReadOptions, CredentialStore, SecretString,
};
use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::reconnect::{
    ReconnectNotice, ReconnectNoticeState, ReconnectPolicy, SystemLifecycleMonitor,
    SystemResumeEvent,
};
use crate::session::{
    LiveSshSession, RemoteForwardRegistry, SshHandleGeneration, SshSessionRegistry,
};
use crate::transport::algorithms::build_preferred_algorithms;
use crate::transport::auth::{
    SessionAuthCache, authenticate_handle, store_credential_with_warning,
};
use crate::transport::handler::PawshClientHandler;
use crate::transport::jump::{JumpHostResolver, resolve_jump_chain};
use crate::transport::proxy::{SshByteStream, dial_with_proxy};
use crate::transport::proxy_command::ProxyCommandStream;
use crate::transport::shell_integration::{
    BOOTSTRAP_ECHO_FILTER_TIMEOUT, BootstrapEchoFilter, BootstrapStreamSender, PromptReadyAction,
    RemotePromptDetector, RemoteShellKind, build_fish_remote_source_command,
    build_in_memory_bootstrap_command, build_remote_install_exec_command,
    build_remote_source_command, generate_bootstrap_nonce, parse_remote_shell_probe_stdout,
};
use crate::transport::x11::{X11ForwardingConfig, resolve_process_pty_env_vars_tagged};
use crate::types::{
    AuthPromptKind, AuthResponse, ProxyConfig, RemoteShellIntegrationMode, SSH_TRANSPORT_ID,
    SshPluginEvent, SshProfile, SshSessionWarning, SshSessionWarningKind,
};
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, SessionControlEvent, SessionId, SessionNotice, SessionReconnectUpdate,
    TerminalSize, TransportError,
};
use russh::client::{self, Config as RusshConfig, Handle};
use russh::{ChannelMsg, Disconnect, SshId};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};

/// Maximum input bytes buffered while an SSH session is silently reconnecting (4 KiB).
const MAX_RECONNECT_INPUT_BUFFER: usize = 4 * 1024;

/// Delay between bounded initial `ConnectionAttempts` retries on TCP refusal/timeout.
const CONNECTION_ATTEMPT_RETRY_DELAY: Duration = Duration::from_millis(150);

/// Internal command channel sent from [`crate::SshTransport`] methods to the active Tokio driver task.
pub(crate) enum TransportCommand {
    Write(Vec<u8>),
    Resize(TerminalSize),
    ReconnectNow,
    CancelReconnect,
    TriggerWakeProbe,
    TriggerNetworkProbe,
    Close,
}

/// Parameters required to establish and authenticate a full SSH handle generation
/// (outer proxy + optional multi-hop `ProxyJump` chain + target host).
pub(crate) struct EstablishParams<'a> {
    pub session_id: SessionId,
    pub profile: &'a SshProfile,
    pub known_hosts: &'a KnownHostsStore,
    pub credential_store: &'a Arc<dyn CredentialStore>,
    pub credential_policy: CredentialPolicy,
    pub prompts: &'a Arc<SshPromptBroker>,
    pub jump_resolver: &'a Arc<dyn JumpHostResolver>,
    pub fido2_provider: &'a Arc<dyn Fido2Provider>,
    pub connect_timeout: Duration,
    pub output_tx: &'a mpsc::Sender<Bytes>,
    pub control_tx: &'a mpsc::UnboundedSender<SessionControlEvent>,
    pub disconnect_reason: Arc<Mutex<Option<String>>>,
    pub remote_forwards: Arc<RemoteForwardRegistry>,
    pub auth_cache: &'a mut SessionAuthCache,
    pub silent_mode: bool,
    pub epoch: u64,
}

/// Runtime parameters passed from [`crate::SshTransport::start`] to [`run_ssh_session`].
pub(crate) struct SessionDriverConfig {
    pub session_id: SessionId,
    pub profile: SshProfile,
    pub initial_size: TerminalSize,
    pub known_hosts: KnownHostsStore,
    pub credential_store: Arc<dyn CredentialStore>,
    pub credential_policy: CredentialPolicy,
    pub prompts: Arc<SshPromptBroker>,
    pub session_registry: Arc<SshSessionRegistry>,
    pub jump_resolver: Arc<dyn JumpHostResolver>,
    pub fido2_provider: Arc<dyn Fido2Provider>,
    pub reconnect_policy: ReconnectPolicy,
    pub lifecycle_monitor: Option<SystemLifecycleMonitor>,
    pub live_session_slot: Arc<Mutex<Option<LiveSshSession>>>,
    pub connect_timeout: Duration,
    pub default_term: String,
    pub output_tx: mpsc::Sender<Bytes>,
    pub control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    pub cmd_rx: mpsc::UnboundedReceiver<TransportCommand>,
    pub cancel_rx: watch::Receiver<bool>,
    pub last_error: Arc<Mutex<Option<String>>>,
}

enum PtyLoopOutcome {
    UserClosed,
    CleanExit(Option<i32>),
    ExitedBySignal(String),
    Dropped { reason: Option<String> },
    ManualReconnect,
}

/// Ensures `LiveSshSession` and `SshSessionRegistry` are always cleaned up on exit.
struct LiveSessionGuard {
    session_id: SessionId,
    registry: Arc<SshSessionRegistry>,
    slot: Arc<Mutex<Option<LiveSshSession>>>,
    live: Option<LiveSshSession>,
    registered: bool,
}

impl LiveSessionGuard {
    fn new(
        session_id: SessionId,
        registry: Arc<SshSessionRegistry>,
        slot: Arc<Mutex<Option<LiveSshSession>>>,
    ) -> Self {
        Self {
            session_id,
            registry,
            slot,
            live: None,
            registered: false,
        }
    }

    fn attach(&mut self, live: LiveSshSession) {
        *self.slot.lock() = Some(live.clone());
        self.registry.register(live.clone());
        self.live = Some(live);
        self.registered = true;
    }

    fn take_live(&mut self) -> Option<LiveSshSession> {
        self.slot.lock().take();
        if self.registered {
            self.registry.unregister(self.session_id);
            self.registered = false;
        }
        self.live.take()
    }
}

impl Drop for LiveSessionGuard {
    fn drop(&mut self) {
        self.slot.lock().take();
        if self.registered {
            self.registry.unregister(self.session_id);
            self.registered = false;
        }
        if let Some(live) = self.live.take() {
            let _ = live.mark_closed();
        }
    }
}

enum SessionEndState {
    Disconnected(Option<String>),
    Failed(String),
}

pub(crate) async fn run_ssh_session(cfg: SessionDriverConfig) {
    let SessionDriverConfig {
        session_id,
        profile,
        initial_size,
        known_hosts,
        credential_store,
        credential_policy,
        prompts,
        session_registry,
        jump_resolver,
        fido2_provider,
        reconnect_policy,
        lifecycle_monitor,
        live_session_slot,
        connect_timeout,
        default_term,
        output_tx,
        control_tx,
        mut cmd_rx,
        mut cancel_rx,
        last_error,
    } = cfg;

    let disconnect_reason = Arc::new(Mutex::new(None));
    let remote_forwards = Arc::new(RemoteForwardRegistry::new());
    let mut auth_cache = SessionAuthCache::default();
    let mut current_size = initial_size;
    let mut epoch: u64 = 1;
    tracing::info!(
        %session_id,
        host = %profile.host,
        port = profile.port,
        user = %profile.username,
        has_proxy = profile.proxy.is_some(),
        has_jump_host = profile.jump_host.is_some(),
        "SSH session connecting"
    );

    let initial_gen = match establish_authenticated_generation(
        EstablishParams {
            session_id,
            profile: &profile,
            known_hosts: &known_hosts,
            credential_store: &credential_store,
            credential_policy,
            prompts: &prompts,
            jump_resolver: &jump_resolver,
            fido2_provider: &fido2_provider,
            connect_timeout,
            output_tx: &output_tx,
            control_tx: &control_tx,
            disconnect_reason: Arc::clone(&disconnect_reason),
            remote_forwards: Arc::clone(&remote_forwards),
            auth_cache: &mut auth_cache,
            silent_mode: false,
            epoch,
        },
        &mut cancel_rx,
    )
    .await
    {
        Ok(generation) => {
            tracing::info!(
                %session_id,
                host = %profile.host,
                port = profile.port,
                epoch,
                "SSH session connected and authenticated"
            );
            Arc::new(generation)
        }
        Err(TransportError::Closed) => {
            tracing::info!(%session_id, host = %profile.host, port = profile.port, "SSH connection cancelled");
            auth_cache.clear();
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected {
                    reason: Some("cancelled".to_string()),
                },
            ));
            return;
        }
        Err(err) => {
            auth_cache.clear();
            let msg = err.to_string();
            tracing::error!(
                %session_id,
                host = %profile.host,
                port = profile.port,
                error = %msg,
                "SSH connection failed"
            );
            *last_error.lock() = Some(msg.clone());
            let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
            let _ = control_tx.send(SessionControlEvent::StateChanged(ConnectionState::Failed {
                error: msg,
            }));
            return;
        }
    };

    let live = LiveSshSession::new(
        session_id,
        Arc::new(profile.clone()),
        Arc::clone(&remote_forwards),
    );
    live.set_generation(Arc::clone(&initial_gen));

    let mut live_guard = LiveSessionGuard::new(
        session_id,
        Arc::clone(&session_registry),
        Arc::clone(&live_session_slot),
    );
    live_guard.attach(live.clone());

    // Subscribe to OS sleep/wake and network-change notifications when monitoring is enabled.
    let mut lifecycle_rx: Option<broadcast::Receiver<SystemResumeEvent>> = if reconnect_policy
        .enabled
        && (reconnect_policy.reconnect_on_wake || reconnect_policy.reconnect_on_network_change)
    {
        Some(
            lifecycle_monitor
                .unwrap_or_else(|| SystemLifecycleMonitor::global().clone())
                .subscribe(),
        )
    } else {
        None
    };

    let mut pending_writes: Vec<u8> = Vec::new();
    let mut active_gen = initial_gen;
    let mut is_first_connect = true;

    let final_state: SessionEndState = 'session_loop: loop {
        // Apply any queued resize/close commands accumulated while connecting.
        let mut user_closed_before_shell = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                TransportCommand::Resize(sz) => current_size = sz,
                TransportCommand::Write(bytes) => {
                    if !is_first_connect {
                        append_bounded(&mut pending_writes, &bytes, MAX_RECONNECT_INPUT_BUFFER);
                    }
                }
                TransportCommand::Close | TransportCommand::CancelReconnect => {
                    user_closed_before_shell = true;
                    break;
                }
                TransportCommand::ReconnectNow
                | TransportCommand::TriggerWakeProbe
                | TransportCommand::TriggerNetworkProbe => {}
            }
        }
        if user_closed_before_shell || *cancel_rx.borrow() {
            active_gen.disconnect_lifo("closed by user").await;
            break SessionEndState::Disconnected(Some("closed by user".to_string()));
        }

        // Open interactive PTY + shell (or RemoteCommand exec) channel on the active generation.
        let reply_timeout = profile
            .effective_connect_timeout(connect_timeout)
            .min(Duration::from_secs(5));
        let effective_term = profile.effective_term(&default_term);
        let (channel, early_output, mut bootstrap, pty_allocated) =
            match open_interactive_shell(ShellOpenParams {
                handle: &active_gen.handle,
                session_id,
                profile: &profile,
                term: &effective_term,
                x11_forwarding: active_gen.x11_forwarding.as_deref(),
                size: current_size,
                run_startup_command: is_first_connect,
                control_tx: &control_tx,
                reply_timeout,
            })
            .await
            {
                Ok(opened) => opened,
                Err(err) => {
                    if is_first_connect {
                        let msg = err.to_string();
                        *last_error.lock() = Some(msg.clone());
                        let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
                        let _ = control_tx.send(SessionControlEvent::StateChanged(
                            ConnectionState::Failed { error: msg },
                        ));
                        active_gen.disconnect_lifo("channel open failed").await;
                        let _ = live_guard.take_live();
                        auth_cache.clear();
                        return;
                    }
                    // Channel setup failed immediately after a silent reconnect; fall through to retry.
                    tracing::warn!(%session_id, %err, "reconnected shell open failed; retrying");
                    let _ = tokio::time::timeout(
                        Duration::from_millis(500),
                        active_gen.disconnect_lifo("shell open failed"),
                    )
                    .await;
                    let _ = live.clear_generation();
                    match run_reconnect_loop(
                        session_id,
                        &profile,
                        &known_hosts,
                        &credential_store,
                        credential_policy,
                        &prompts,
                        &jump_resolver,
                        &fido2_provider,
                        &reconnect_policy,
                        connect_timeout,
                        &output_tx,
                        &control_tx,
                        &disconnect_reason,
                        &remote_forwards,
                        &mut auth_cache,
                        &mut cmd_rx,
                        &mut cancel_rx,
                        &mut current_size,
                        &mut pending_writes,
                        &mut epoch,
                        Some(err.to_string()),
                    )
                    .await
                    {
                        ReconnectOutcome::Reconnected {
                            generation,
                            downtime_ms,
                            attempts,
                        } => {
                            active_gen = Arc::new(generation);
                            live.set_generation(Arc::clone(&active_gen));
                            session_registry.notify_reconnected(session_id, epoch);
                            emit_reconnected_notice(
                                &control_tx,
                                session_id,
                                &profile.host,
                                downtime_ms,
                                attempts,
                            );
                            continue;
                        }
                        ReconnectOutcome::CancelledByUser => {
                            break SessionEndState::Disconnected(Some(
                                "reconnect cancelled by user".to_string(),
                            ));
                        }
                        ReconnectOutcome::TransportClosed => {
                            break SessionEndState::Disconnected(Some(
                                "closed by user".to_string(),
                            ));
                        }
                        ReconnectOutcome::Failed(reason) => {
                            *last_error.lock() = Some(reason.clone());
                            break SessionEndState::Failed(reason);
                        }
                    }
                }
            };

        is_first_connect = false;

        // Forward any early shell output observed while awaiting `request_shell` reply.
        for chunk in early_output {
            let now = Instant::now();
            if let Some(ref mut detector) = bootstrap.prompt_detector {
                match detector.observe(&chunk, now) {
                    PromptReadyAction::AlreadyIntegrated | PromptReadyAction::AbortUnsafe => {
                        bootstrap.cancel_pending();
                    }
                    PromptReadyAction::Wait | PromptReadyAction::InjectNow => {}
                }
            }
            let to_send = if let Some(ref mut filter) = bootstrap.echo_filter {
                let was_ready = filter.ready_seen();
                let filtered = filter.filter_chunk(&chunk, now);
                if !was_ready && filter.ready_seen() {
                    filter.refresh_deadline(now);
                    if let Some(ref mut sender) = bootstrap.sender {
                        sender.mark_ready(now);
                    }
                }
                if !filter.is_active() {
                    bootstrap.echo_filter = None;
                }
                if filtered.is_empty() {
                    continue;
                }
                Bytes::from(filtered)
            } else {
                chunk
            };
            if !send_output_or_cancel(&output_tx, to_send, &mut cancel_rx).await {
                active_gen.disconnect_lifo("closed by user").await;
                break 'session_loop SessionEndState::Disconnected(Some(
                    "closed by user".to_string(),
                ));
            }
        }

        // Flush any buffered input typed during a silent reconnect (cancelling deferred pre-prompt
        // bootstrap so we never inject into user input, or deferring behind active streaming).
        if !pending_writes.is_empty() {
            let drained = std::mem::take(&mut pending_writes);
            if bootstrap.has_pending_prompt_bootstrap() {
                bootstrap.cancel_pending();
                for deferred in bootstrap.take_all_deferred() {
                    let _ = channel.data_bytes(deferred).await;
                }
                let _ = channel.data_bytes(drained).await;
            } else if bootstrap.has_pending_sender() {
                bootstrap.deferred_writes.push(drained);
            } else {
                for deferred in bootstrap.take_all_deferred() {
                    let _ = channel.data_bytes(deferred).await;
                }
                let _ = channel.data_bytes(drained).await;
            }
        } else if !bootstrap.is_waiting_or_streaming() {
            for deferred in bootstrap.take_all_deferred() {
                let _ = channel.data_bytes(deferred).await;
            }
        }

        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));

        let outcome = run_pty_io_loop(
            session_id,
            channel,
            &live,
            &reconnect_policy,
            &output_tx,
            &control_tx,
            &disconnect_reason,
            &mut cmd_rx,
            &mut cancel_rx,
            &mut lifecycle_rx,
            &mut current_size,
            pty_allocated,
            bootstrap,
        )
        .await;

        match outcome {
            PtyLoopOutcome::UserClosed => {
                tracing::info!(%session_id, host = %profile.host, "SSH session closed by user");
                active_gen.disconnect_lifo("closed by user").await;
                break SessionEndState::Disconnected(Some("closed by user".to_string()));
            }
            PtyLoopOutcome::CleanExit(code) => {
                tracing::info!(%session_id, host = %profile.host, exit_code = ?code, "SSH session exited");
                active_gen.disconnect_lifo("session closed").await;
                let reason = disconnect_reason
                    .lock()
                    .clone()
                    .or_else(|| code.map(|c| format!("exited with status {c}")));
                break SessionEndState::Disconnected(reason);
            }
            PtyLoopOutcome::ExitedBySignal(reason) => {
                tracing::info!(%session_id, host = %profile.host, %reason, "SSH session exited by signal");
                active_gen.disconnect_lifo("session closed").await;
                break SessionEndState::Disconnected(Some(reason));
            }
            PtyLoopOutcome::Dropped { reason } => {
                tracing::warn!(%session_id, host = %profile.host, reason = ?reason, "SSH connection dropped");
                let _ = tokio::time::timeout(
                    Duration::from_millis(500),
                    active_gen.disconnect_lifo("connection lost"),
                )
                .await;
                let _ = live.clear_generation();

                if !reconnect_policy.enabled {
                    break SessionEndState::Disconnected(
                        reason.or_else(|| disconnect_reason.lock().clone()),
                    );
                }

                match run_reconnect_loop(
                    session_id,
                    &profile,
                    &known_hosts,
                    &credential_store,
                    credential_policy,
                    &prompts,
                    &jump_resolver,
                    &fido2_provider,
                    &reconnect_policy,
                    connect_timeout,
                    &output_tx,
                    &control_tx,
                    &disconnect_reason,
                    &remote_forwards,
                    &mut auth_cache,
                    &mut cmd_rx,
                    &mut cancel_rx,
                    &mut current_size,
                    &mut pending_writes,
                    &mut epoch,
                    reason,
                )
                .await
                {
                    ReconnectOutcome::Reconnected {
                        generation,
                        downtime_ms,
                        attempts,
                    } => {
                        tracing::info!(%session_id, host = %profile.host, downtime_ms, attempts, epoch, "SSH session reconnected");
                        active_gen = Arc::new(generation);
                        live.set_generation(Arc::clone(&active_gen));
                        session_registry.notify_reconnected(session_id, epoch);
                        emit_reconnected_notice(
                            &control_tx,
                            session_id,
                            &profile.host,
                            downtime_ms,
                            attempts,
                        );
                    }
                    ReconnectOutcome::CancelledByUser => {
                        break SessionEndState::Disconnected(Some(
                            "reconnect cancelled by user".to_string(),
                        ));
                    }
                    ReconnectOutcome::TransportClosed => {
                        break SessionEndState::Disconnected(Some("closed by user".to_string()));
                    }
                    ReconnectOutcome::Failed(err_msg) => {
                        tracing::error!(%session_id, host = %profile.host, error = %err_msg, "SSH reconnect failed");
                        *last_error.lock() = Some(err_msg.clone());
                        break SessionEndState::Failed(err_msg);
                    }
                }
            }
            PtyLoopOutcome::ManualReconnect => {
                tracing::info!(%session_id, host = %profile.host, "SSH manual reconnect requested");
                let _ = tokio::time::timeout(
                    Duration::from_millis(500),
                    active_gen.disconnect_lifo("manual reconnect"),
                )
                .await;
                let _ = live.clear_generation();

                match run_reconnect_loop(
                    session_id,
                    &profile,
                    &known_hosts,
                    &credential_store,
                    credential_policy,
                    &prompts,
                    &jump_resolver,
                    &fido2_provider,
                    &reconnect_policy,
                    connect_timeout,
                    &output_tx,
                    &control_tx,
                    &disconnect_reason,
                    &remote_forwards,
                    &mut auth_cache,
                    &mut cmd_rx,
                    &mut cancel_rx,
                    &mut current_size,
                    &mut pending_writes,
                    &mut epoch,
                    Some("manual reconnect requested".to_string()),
                )
                .await
                {
                    ReconnectOutcome::Reconnected {
                        generation,
                        downtime_ms,
                        attempts,
                    } => {
                        tracing::info!(%session_id, host = %profile.host, downtime_ms, attempts, epoch, "SSH manual reconnect succeeded");
                        active_gen = Arc::new(generation);
                        live.set_generation(Arc::clone(&active_gen));
                        session_registry.notify_reconnected(session_id, epoch);
                        emit_reconnected_notice(
                            &control_tx,
                            session_id,
                            &profile.host,
                            downtime_ms,
                            attempts,
                        );
                    }
                    ReconnectOutcome::CancelledByUser => {
                        break SessionEndState::Disconnected(Some(
                            "reconnect cancelled by user".to_string(),
                        ));
                    }
                    ReconnectOutcome::TransportClosed => {
                        break SessionEndState::Disconnected(Some("closed by user".to_string()));
                    }
                    ReconnectOutcome::Failed(err_msg) => {
                        tracing::error!(%session_id, host = %profile.host, error = %err_msg, "SSH manual reconnect failed");
                        *last_error.lock() = Some(err_msg.clone());
                        break SessionEndState::Failed(err_msg);
                    }
                }
            }
        }
    };

    if let Some(live) = live_guard.take_live() {
        let _ = live.mark_closed();
    }
    auth_cache.clear();

    match final_state {
        SessionEndState::Disconnected(reason) => {
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected { reason },
            ));
        }
        SessionEndState::Failed(error) => {
            let _ = control_tx.send(SessionControlEvent::StateChanged(ConnectionState::Failed {
                error,
            }));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ChannelSetupRequest {
    AgentForward,
    X11Forward,
    SetEnv { name: String, explicit: bool },
}

enum ChannelReplyStatus {
    Accepted,
    Denied,
    Closed,
    TimedOut,
}

async fn wait_single_channel_reply(
    channel: &mut russh::Channel<client::Msg>,
    timeout: Duration,
    early_output: Option<&mut Vec<Bytes>>,
) -> ChannelReplyStatus {
    let mut early = early_output;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now()) else {
            return ChannelReplyStatus::TimedOut;
        };
        match tokio::time::timeout(remaining, channel.wait()).await {
            Ok(Some(ChannelMsg::Success)) => return ChannelReplyStatus::Accepted,
            Ok(Some(ChannelMsg::Failure)) => return ChannelReplyStatus::Denied,
            Ok(Some(ChannelMsg::Close) | None) => return ChannelReplyStatus::Closed,
            Ok(Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. })) => {
                if let Some(buf) = early.as_deref_mut() {
                    buf.push(Bytes::copy_from_slice(&data));
                }
            }
            Ok(Some(_)) => {}
            Err(_elapsed) => return ChannelReplyStatus::TimedOut,
        }
    }
}

fn emit_session_warnings(
    session_id: SessionId,
    host: &str,
    kinds: Vec<SshSessionWarningKind>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) {
    if kinds.is_empty() {
        return;
    }
    let locale = pawsh_core::current_locale();
    let mut combined_parts = Vec::with_capacity(kinds.len());
    for kind in kinds {
        let warning = SshSessionWarning {
            session_id,
            host: host.to_string(),
            kind,
        };
        let msg = warning.localized_message(locale);
        tracing::warn!(%session_id, %host, warning = %msg, "SSH channel setup warning");
        combined_parts.push(msg);
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            SshPluginEvent::SessionWarning(warning).into_plugin_event(session_id),
        ));
    }
    let summary = combined_parts.join(" · ");
    let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::warning(
        summary, 6_500,
    )));
}

struct ShellOpenParams<'a> {
    handle: &'a Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &'a SshProfile,
    term: &'a str,
    x11_forwarding: Option<&'a X11ForwardingConfig>,
    size: TerminalSize,
    run_startup_command: bool,
    control_tx: &'a mpsc::UnboundedSender<SessionControlEvent>,
    reply_timeout: Duration,
}

struct PendingBootstrap {
    nonce: String,
    command: String,
}

#[derive(Default)]
struct BootstrapSessionState {
    prompt_detector: Option<RemotePromptDetector>,
    pending: Option<PendingBootstrap>,
    echo_filter: Option<BootstrapEchoFilter>,
    sender: Option<BootstrapStreamSender>,
    deferred_startup_writes: Vec<Vec<u8>>,
    deferred_writes: Vec<Vec<u8>>,
}

impl BootstrapSessionState {
    fn arm(&mut self, nonce: String, command: String, now: Instant) {
        self.prompt_detector = Some(RemotePromptDetector::new(now));
        self.pending = Some(PendingBootstrap { nonce, command });
    }

    fn has_pending_prompt_bootstrap(&self) -> bool {
        self.pending.is_some()
            && self
                .prompt_detector
                .as_ref()
                .is_some_and(RemotePromptDetector::is_waiting)
    }

    fn has_pending_sender(&self) -> bool {
        self.sender
            .as_ref()
            .is_some_and(BootstrapStreamSender::is_pending)
    }

    fn is_waiting_or_streaming(&self) -> bool {
        self.has_pending_prompt_bootstrap() || self.has_pending_sender()
    }

    fn next_prompt_wakeup(&self) -> Option<Instant> {
        self.prompt_detector
            .as_ref()
            .and_then(RemotePromptDetector::next_wakeup)
    }

    fn next_sender_wakeup(&self) -> Option<Instant> {
        self.sender
            .as_ref()
            .and_then(BootstrapStreamSender::next_wakeup)
    }

    fn cancel_pending(&mut self) {
        if let Some(ref mut det) = self.prompt_detector {
            det.cancel();
        }
        self.prompt_detector = None;
        self.pending = None;
    }

    fn take_all_deferred(&mut self) -> Vec<Vec<u8>> {
        let mut out = std::mem::take(&mut self.deferred_startup_writes);
        out.extend(std::mem::take(&mut self.deferred_writes));
        out
    }
}

async fn open_interactive_shell(
    params: ShellOpenParams<'_>,
) -> Result<
    (
        russh::Channel<client::Msg>,
        Vec<Bytes>,
        BootstrapSessionState,
        bool,
    ),
    TransportError,
> {
    let ShellOpenParams {
        handle,
        session_id,
        profile,
        term,
        x11_forwarding,
        size,
        run_startup_command,
        control_tx,
        reply_timeout,
    } = params;
    let mut channel = handle.channel_open_session().await.map_err(|err| {
        TransportError::ConnectionFailed(format!("failed to open SSH session channel: {err}"))
    })?;

    let mut pending_batch: Vec<ChannelSetupRequest> = Vec::new();
    let mut agent_denied = false;
    let mut x11_denied = false;
    let mut rejected_env_vars: Vec<String> = Vec::new();

    if profile.forward_agent {
        match channel.agent_forward(true).await {
            Ok(()) => pending_batch.push(ChannelSetupRequest::AgentForward),
            Err(err) => {
                tracing::warn!(%session_id, host = %profile.host, %err, "failed to send SSH agent forwarding request");
                agent_denied = true;
            }
        }
    }

    if let Some(x11) = x11_forwarding {
        tracing::debug!(
            display = %x11.display,
            screen = x11.screen,
            trusted = x11.trusted,
            has_real_cookie = x11.real_cookie.is_some(),
            has_expiry = x11.expires_at.is_some(),
            "requesting SSH X11 forwarding"
        );
        match channel
            .request_x11(
                true,
                false,
                &x11.auth_protocol,
                x11.auth_cookie_hex.as_str(),
                x11.screen,
            )
            .await
        {
            Ok(()) => pending_batch.push(ChannelSetupRequest::X11Forward),
            Err(err) => {
                tracing::warn!(
                    %session_id,
                    display = %x11.display,
                    screen = x11.screen,
                    %err,
                    "failed to send SSH x11-req channel request"
                );
                x11_denied = true;
            }
        }
    }

    // Transmit OpenSSH `SetEnv` / `SendEnv` plus best-effort UTF-8 locale defaults with
    // `want_reply = true` so RFC 4254 reply framing stays deterministic; surface denials for
    // explicitly configured `SetEnv` / `SendEnv` vars while logging best-effort defaults at debug.
    for (name, value, explicit) in
        resolve_process_pty_env_vars_tagged(&profile.set_env, &profile.send_env)
    {
        match channel.set_env(true, name.clone(), value).await {
            Ok(()) => pending_batch.push(ChannelSetupRequest::SetEnv { name, explicit }),
            Err(err) => {
                if explicit {
                    tracing::warn!(%session_id, host = %profile.host, env = %name, %err, "failed to send SSH env request");
                    rejected_env_vars.push(name);
                } else {
                    tracing::debug!(%session_id, host = %profile.host, env = %name, %err, "failed to send best-effort UTF-8 default SSH env request");
                }
            }
        }
    }

    // Drain replies for optional setup requests strictly in RFC 4254 FIFO order before PTY.
    for req in &pending_batch {
        match wait_single_channel_reply(&mut channel, reply_timeout, None).await {
            ChannelReplyStatus::Accepted => {}
            ChannelReplyStatus::Denied => match req {
                ChannelSetupRequest::AgentForward => agent_denied = true,
                ChannelSetupRequest::X11Forward => x11_denied = true,
                ChannelSetupRequest::SetEnv { name, explicit } => {
                    if *explicit {
                        rejected_env_vars.push(name.clone());
                    } else {
                        tracing::debug!(
                            %session_id,
                            host = %profile.host,
                            env = %name,
                            "SSH server declined best-effort UTF-8 default env var"
                        );
                    }
                }
            },
            ChannelReplyStatus::Closed => {
                return Err(TransportError::ConnectionFailed(
                    "SSH session channel closed during channel setup".to_string(),
                ));
            }
            ChannelReplyStatus::TimedOut => {
                tracing::warn!(
                    %session_id,
                    host = %profile.host,
                    request = ?req,
                    "SSH server did not reply to channel setup request within timeout"
                );
                break;
            }
        }
    }

    let resolved_remote_cmd = profile.resolved_remote_command();
    let allocate_pty = profile
        .request_tty
        .should_request_pty(resolved_remote_cmd.is_some());

    // Request PTY only when permitted by `RequestTTY` (`auto` allocates for interactive shells
    // and skips for `RemoteCommand`; `yes`/`force` always allocate; `no` never allocates).
    let mut pty_denied = false;
    let mut pty_allocated = false;
    if allocate_pty {
        channel
            .request_pty(
                true,
                term,
                u32::from(size.cols.max(1)),
                u32::from(size.rows.max(1)),
                0,
                0,
                &[(russh::Pty::IUTF8, 1)],
            )
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!("failed to allocate remote PTY: {err}"))
            })?;

        match wait_single_channel_reply(&mut channel, reply_timeout, None).await {
            ChannelReplyStatus::Accepted => {
                pty_allocated = true;
            }
            ChannelReplyStatus::Denied => {
                pty_denied = true;
            }
            ChannelReplyStatus::Closed => {
                return Err(TransportError::ConnectionFailed(
                    "SSH session channel closed while allocating remote PTY".to_string(),
                ));
            }
            ChannelReplyStatus::TimedOut => {
                tracing::warn!(
                    %session_id,
                    host = %profile.host,
                    "SSH server did not reply to pty-req within timeout"
                );
                pty_denied = true;
            }
        }
    }

    let mut warnings = Vec::new();
    if agent_denied {
        warnings.push(SshSessionWarningKind::AgentForwardingDenied);
    }
    if x11_denied {
        warnings.push(SshSessionWarningKind::X11ForwardingDenied);
    }
    if !rejected_env_vars.is_empty() {
        warnings.push(SshSessionWarningKind::EnvVarsRejected {
            vars: rejected_env_vars,
        });
    }
    if pty_denied {
        warnings.push(SshSessionWarningKind::PtyAllocationDenied);
    }
    emit_session_warnings(session_id, &profile.host, warnings, control_tx);

    let mut early_output = Vec::new();
    let mut bootstrap = BootstrapSessionState::default();

    if let Some(remote_cmd) = resolved_remote_cmd {
        channel
            .exec(true, remote_cmd.as_bytes().to_vec())
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "failed to start SSH RemoteCommand: {err}"
                ))
            })?;

        match wait_single_channel_reply(&mut channel, reply_timeout, Some(&mut early_output)).await
        {
            ChannelReplyStatus::Accepted => {}
            ChannelReplyStatus::Denied => {
                return Err(TransportError::ConnectionFailed(
                    "remote SSH server rejected RemoteCommand exec request".to_string(),
                ));
            }
            ChannelReplyStatus::Closed => {
                return Err(TransportError::ConnectionFailed(
                    "SSH session channel closed before RemoteCommand started".to_string(),
                ));
            }
            ChannelReplyStatus::TimedOut => {
                tracing::warn!(
                    %session_id,
                    host = %profile.host,
                    "SSH server did not acknowledge RemoteCommand exec within timeout; continuing"
                );
            }
        }

        return Ok((channel, early_output, bootstrap, pty_allocated));
    }

    // For `InstallRemote` on an interactive PTY session, install the remote script over a
    // dedicated `exec` channel BEFORE starting the shell so shell output never piles up unread
    // while installation runs, and detect the remote login shell (`bash`/`zsh`/`fish`/unsupported).
    let mut installed_shell: Option<Option<RemoteShellKind>> = None;
    if pty_allocated
        && profile.remote_shell_integration == RemoteShellIntegrationMode::InstallRemote
    {
        let install_timeout = reply_timeout.max(Duration::from_secs(5));
        match install_remote_shell_integration(handle, install_timeout).await {
            Ok(detected_shell) => {
                installed_shell = Some(detected_shell);
            }
            Err(detail) => {
                emit_session_warnings(
                    session_id,
                    &profile.host,
                    vec![SshSessionWarningKind::RemoteShellIntegrationFailed { detail }],
                    control_tx,
                );
            }
        }
    }

    channel.request_shell(true).await.map_err(|err| {
        TransportError::ConnectionFailed(format!("failed to start remote shell: {err}"))
    })?;

    match wait_single_channel_reply(&mut channel, reply_timeout, Some(&mut early_output)).await {
        ChannelReplyStatus::Accepted => {}
        ChannelReplyStatus::Denied => {
            return Err(TransportError::ConnectionFailed(
                "remote SSH server rejected shell request".to_string(),
            ));
        }
        ChannelReplyStatus::Closed => {
            return Err(TransportError::ConnectionFailed(
                "SSH session channel closed before shell started".to_string(),
            ));
        }
        ChannelReplyStatus::TimedOut => {
            tracing::warn!(
                %session_id,
                host = %profile.host,
                "SSH server did not acknowledge shell request within timeout; continuing"
            );
        }
    }

    if pty_allocated {
        let now = Instant::now();
        match profile.remote_shell_integration {
            RemoteShellIntegrationMode::Off => {}
            RemoteShellIntegrationMode::InjectMemory => {
                let nonce = generate_bootstrap_nonce();
                let cmd = build_in_memory_bootstrap_command(&nonce);
                bootstrap.arm(nonce, cmd, now);
            }
            RemoteShellIntegrationMode::InstallRemote => {
                if let Some(detected_shell) = installed_shell {
                    match detected_shell {
                        Some(RemoteShellKind::Unsupported) => {
                            tracing::debug!(
                                %session_id,
                                host = %profile.host,
                                "skipping remote shell integration source on unsupported login shell"
                            );
                        }
                        Some(RemoteShellKind::Fish) => {
                            let nonce = generate_bootstrap_nonce();
                            let cmd = build_fish_remote_source_command(&nonce);
                            bootstrap.arm(nonce, cmd, now);
                        }
                        _ => {
                            let nonce = generate_bootstrap_nonce();
                            let cmd = build_remote_source_command(&nonce);
                            bootstrap.arm(nonce, cmd, now);
                        }
                    }
                }
            }
        }
    }

    if run_startup_command && let Some(ref startup_cmd) = profile.startup_command {
        let trimmed = startup_cmd.trim();
        if !trimmed.is_empty() {
            let payload = format!("{trimmed}\n").into_bytes();
            if bootstrap.is_waiting_or_streaming() {
                bootstrap.deferred_startup_writes.push(payload);
            } else {
                let _ = channel.data_bytes(payload).await;
            }
        }
    }

    Ok((channel, early_output, bootstrap, pty_allocated))
}

async fn install_remote_shell_integration(
    handle: &Handle<PawshClientHandler>,
    timeout: Duration,
) -> Result<Option<RemoteShellKind>, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let remaining = || {
        deadline
            .checked_duration_since(tokio::time::Instant::now())
            .unwrap_or(Duration::ZERO)
    };

    let mut exec_ch = tokio::time::timeout(remaining(), handle.channel_open_session())
        .await
        .map_err(|_| "timed out opening exec channel".to_string())?
        .map_err(|err| format!("could not open exec channel: {err}"))?;

    let install_cmd = build_remote_install_exec_command();
    tokio::time::timeout(remaining(), exec_ch.exec(true, install_cmd))
        .await
        .map_err(|_| "timed out starting remote install command".to_string())?
        .map_err(|err| format!("failed to send remote install exec request: {err}"))?;

    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    let mut exit_status: Option<u32> = None;

    loop {
        let rem = remaining();
        if rem.is_zero() {
            return Err("timed out waiting for remote script install".to_string());
        }
        match tokio::time::timeout(rem, exec_ch.wait()).await {
            Ok(Some(ChannelMsg::Failure)) => {
                return Err("SSH server rejected exec request for remote install".to_string());
            }
            Ok(Some(ChannelMsg::Data { data })) => {
                if stdout_buf.len() < 4096 {
                    let take = (4096 - stdout_buf.len()).min(data.len());
                    stdout_buf.extend_from_slice(&data[..take]);
                }
            }
            Ok(Some(ChannelMsg::ExtendedData { data, .. })) => {
                if stderr_buf.len() < 512 {
                    let take = (512 - stderr_buf.len()).min(data.len());
                    stderr_buf.extend_from_slice(&data[..take]);
                }
            }
            Ok(Some(ChannelMsg::ExitStatus { exit_status: code })) => {
                exit_status = Some(code);
            }
            Ok(Some(ChannelMsg::Close) | None) => break,
            Ok(Some(_)) => {}
            Err(_) => {
                return Err("timed out waiting for remote script install".to_string());
            }
        }
    }

    match exit_status {
        Some(0) => Ok(parse_remote_shell_probe_stdout(&stdout_buf)),
        Some(code) => {
            let stderr = String::from_utf8_lossy(&stderr_buf).trim().to_string();
            if stderr.is_empty() {
                Err(format!("remote install exited with status {code}"))
            } else {
                Err(format!("exit {code}: {stderr}"))
            }
        }
        None => Err("remote install channel closed without exit status".to_string()),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "PTY I/O loop coordinates session channels, reconnect policy, echo filter, and lifecycle events"
)]
async fn run_pty_io_loop(
    session_id: SessionId,
    channel: russh::Channel<client::Msg>,
    live: &LiveSshSession,
    reconnect_policy: &ReconnectPolicy,
    output_tx: &mpsc::Sender<Bytes>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    disconnect_reason: &Arc<Mutex<Option<String>>>,
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    cancel_rx: &mut watch::Receiver<bool>,
    lifecycle_rx: &mut Option<broadcast::Receiver<SystemResumeEvent>>,
    current_size: &mut TerminalSize,
    pty_allocated: bool,
    mut bootstrap: BootstrapSessionState,
) -> PtyLoopOutcome {
    let (mut read_half, write_half) = channel.split();
    let mut exit_code: Option<i32> = None;
    let mut exit_signal_reason: Option<String> = None;

    loop {
        let prompt_deadline = bootstrap.next_prompt_wakeup();
        let filter_deadline = bootstrap
            .echo_filter
            .as_ref()
            .and_then(BootstrapEchoFilter::next_flush_deadline);
        let sender_deadline = bootstrap.next_sender_wakeup();

        tokio::select! {
            () = wait_optional_deadline(prompt_deadline), if prompt_deadline.is_some() => {
                let now = Instant::now();
                let action = bootstrap
                    .prompt_detector
                    .as_mut()
                    .map_or(PromptReadyAction::Wait, |det| det.poll(now));
                match action {
                    PromptReadyAction::InjectNow => {
                        bootstrap.prompt_detector = None;
                        if let Some(pending) = bootstrap.pending.take() {
                            let mut sender = BootstrapStreamSender::new(&pending.command, now);
                            if let Some(initial) = sender.take_initial_chunk() {
                                if let Err(err) = write_half.data_bytes(initial).await {
                                    tracing::debug!(?err, "SSH bootstrap header write failed");
                                    let reason = format!("write failed: {err}");
                                    *disconnect_reason.lock() = Some(reason.clone());
                                    return PtyLoopOutcome::Dropped { reason: Some(reason) };
                                }
                                bootstrap.echo_filter = Some(BootstrapEchoFilter::new(
                                    &pending.nonce,
                                    BOOTSTRAP_ECHO_FILTER_TIMEOUT,
                                ));
                                if sender.is_pending() {
                                    bootstrap.sender = Some(sender);
                                } else {
                                    for deferred in bootstrap.take_all_deferred() {
                                        if let Err(err) = write_half.data_bytes(deferred).await {
                                            tracing::debug!(?err, "SSH deferred write after source failed");
                                            let reason = format!("write failed: {err}");
                                            *disconnect_reason.lock() = Some(reason.clone());
                                            return PtyLoopOutcome::Dropped { reason: Some(reason) };
                                        }
                                    }
                                }
                            }
                        }
                    }
                    PromptReadyAction::AlreadyIntegrated | PromptReadyAction::AbortUnsafe => {
                        tracing::debug!(
                            %session_id,
                            ?action,
                            "skipping remote shell integration bootstrap"
                        );
                        bootstrap.cancel_pending();
                        for deferred in bootstrap.take_all_deferred() {
                            if let Err(err) = write_half.data_bytes(deferred).await {
                                tracing::debug!(?err, "SSH deferred write after skip failed");
                                let reason = format!("write failed: {err}");
                                *disconnect_reason.lock() = Some(reason.clone());
                                return PtyLoopOutcome::Dropped { reason: Some(reason) };
                            }
                        }
                    }
                    PromptReadyAction::Wait => {}
                }
            }
            () = wait_optional_deadline(sender_deadline), if sender_deadline.is_some() => {
                let now = Instant::now();
                let mut completed = false;
                if let Some(ref mut sender) = bootstrap.sender {
                    if let Some(chunk) = sender.next_due_chunk(now) {
                        if let Err(err) = write_half.data_bytes(chunk).await {
                            tracing::debug!(?err, "SSH bootstrap chunk write failed");
                            let reason = format!("write failed: {err}");
                            *disconnect_reason.lock() = Some(reason.clone());
                            return PtyLoopOutcome::Dropped { reason: Some(reason) };
                        }
                        if let Some(ref mut filter) = bootstrap.echo_filter {
                            filter.refresh_deadline(now);
                        }
                    }
                    completed = !sender.is_pending();
                }
                if completed {
                    bootstrap.sender = None;
                    for deferred in bootstrap.take_all_deferred() {
                        if let Err(err) = write_half.data_bytes(deferred).await {
                            tracing::debug!(?err, "SSH deferred write failed");
                            let reason = format!("write failed: {err}");
                            *disconnect_reason.lock() = Some(reason.clone());
                            return PtyLoopOutcome::Dropped { reason: Some(reason) };
                        }
                    }
                }
            }
            () = wait_optional_deadline(filter_deadline), if filter_deadline.is_some() => {
                if let Some(ref mut filter) = bootstrap.echo_filter {
                    let flushed = filter.flush();
                    if !flushed.is_empty()
                        && !send_output_or_cancel(output_tx, Bytes::from(flushed), cancel_rx).await
                    {
                        let _ = write_half.eof().await;
                        let _ = write_half.close().await;
                        return PtyLoopOutcome::UserClosed;
                    }
                }
                bootstrap.echo_filter = None;
                if let Some(ref mut sender) = bootstrap.sender {
                    sender.cancel();
                }
                bootstrap.sender = None;
                for deferred in bootstrap.take_all_deferred() {
                    if let Err(err) = write_half.data_bytes(deferred).await {
                        tracing::debug!(?err, "SSH deferred write after timeout failed");
                        let reason = format!("write failed: {err}");
                        *disconnect_reason.lock() = Some(reason.clone());
                        return PtyLoopOutcome::Dropped { reason: Some(reason) };
                    }
                }
            }
            msg = read_half.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                        let now = Instant::now();
                        if let Some(ref mut detector) = bootstrap.prompt_detector {
                            match detector.observe(&data, now) {
                                PromptReadyAction::AlreadyIntegrated
                                | PromptReadyAction::AbortUnsafe => {
                                    tracing::debug!(
                                        %session_id,
                                        "skipping remote shell integration after observing native OSC 133 or unsafe prompt"
                                    );
                                    bootstrap.cancel_pending();
                                    for deferred in bootstrap.take_all_deferred() {
                                        if let Err(err) = write_half.data_bytes(deferred).await {
                                            tracing::debug!(?err, "SSH deferred write after observe skip failed");
                                            let reason = format!("write failed: {err}");
                                            *disconnect_reason.lock() = Some(reason.clone());
                                            return PtyLoopOutcome::Dropped { reason: Some(reason) };
                                        }
                                    }
                                }
                                PromptReadyAction::Wait | PromptReadyAction::InjectNow => {}
                            }
                        }
                        let chunk = if let Some(ref mut filter) = bootstrap.echo_filter {
                            let was_ready = filter.ready_seen();
                            let filtered = filter.filter_chunk(&data, now);
                            if !was_ready && filter.ready_seen() {
                                filter.refresh_deadline(now);
                                if let Some(ref mut sender) = bootstrap.sender {
                                    sender.mark_ready(now);
                                }
                            }
                            if !filter.is_active() {
                                bootstrap.echo_filter = None;
                            }
                            if filtered.is_empty() {
                                continue;
                            }
                            Bytes::from(filtered)
                        } else {
                            Bytes::copy_from_slice(&data)
                        };
                        if !send_output_or_cancel(output_tx, chunk, cancel_rx).await {
                            let _ = write_half.eof().await;
                            let _ = write_half.close().await;
                            return PtyLoopOutcome::UserClosed;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_code = Some(exit_status.cast_signed());
                        let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, error_message, .. }) => {
                        let reason = if error_message.is_empty() {
                            format!("terminated by signal {signal_name:?}")
                        } else {
                            format!("terminated by signal {signal_name:?}: {error_message}")
                        };
                        *disconnect_reason.lock() = Some(reason.clone());
                        exit_signal_reason = Some(reason);
                        let _ = control_tx.send(SessionControlEvent::Exited { code: None });
                    }
                    Some(ChannelMsg::Eof) => {
                        tracing::debug!(%session_id, "SSH channel received EOF");
                    }
                    Some(ChannelMsg::Close) | None => {
                        if let Some(reason) = exit_signal_reason {
                            return PtyLoopOutcome::ExitedBySignal(reason);
                        }
                        if exit_code.is_some() {
                            return PtyLoopOutcome::CleanExit(exit_code);
                        }
                        return PtyLoopOutcome::Dropped {
                            reason: disconnect_reason.lock().clone(),
                        };
                    }
                    Some(ChannelMsg::Failure) => {
                        tracing::warn!(%session_id, "SSH channel request failed");
                    }
                    Some(_) => {}
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(TransportCommand::Write(bytes)) => {
                        if bootstrap.has_pending_prompt_bootstrap() {
                            // User started typing before bootstrap triggered: cancel deferred
                            // injection cleanly so we never corrupt the user's command line.
                            bootstrap.cancel_pending();
                            for deferred in bootstrap.take_all_deferred() {
                                if let Err(err) = write_half.data_bytes(deferred).await {
                                    tracing::debug!(?err, "SSH deferred startup write failed");
                                    let reason = format!("write failed: {err}");
                                    *disconnect_reason.lock() = Some(reason.clone());
                                    return PtyLoopOutcome::Dropped { reason: Some(reason) };
                                }
                            }
                            if let Err(err) = write_half.data_bytes(bytes).await {
                                tracing::debug!(?err, "SSH channel write failed");
                                let reason = format!("write failed: {err}");
                                *disconnect_reason.lock() = Some(reason.clone());
                                return PtyLoopOutcome::Dropped { reason: Some(reason) };
                            }
                        } else if bootstrap.has_pending_sender() {
                            bootstrap.deferred_writes.push(bytes);
                        } else if let Err(err) = write_half.data_bytes(bytes).await {
                            tracing::debug!(?err, "SSH channel write failed");
                            let reason = format!("write failed: {err}");
                            *disconnect_reason.lock() = Some(reason.clone());
                            return PtyLoopOutcome::Dropped { reason: Some(reason) };
                        }
                    }
                    Some(TransportCommand::Resize(new_size)) => {
                        *current_size = new_size;
                        if pty_allocated
                            && let Err(err) = write_half
                                .window_change(
                                    u32::from(new_size.cols.max(1)),
                                    u32::from(new_size.rows.max(1)),
                                    u32::from(new_size.pixel_width()),
                                    u32::from(new_size.pixel_height()),
                                )
                                .await
                        {
                            tracing::debug!(?err, "SSH window_change failed");
                        }
                    }
                    Some(TransportCommand::ReconnectNow) => {
                        return PtyLoopOutcome::ManualReconnect;
                    }
                    Some(TransportCommand::TriggerWakeProbe) => {
                        if should_probe_on_wake(reconnect_policy)
                            && !probe_connection_liveness(
                                session_id,
                                live,
                                reconnect_policy,
                                control_tx,
                                "system wake",
                            )
                            .await
                        {
                            return PtyLoopOutcome::Dropped {
                                reason: Some("connection unresponsive after system wake".to_string()),
                            };
                        }
                    }
                    Some(TransportCommand::TriggerNetworkProbe) => {
                        if should_probe_on_network_change(reconnect_policy)
                            && !probe_connection_liveness(
                                session_id,
                                live,
                                reconnect_policy,
                                control_tx,
                                "network change",
                            )
                            .await
                        {
                            return PtyLoopOutcome::Dropped {
                                reason: Some(
                                    "connection unresponsive after network change".to_string(),
                                ),
                            };
                        }
                    }
                    Some(TransportCommand::CancelReconnect) => {}
                    Some(TransportCommand::Close) | None => {
                        let _ = write_half.eof().await;
                        let _ = write_half.close().await;
                        return PtyLoopOutcome::UserClosed;
                    }
                }
            }
            ev = recv_lifecycle_event(lifecycle_rx) => {
                let Some(event) = ev else {
                    continue;
                };
                let should_probe = match event {
                    SystemResumeEvent::SystemWake { .. } => should_probe_on_wake(reconnect_policy),
                    SystemResumeEvent::NetworkChanged => {
                        should_probe_on_network_change(reconnect_policy)
                    }
                };
                if should_probe {
                    let label = match event {
                        SystemResumeEvent::SystemWake { .. } => "system wake",
                        SystemResumeEvent::NetworkChanged => "network change",
                    };
                    if !probe_connection_liveness(
                        session_id,
                        live,
                        reconnect_policy,
                        control_tx,
                        label,
                    )
                    .await
                    {
                        return PtyLoopOutcome::Dropped {
                            reason: Some(format!("connection unresponsive after {label}")),
                        };
                    }
                }
            }
            () = wait_cancelled(cancel_rx) => {
                let _ = write_half.eof().await;
                let _ = write_half.close().await;
                return PtyLoopOutcome::UserClosed;
            }
        }
    }
}

async fn wait_optional_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(at) => {
            let now = Instant::now();
            if at > now {
                tokio::time::sleep(at - now).await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

async fn recv_lifecycle_event(
    rx: &mut Option<broadcast::Receiver<SystemResumeEvent>>,
) -> Option<SystemResumeEvent> {
    let Some(receiver) = rx.as_mut() else {
        std::future::pending::<()>().await;
        return None;
    };
    match receiver.recv().await {
        Ok(ev) => Some(ev),
        Err(broadcast::error::RecvError::Lagged(_)) => Some(SystemResumeEvent::NetworkChanged),
        Err(broadcast::error::RecvError::Closed) => {
            *rx = None;
            None
        }
    }
}

async fn probe_connection_liveness(
    session_id: SessionId,
    live: &LiveSshSession,
    policy: &ReconnectPolicy,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    trigger: &str,
) -> bool {
    let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::info(
        format!("Checking SSH connection after {trigger}…"),
        1_500,
    )));

    match live.ping(policy.probe_timeout()).await {
        Ok(rtt) => {
            tracing::debug!(%session_id, ?rtt, trigger, "SSH connection survived lifecycle event");
            true
        }
        Err(err) => {
            tracing::info!(%session_id, %err, trigger, "SSH liveness probe failed; entering silent reconnect");
            false
        }
    }
}

enum ReconnectOutcome {
    Reconnected {
        generation: SshHandleGeneration,
        downtime_ms: u64,
        attempts: u32,
    },
    CancelledByUser,
    TransportClosed,
    Failed(String),
}

#[allow(
    clippy::too_many_arguments,
    reason = "reconnect loop preserves full session transport state across connection epochs"
)]
async fn run_reconnect_loop(
    session_id: SessionId,
    profile: &SshProfile,
    known_hosts: &KnownHostsStore,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    jump_resolver: &Arc<dyn JumpHostResolver>,
    fido2_provider: &Arc<dyn Fido2Provider>,
    policy: &ReconnectPolicy,
    connect_timeout: Duration,
    output_tx: &mpsc::Sender<Bytes>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    disconnect_reason: &Arc<Mutex<Option<String>>>,
    remote_forwards: &Arc<RemoteForwardRegistry>,
    auth_cache: &mut SessionAuthCache,
    cmd_rx: &mut mpsc::UnboundedReceiver<TransportCommand>,
    cancel_rx: &mut watch::Receiver<bool>,
    current_size: &mut TerminalSize,
    pending_writes: &mut Vec<u8>,
    epoch: &mut u64,
    initial_detail: Option<String>,
) -> ReconnectOutcome {
    let downtime_start = Instant::now();
    let max_attempts = (policy.max_attempts > 0).then_some(policy.max_attempts);
    let mut attempt: u32 = 0;
    let mut last_detail = initial_detail;

    loop {
        attempt = attempt.saturating_add(1);
        if !policy.allows_attempt(attempt) {
            let attempts_done = attempt.saturating_sub(1);
            let reason = last_detail.unwrap_or_else(|| {
                format!("reconnect exhausted after {} attempts", policy.max_attempts)
            });
            emit_reconnect_failed(
                control_tx,
                session_id,
                &profile.host,
                attempts_done,
                max_attempts,
                &reason,
            );
            return ReconnectOutcome::Failed(reason);
        }

        let backoff = if attempt == 1 {
            Duration::from_millis(0)
        } else {
            policy.backoff_for_attempt(attempt.saturating_sub(1))
        };

        let reason_text = last_detail
            .clone()
            .unwrap_or_else(|| "connection interrupted".to_string());
        let next_retry_ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX);
        let notice = ReconnectNotice {
            session_id,
            host: profile.host.clone(),
            state: ReconnectNoticeState::Reconnecting {
                attempt,
                next_retry_ms,
                reason: reason_text.clone(),
            },
        };
        let notice_msg = notice.summary_message();
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Reconnecting { attempt },
        ));
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            SessionReconnectUpdate::Reconnecting {
                attempt,
                max_attempts,
                next_retry_ms,
                reason: Some(reason_text.clone()),
                can_cancel: true,
            }
            .into_plugin_event(SSH_TRANSPORT_ID, session_id),
        ));
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            SshPluginEvent::ReconnectNotice(notice).into_plugin_event(session_id),
        ));
        let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::info(
            notice_msg, 0,
        )));

        // Sleep with backoff while buffering terminal input, tracking resize, and honoring ReconnectNow/Cancel.
        if !backoff.is_zero() {
            let sleep = tokio::time::sleep(backoff);
            tokio::pin!(sleep);
            let mut skip_sleep = false;
            loop {
                tokio::select! {
                    () = &mut sleep => break,
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(TransportCommand::Write(bytes)) => {
                                append_bounded(pending_writes, &bytes, MAX_RECONNECT_INPUT_BUFFER);
                            }
                            Some(TransportCommand::Resize(sz)) => {
                                *current_size = sz;
                            }
                            Some(TransportCommand::ReconnectNow) => {
                                skip_sleep = true;
                                break;
                            }
                            Some(TransportCommand::CancelReconnect) => {
                                emit_reconnect_cancelled(control_tx, session_id, &profile.host);
                                return ReconnectOutcome::CancelledByUser;
                            }
                            Some(TransportCommand::Close) | None => {
                                return ReconnectOutcome::TransportClosed;
                            }
                            Some(TransportCommand::TriggerWakeProbe | TransportCommand::TriggerNetworkProbe) => {
                                // Network just came back up; accelerate retry immediately!
                                skip_sleep = true;
                                break;
                            }
                        }
                    }
                    () = wait_cancelled(cancel_rx) => {
                        return ReconnectOutcome::TransportClosed;
                    }
                }
            }
            if skip_sleep {
                tracing::debug!(%session_id, attempt, "accelerating SSH reconnect retry");
            }
            // Signal active dialing now that backoff wait has ended or been skipped.
            let _ = control_tx.send(SessionControlEvent::PluginEvent(
                SessionReconnectUpdate::Reconnecting {
                    attempt,
                    max_attempts,
                    next_retry_ms: 0,
                    reason: Some(reason_text.clone()),
                    can_cancel: true,
                }
                .into_plugin_event(SSH_TRANSPORT_ID, session_id),
            ));
        }

        if *cancel_rx.borrow() {
            return ReconnectOutcome::TransportClosed;
        }

        *disconnect_reason.lock() = None;
        let next_epoch = epoch.saturating_add(1);
        let attempt_timeout = connect_timeout.min(Duration::from_secs(10));

        // Poll `cmd_rx` concurrently while dialing so user Cancel aborts a hung TCP dial
        // immediately and keystrokes/resizes stay buffered without waiting for connect_timeout.
        let (attempt_cancel_tx, mut attempt_cancel_rx) = watch::channel(*cancel_rx.borrow());
        let attempt_result = {
            let establish_fut = establish_authenticated_generation(
                EstablishParams {
                    session_id,
                    profile,
                    known_hosts,
                    credential_store,
                    credential_policy,
                    prompts,
                    jump_resolver,
                    fido2_provider,
                    connect_timeout: attempt_timeout,
                    output_tx,
                    control_tx,
                    disconnect_reason: Arc::clone(disconnect_reason),
                    remote_forwards: Arc::clone(remote_forwards),
                    auth_cache,
                    silent_mode: true,
                    epoch: next_epoch,
                },
                &mut attempt_cancel_rx,
            );
            tokio::pin!(establish_fut);

            loop {
                tokio::select! {
                    biased;
                    res = &mut establish_fut => break res,
                    () = wait_cancelled(cancel_rx) => {
                        let _ = attempt_cancel_tx.send(true);
                        return ReconnectOutcome::TransportClosed;
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(TransportCommand::Write(bytes)) => {
                                append_bounded(pending_writes, &bytes, MAX_RECONNECT_INPUT_BUFFER);
                            }
                            Some(TransportCommand::Resize(sz)) => {
                                *current_size = sz;
                            }
                            Some(TransportCommand::CancelReconnect) => {
                                let _ = attempt_cancel_tx.send(true);
                                emit_reconnect_cancelled(control_tx, session_id, &profile.host);
                                return ReconnectOutcome::CancelledByUser;
                            }
                            Some(TransportCommand::Close) | None => {
                                let _ = attempt_cancel_tx.send(true);
                                return ReconnectOutcome::TransportClosed;
                            }
                            Some(
                                TransportCommand::ReconnectNow
                                | TransportCommand::TriggerWakeProbe
                                | TransportCommand::TriggerNetworkProbe,
                            ) => {}
                        }
                    }
                }
            }
        };

        match attempt_result {
            Ok(generation) => {
                *epoch = next_epoch;
                let downtime_ms =
                    u64::try_from(downtime_start.elapsed().as_millis()).unwrap_or(u64::MAX);
                return ReconnectOutcome::Reconnected {
                    generation,
                    downtime_ms,
                    attempts: attempt,
                };
            }
            Err(TransportError::Closed) => {
                return ReconnectOutcome::TransportClosed;
            }
            Err(err @ (TransportError::HostKeyRejected(_) | TransportError::AuthFailed(_))) => {
                // Non-recoverable without user intervention — avoid lockout loops.
                let reason = err.to_string();
                emit_reconnect_failed(
                    control_tx,
                    session_id,
                    &profile.host,
                    attempt,
                    max_attempts,
                    &reason,
                );
                return ReconnectOutcome::Failed(reason);
            }
            Err(err) => {
                tracing::warn!(%session_id, attempt, %err, "SSH reconnect attempt failed");
                last_detail = Some(err.to_string());
            }
        }
    }
}

fn emit_reconnected_notice(
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    session_id: SessionId,
    host: &str,
    downtime_ms: u64,
    attempts: u32,
) {
    let notice = ReconnectNotice {
        session_id,
        host: host.to_string(),
        state: ReconnectNoticeState::Reconnected {
            downtime_ms,
            attempts,
        },
    };
    let msg = notice.summary_message();
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SessionReconnectUpdate::Reconnected {
            downtime_ms,
            attempts,
        }
        .into_plugin_event(SSH_TRANSPORT_ID, session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SshPluginEvent::ReconnectNotice(notice).into_plugin_event(session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::success(
        msg, 3_000,
    )));
}

fn emit_reconnect_cancelled(
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    session_id: SessionId,
    host: &str,
) {
    let notice = ReconnectNotice {
        session_id,
        host: host.to_string(),
        state: ReconnectNoticeState::Cancelled,
    };
    let msg = notice.summary_message();
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SessionReconnectUpdate::Cancelled.into_plugin_event(SSH_TRANSPORT_ID, session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SshPluginEvent::ReconnectNotice(notice).into_plugin_event(session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::info(msg, 3_000)));
}

fn emit_reconnect_failed(
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    session_id: SessionId,
    host: &str,
    attempts: u32,
    max_attempts: Option<u32>,
    reason: &str,
) {
    let notice = ReconnectNotice {
        session_id,
        host: host.to_string(),
        state: ReconnectNoticeState::GaveUp {
            error: reason.to_string(),
        },
    };
    let msg = notice.summary_message();
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SessionReconnectUpdate::Failed {
            attempts,
            max_attempts,
            error: reason.to_string(),
        }
        .into_plugin_event(SSH_TRANSPORT_ID, session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SshPluginEvent::ReconnectNotice(notice).into_plugin_event(session_id),
    ));
    let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::warning(
        msg, 5_000,
    )));
}

fn append_bounded(buf: &mut Vec<u8>, data: &[u8], cap: usize) {
    if buf.len() >= cap {
        return;
    }
    let avail = cap - buf.len();
    buf.extend_from_slice(&data[..data.len().min(avail)]);
}

async fn send_output_or_cancel(
    output_tx: &mpsc::Sender<Bytes>,
    chunk: Bytes,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        biased;
        () = wait_cancelled(cancel_rx) => false,
        res = output_tx.send(chunk) => res.is_ok(),
    }
}

#[inline]
fn should_probe_on_wake(policy: &ReconnectPolicy) -> bool {
    policy.enabled && policy.reconnect_on_wake
}

#[inline]
fn should_probe_on_network_change(policy: &ReconnectPolicy) -> bool {
    policy.enabled && policy.reconnect_on_network_change
}

/// Resolves an optional proxy password from the zeroized in-session cache, OS credential store,
/// or interactive prompt (caching interactive answers in `auth_cache` for silent reconnects).
#[allow(
    clippy::too_many_arguments,
    reason = "proxy password resolution coordinates auth cache, OS store, policy, and prompt broker"
)]
async fn resolve_proxy_password(
    proxy: &ProxyConfig,
    session_id: SessionId,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    auth_cache: &mut SessionAuthCache,
    silent_mode: bool,
) -> Result<Option<SecretString>, TransportError> {
    if !proxy.auth_required {
        return Ok(None);
    }
    let Some(username) = proxy.username.as_deref().filter(|u| !u.trim().is_empty()) else {
        return Ok(None);
    };

    if let Some(cached) = auth_cache.get_proxy_password(proxy) {
        return Ok(Some(cached.clone()));
    }

    let cred_key = CredentialKey::proxy_password(&proxy.host, proxy.port, username);
    if credential_policy.enabled {
        let opts = CredentialReadOptions::for_key(
            &cred_key,
            !silent_mode && credential_policy.require_os_verification,
        );
        if let Ok(Some(secret)) = credential_store.get(&cred_key, &opts).await {
            auth_cache.set_proxy_password(proxy, secret.clone());
            return Ok(Some(secret));
        }
    }

    if silent_mode {
        return Ok(None);
    }

    let can_save = credential_policy.enabled && credential_store.probe_status().await.available;
    let resp = prompts
        .request_auth_with_options(
            control_tx,
            session_id,
            proxy.host.clone(),
            proxy.port,
            username.to_string(),
            AuthPromptKind::Password,
            can_save,
            Some(format!("Proxy authentication ({:?})", proxy.kind)),
        )
        .await?;

    match resp {
        AuthResponse::Cancel => Err(TransportError::Closed),
        AuthResponse::Submit(pw) => {
            let secret = SecretString::new(pw);
            auth_cache.set_proxy_password(proxy, secret.clone());
            Ok(Some(secret))
        }
        AuthResponse::SubmitAndSave(pw) => {
            let secret = SecretString::new(pw);
            if can_save {
                store_credential_with_warning(
                    session_id,
                    &proxy.host,
                    credential_store,
                    &cred_key,
                    &secret,
                    control_tx,
                )
                .await;
            }
            auth_cache.set_proxy_password(proxy, secret.clone());
            Ok(Some(secret))
        }
    }
}

/// Establishes and authenticates a complete SSH generation (outer TCP/HTTP CONNECT/SOCKS5 proxy
/// -> 0..N chained `ProxyJump` hops via `direct-tcpip` -> target host), honoring OpenSSH
/// `ConnectionAttempts` bounded retries (`1..=10`) on initial connection refusal/timeout.
///
/// Any intermediate handles opened before a failure or cancellation are cleanly disconnected in
/// LIFO order.
pub(crate) async fn establish_authenticated_generation(
    params: EstablishParams<'_>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<SshHandleGeneration, TransportError> {
    let max_attempts = if params.silent_mode {
        1
    } else {
        params.profile.effective_connection_attempts()
    };

    for attempt in 1..=max_attempts {
        if *cancel_rx.borrow() {
            return Err(TransportError::Closed);
        }
        let attempt_params = EstablishParams {
            session_id: params.session_id,
            profile: params.profile,
            known_hosts: params.known_hosts,
            credential_store: params.credential_store,
            credential_policy: params.credential_policy,
            prompts: params.prompts,
            jump_resolver: params.jump_resolver,
            fido2_provider: params.fido2_provider,
            connect_timeout: params.connect_timeout,
            output_tx: params.output_tx,
            control_tx: params.control_tx,
            disconnect_reason: Arc::clone(&params.disconnect_reason),
            remote_forwards: Arc::clone(&params.remote_forwards),
            auth_cache: params.auth_cache,
            silent_mode: params.silent_mode,
            epoch: params.epoch,
        };
        match establish_authenticated_generation_once(attempt_params, cancel_rx).await {
            Ok(generation) => return Ok(generation),
            Err(
                err @ (TransportError::Closed
                | TransportError::HostKeyRejected(_)
                | TransportError::AuthFailed(_)
                | TransportError::Unsupported(_)),
            ) => return Err(err),
            Err(err) if attempt < max_attempts => {
                tracing::warn!(
                    session_id = %params.session_id,
                    host = %params.profile.host,
                    port = params.profile.port,
                    attempt,
                    max_attempts,
                    %err,
                    "SSH initial connection attempt failed; retrying"
                );
                tokio::select! {
                    () = tokio::time::sleep(CONNECTION_ATTEMPT_RETRY_DELAY) => {}
                    () = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
                }
            }
            Err(err) => return Err(err),
        }
    }

    Err(TransportError::ConnectionFailed(
        "SSH connection attempts exhausted".to_string(),
    ))
}

/// Runs `russh::client::connect_stream` under a `ConnectTimeout` deadline that pauses while
/// `PawshClientHandler::check_server_key` is awaiting an interactive host-key prompt
/// (`prompt_active_rx == true`), and aborts immediately on `cancel_rx`.
async fn connect_stream_with_prompt_aware_timeout(
    config: Arc<RusshConfig>,
    stream: SshByteStream,
    handler: PawshClientHandler,
    timeout: Duration,
    mut prompt_active_rx: watch::Receiver<bool>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Handle<PawshClientHandler>, TransportError> {
    let host = handler.host.clone();
    let port = handler.port;
    let connect_fut = client::connect_stream(config, stream, handler);
    tokio::pin!(connect_fut);

    let mut remaining = timeout;
    loop {
        if *prompt_active_rx.borrow_and_update() {
            tokio::select! {
                res = &mut connect_fut => return res.map_err(TransportError::from),
                _ = prompt_active_rx.changed() => {}
                () = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
            }
        } else {
            let started = Instant::now();
            let sleep = tokio::time::sleep(remaining);
            tokio::pin!(sleep);
            tokio::select! {
                biased;
                res = &mut connect_fut => return res.map_err(TransportError::from),
                () = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
                changed = prompt_active_rx.changed() => {
                    remaining = remaining.saturating_sub(started.elapsed());
                    if changed.is_err() && remaining.is_zero() {
                        return Err(TransportError::ConnectionFailed(format!(
                            "SSH handshake to {host}:{port} timed out after {}s",
                            timeout.as_secs()
                        )));
                    }
                }
                () = &mut sleep => {
                    if *prompt_active_rx.borrow_and_update() {
                        continue;
                    }
                    return Err(TransportError::ConnectionFailed(format!(
                        "SSH handshake to {host}:{port} timed out after {}s",
                        timeout.as_secs()
                    )));
                }
            }
        }
    }
}

async fn establish_authenticated_generation_once(
    params: EstablishParams<'_>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<SshHandleGeneration, TransportError> {
    let EstablishParams {
        session_id,
        profile,
        known_hosts,
        credential_store,
        credential_policy,
        prompts,
        jump_resolver,
        fido2_provider,
        connect_timeout,
        output_tx,
        control_tx,
        disconnect_reason,
        remote_forwards,
        auth_cache,
        silent_mode,
        epoch,
    } = params;

    let jump_profiles = resolve_jump_chain(profile, jump_resolver.as_ref())?;
    let mut jump_handles: Vec<Handle<PawshClientHandler>> = Vec::with_capacity(jump_profiles.len());

    // Step 1: Dial & authenticate each jump hop in outer-to-inner order.
    for (idx, hop_profile) in jump_profiles.iter().enumerate() {
        let hop_timeout = hop_profile.effective_connect_timeout(connect_timeout);
        let hop_known_hosts = known_hosts.for_profile(hop_profile);

        let stream: SshByteStream = if idx == 0 {
            if let Some(proxy_cmd) = hop_profile
                .proxy_command
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
            {
                match ProxyCommandStream::spawn(
                    proxy_cmd,
                    &hop_profile.host,
                    hop_profile.port,
                    &hop_profile.username,
                    hop_profile.ssh_config_alias.as_deref(),
                ) {
                    Ok(proc_stream) => SshByteStream::ProxyCommand(Box::new(proc_stream)),
                    Err(e) => {
                        disconnect_handles_lifo(&jump_handles).await;
                        return Err(e);
                    }
                }
            } else {
                let proxy_cfg = hop_profile.proxy.as_ref().or(profile.proxy.as_ref());
                let proxy_pw = if let Some(pc) = proxy_cfg {
                    resolve_proxy_password(
                        pc,
                        session_id,
                        credential_store,
                        credential_policy,
                        prompts,
                        control_tx,
                        auth_cache,
                        silent_mode,
                    )
                    .await?
                } else {
                    None
                };
                tokio::select! {
                    res = dial_with_proxy(
                        &hop_profile.host,
                        hop_profile.port,
                        proxy_cfg,
                        proxy_pw.as_ref(),
                        hop_timeout,
                    ) => match res {
                        Ok(s) => s,
                        Err(e) => {
                            disconnect_handles_lifo(&jump_handles).await;
                            return Err(e);
                        }
                    },
                    () = wait_cancelled(cancel_rx) => {
                        disconnect_handles_lifo(&jump_handles).await;
                        return Err(TransportError::Closed);
                    }
                }
            }
        } else {
            let prev = jump_handles.last().expect("previous jump handle exists");
            let direct = tokio::select! {
                res = tokio::time::timeout(
                    hop_timeout,
                    prev.channel_open_direct_tcpip(
                        &hop_profile.host,
                        u32::from(hop_profile.port),
                        "127.0.0.1",
                        0,
                    ),
                ) => match res {
                    Ok(Ok(ch)) => ch,
                    Ok(Err(err)) => {
                        disconnect_handles_lifo(&jump_handles).await;
                        return Err(TransportError::ConnectionFailed(format!(
                            "ProxyJump direct-tcpip to {}:{} failed: {err}",
                            hop_profile.host, hop_profile.port
                        )));
                    }
                    Err(_elapsed) => {
                        disconnect_handles_lifo(&jump_handles).await;
                        return Err(TransportError::ConnectionFailed(format!(
                            "ProxyJump direct-tcpip to {}:{} timed out after {}s",
                            hop_profile.host,
                            hop_profile.port,
                            hop_timeout.as_secs()
                        )));
                    }
                },
                () = wait_cancelled(cancel_rx) => {
                    disconnect_handles_lifo(&jump_handles).await;
                    return Err(TransportError::Closed);
                }
            };
            SshByteStream::Channel(direct.into_stream())
        };

        let (hop_prompt_tx, hop_prompt_rx) = watch::channel(false);
        let hop_handler = PawshClientHandler {
            session_id,
            host: hop_profile.host.clone(),
            port: hop_profile.port,
            username: hop_profile.username.clone(),
            jump_host: None,
            forward_agent: false,
            agent_preference: hop_profile.agent.clone(),
            known_hosts: hop_known_hosts.clone(),
            prompts: Arc::clone(prompts),
            output_tx: output_tx.clone(),
            control_tx: control_tx.clone(),
            disconnect_reason: Arc::new(Mutex::new(None)),
            remote_forwards: Arc::new(RemoteForwardRegistry::new()),
            x11_forwarding: None,
            silent_banner: true,
            prompt_active_tx: Some(hop_prompt_tx),
            connection_info: None,
        };

        let hop_config = tokio::select! {
            cfg = build_russh_config(hop_profile, &hop_known_hosts) => cfg,
            () = wait_cancelled(cancel_rx) => {
                disconnect_handles_lifo(&jump_handles).await;
                return Err(TransportError::Closed);
            }
        };

        let mut hop_handle = match connect_stream_with_prompt_aware_timeout(
            hop_config,
            stream,
            hop_handler,
            hop_timeout,
            hop_prompt_rx,
            cancel_rx,
        )
        .await
        {
            Ok(h) => h,
            Err(err) => {
                disconnect_handles_lifo(&jump_handles).await;
                return Err(err);
            }
        };

        if !silent_mode {
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Authenticating,
            ));
        }

        let auth_res = tokio::select! {
            res = authenticate_handle(
                &mut hop_handle,
                session_id,
                hop_profile,
                credential_store,
                credential_policy,
                prompts,
                fido2_provider,
                auth_cache,
                silent_mode,
                control_tx,
            ) => res,
            () = wait_cancelled(cancel_rx) => {
                let _ = hop_handle
                    .disconnect(Disconnect::AuthCancelledByUser, "cancelled", "en")
                    .await;
                disconnect_handles_lifo(&jump_handles).await;
                return Err(TransportError::Closed);
            }
        };
        if let Err(err) = auth_res {
            let _ = hop_handle
                .disconnect(Disconnect::AuthCancelledByUser, "auth failed", "en")
                .await;
            disconnect_handles_lifo(&jump_handles).await;
            return Err(err);
        }

        jump_handles.push(hop_handle);
    }

    // Step 2: Dial target host (via jump handle, ProxyCommand subprocess, or direct/proxy TCP).
    let target_timeout = profile.effective_connect_timeout(connect_timeout);
    let target_known_hosts = known_hosts.for_profile(profile);

    let target_stream: SshByteStream = if let Some(last_jump) = jump_handles.last() {
        let direct = tokio::select! {
            res = tokio::time::timeout(
                target_timeout,
                last_jump.channel_open_direct_tcpip(
                    &profile.host,
                    u32::from(profile.port),
                    "127.0.0.1",
                    0,
                ),
            ) => match res {
                Ok(Ok(ch)) => ch,
                Ok(Err(err)) => {
                    disconnect_handles_lifo(&jump_handles).await;
                    return Err(TransportError::ConnectionFailed(format!(
                        "ProxyJump direct-tcpip to {}:{} failed: {err}",
                        profile.host, profile.port
                    )));
                }
                Err(_elapsed) => {
                    disconnect_handles_lifo(&jump_handles).await;
                    return Err(TransportError::ConnectionFailed(format!(
                        "ProxyJump direct-tcpip to {}:{} timed out after {}s",
                        profile.host,
                        profile.port,
                        target_timeout.as_secs()
                    )));
                }
            },
            () = wait_cancelled(cancel_rx) => {
                disconnect_handles_lifo(&jump_handles).await;
                return Err(TransportError::Closed);
            }
        };
        SshByteStream::Channel(direct.into_stream())
    } else if let Some(proxy_cmd) = profile
        .proxy_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
    {
        let proc_stream = ProxyCommandStream::spawn(
            proxy_cmd,
            &profile.host,
            profile.port,
            &profile.username,
            profile.ssh_config_alias.as_deref(),
        )?;
        SshByteStream::ProxyCommand(Box::new(proc_stream))
    } else {
        let proxy_pw = if let Some(ref pc) = profile.proxy {
            resolve_proxy_password(
                pc,
                session_id,
                credential_store,
                credential_policy,
                prompts,
                control_tx,
                auth_cache,
                silent_mode,
            )
            .await?
        } else {
            None
        };
        tokio::select! {
            res = dial_with_proxy(
                &profile.host,
                profile.port,
                profile.proxy.as_ref(),
                proxy_pw.as_ref(),
                target_timeout,
            ) => res?,
            () = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        }
    };

    let x11_forwarding = if profile.forward_x11 {
        let resolved = tokio::select! {
            cfg = X11ForwardingConfig::resolve_async(
                None,
                profile.forward_x11_trusted,
                profile.forward_x11_timeout,
            ) => cfg,
            () = wait_cancelled(cancel_rx) => {
                disconnect_handles_lifo(&jump_handles).await;
                return Err(TransportError::Closed);
            }
        };
        resolved.map(Arc::new)
    } else {
        None
    };

    let target_connection_info = Arc::new(parking_lot::RwLock::new(None));
    let (target_prompt_tx, target_prompt_rx) = watch::channel(false);
    let target_handler = PawshClientHandler {
        session_id,
        host: profile.host.clone(),
        port: profile.port,
        username: profile.username.clone(),
        jump_host: profile.jump_host.clone(),
        forward_agent: profile.forward_agent,
        agent_preference: profile.agent.clone(),
        known_hosts: target_known_hosts.clone(),
        prompts: Arc::clone(prompts),
        output_tx: output_tx.clone(),
        control_tx: control_tx.clone(),
        disconnect_reason,
        remote_forwards,
        x11_forwarding: x11_forwarding.clone(),
        silent_banner: silent_mode,
        prompt_active_tx: Some(target_prompt_tx),
        connection_info: Some(Arc::clone(&target_connection_info)),
    };

    let target_config = tokio::select! {
        cfg = build_russh_config(profile, &target_known_hosts) => cfg,
        () = wait_cancelled(cancel_rx) => {
            disconnect_handles_lifo(&jump_handles).await;
            return Err(TransportError::Closed);
        }
    };

    let mut target_handle = match connect_stream_with_prompt_aware_timeout(
        target_config,
        target_stream,
        target_handler,
        target_timeout,
        target_prompt_rx,
        cancel_rx,
    )
    .await
    {
        Ok(h) => h,
        Err(err) => {
            disconnect_handles_lifo(&jump_handles).await;
            return Err(err);
        }
    };

    if !silent_mode {
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Authenticating,
        ));
    }

    let auth_res = tokio::select! {
        res = authenticate_handle(
            &mut target_handle,
            session_id,
            profile,
            credential_store,
            credential_policy,
            prompts,
            fido2_provider,
            auth_cache,
            silent_mode,
            control_tx,
        ) => res,
        () = wait_cancelled(cancel_rx) => {
            let _ = target_handle
                .disconnect(Disconnect::AuthCancelledByUser, "cancelled", "en")
                .await;
            disconnect_handles_lifo(&jump_handles).await;
            return Err(TransportError::Closed);
        }
    };
    if let Err(err) = auth_res {
        let _ = target_handle
            .disconnect(Disconnect::AuthCancelledByUser, "auth failed", "en")
            .await;
        disconnect_handles_lifo(&jump_handles).await;
        return Err(err);
    }

    Ok(SshHandleGeneration::new(
        epoch,
        target_handle,
        jump_handles,
        x11_forwarding,
        target_connection_info,
    ))
}

async fn disconnect_handles_lifo(handles: &[Handle<PawshClientHandler>]) {
    for h in handles.iter().rev() {
        let _ = h
            .disconnect(Disconnect::ByApplication, "connection aborted", "en")
            .await;
    }
}

async fn build_russh_config(
    profile: &SshProfile,
    known_hosts: &KnownHostsStore,
) -> Arc<RusshConfig> {
    let keepalive_interval = profile
        .keepalive_interval_secs
        .filter(|&secs| secs > 0)
        .map(Duration::from_secs);
    let keepalive_max = profile.keepalive_max.unwrap_or(3).max(1);

    let has_cert_authority = known_hosts
        .has_cert_authority_for_async(&profile.host, profile.port)
        .await;
    let preferred = build_preferred_algorithms(profile, has_cert_authority);

    if profile.legacy_compatibility {
        tracing::warn!(
            host = %profile.host,
            port = profile.port,
            "SSH legacy compatibility mode enabled (weak SHA-1 / DH-group1 / AES-CBC algorithms allowed)"
        );
    }

    let mut config = RusshConfig::default();
    config.client_id = SshId::Standard(Cow::Borrowed(concat!(
        "SSH-2.0-Pawsh_",
        env!("CARGO_PKG_VERSION")
    )));
    config.keepalive_interval = keepalive_interval;
    config.keepalive_max = keepalive_max;
    config.nodelay = true;
    config.preferred = preferred;
    Arc::new(config)
}

async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
}

/// Parses the first hop of an OpenSSH `ProxyJump` target (`[user@]host[:port]` or `[user@][ipv6]:port`).
#[cfg(test)]
pub(super) fn parse_jump_spec(spec: &str, default_user: &str) -> (String, String, u16) {
    let hops = crate::transport::jump::parse_jump_chain(spec).unwrap_or_default();
    if let Some(first) = hops.first() {
        return (
            first
                .explicit_user
                .clone()
                .unwrap_or_else(|| default_user.to_string()),
            first.raw_host.clone(),
            first.explicit_port.unwrap_or(22),
        );
    }
    (default_user.to_string(), spec.to_string(), 22)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_jump_specs() {
        assert_eq!(
            parse_jump_spec("bastion.example.com", "alice"),
            ("alice".into(), "bastion.example.com".into(), 22)
        );
        assert_eq!(
            parse_jump_spec("jump@bastion.example.com:2222", "alice"),
            ("jump".into(), "bastion.example.com".into(), 2222)
        );
        assert_eq!(
            parse_jump_spec("ops@[::1]:2200,hop2", "alice"),
            ("ops".into(), "::1".into(), 2200)
        );
    }

    #[tokio::test]
    async fn bounded_output_sender_unblocks_immediately_on_cancel() {
        let (tx, _rx) = mpsc::channel::<Bytes>(1);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);

        assert!(send_output_or_cancel(&tx, Bytes::from_static(b"first"), &mut cancel_rx).await);

        let blocked = tokio::spawn(async move {
            send_output_or_cancel(&tx, Bytes::from_static(b"second"), &mut cancel_rx).await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !blocked.is_finished(),
            "bounded channel should apply backpressure"
        );

        cancel_tx.send(true).unwrap();
        let sent = tokio::time::timeout(Duration::from_secs(1), blocked)
            .await
            .expect("cancel must unblock backpressured send")
            .unwrap();
        assert!(!sent);
    }

    #[test]
    fn wake_and_network_probe_guards_respect_reconnect_policy() {
        let disabled = ReconnectPolicy::disabled();
        assert!(!should_probe_on_wake(&disabled));
        assert!(!should_probe_on_network_change(&disabled));

        let enabled_no_wake = ReconnectPolicy {
            enabled: true,
            reconnect_on_wake: false,
            reconnect_on_network_change: true,
            ..ReconnectPolicy::default()
        };
        assert!(!should_probe_on_wake(&enabled_no_wake));
        assert!(should_probe_on_network_change(&enabled_no_wake));

        let enabled_no_net = ReconnectPolicy {
            enabled: true,
            reconnect_on_wake: true,
            reconnect_on_network_change: false,
            ..ReconnectPolicy::default()
        };
        assert!(should_probe_on_wake(&enabled_no_net));
        assert!(!should_probe_on_network_change(&enabled_no_net));
    }

    #[tokio::test]
    async fn resolve_proxy_password_caches_unsaved_interactive_secret_for_silent_reconnect() {
        let proxy = ProxyConfig {
            kind: crate::types::ProxyKind::Socks5,
            host: "proxy.corp.local".into(),
            port: 1080,
            username: Some("puser".into()),
            auth_required: true,
        };
        let sid = SessionId::new();
        let store: Arc<dyn CredentialStore> =
            Arc::new(crate::credentials::InMemoryCredentialStore::new());
        let prompts = Arc::new(SshPromptBroker::new());
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let mut cache = SessionAuthCache::default();
        let disabled_cred = CredentialPolicy {
            enabled: false,
            require_os_verification: false,
        };

        // Respond to interactive prompt with unsaved Submit("proxy-pw-1").
        let prompts_clone = Arc::clone(&prompts);
        let responder = tokio::spawn(async move {
            if let Some(SessionControlEvent::PluginEvent(ev)) = ctrl_rx.recv().await
                && let Some(SshPluginEvent::AuthChallenge(prompt)) =
                    SshPluginEvent::from_plugin_event(&ev)
            {
                prompts_clone
                    .resolve_auth(prompt.request_id, AuthResponse::Submit("proxy-pw-1".into()))
                    .unwrap();
            }
        });

        let first = resolve_proxy_password(
            &proxy,
            sid,
            &store,
            disabled_cred,
            &prompts,
            &ctrl_tx,
            &mut cache,
            false,
        )
        .await
        .unwrap()
        .expect("interactive proxy password returned");
        responder.await.unwrap();
        assert_eq!(first.expose(), "proxy-pw-1");

        // Silent reconnect reuses the cached proxy password without prompting.
        let silent = resolve_proxy_password(
            &proxy,
            sid,
            &store,
            disabled_cred,
            &prompts,
            &ctrl_tx,
            &mut cache,
            true,
        )
        .await
        .unwrap()
        .expect("silent reconnect must retrieve cached proxy password");
        assert_eq!(silent.expose(), "proxy-pw-1");
    }

    #[tokio::test]
    async fn resolve_proxy_password_surfaces_warning_when_keychain_save_fails() {
        struct FailingSaveStore;

        #[async_trait::async_trait]
        impl CredentialStore for FailingSaveStore {
            fn backend_name(&self) -> &'static str {
                "Test Keychain"
            }

            fn backend_kind(&self) -> crate::credentials::CredentialBackendKind {
                crate::credentials::CredentialBackendKind::InMemory
            }

            async fn probe_status(&self) -> crate::credentials::VaultStatus {
                crate::credentials::VaultStatus {
                    backend: crate::credentials::CredentialBackendKind::InMemory,
                    display_name: "Test Keychain".to_string(),
                    detail: String::new(),
                    available: true,
                    user_verification_available: false,
                }
            }

            async fn has(
                &self,
                _key: &CredentialKey,
            ) -> Result<bool, crate::credentials::CredentialError> {
                Ok(false)
            }

            async fn store(
                &self,
                _key: &CredentialKey,
                _secret: &SecretString,
            ) -> Result<(), crate::credentials::CredentialError> {
                Err(crate::credentials::CredentialError::Backend(
                    "keychain locked".to_string(),
                ))
            }

            async fn get(
                &self,
                _key: &CredentialKey,
                _options: &CredentialReadOptions,
            ) -> Result<Option<SecretString>, crate::credentials::CredentialError> {
                Ok(None)
            }

            async fn delete(
                &self,
                _key: &CredentialKey,
            ) -> Result<(), crate::credentials::CredentialError> {
                Ok(())
            }
        }

        let proxy = ProxyConfig {
            kind: crate::types::ProxyKind::HttpConnect,
            host: "proxy.fail.local".into(),
            port: 8080,
            username: Some("alice".into()),
            auth_required: true,
        };
        let sid = SessionId::new();
        let store: Arc<dyn CredentialStore> = Arc::new(FailingSaveStore);
        let prompts = Arc::new(SshPromptBroker::new());
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let mut cache = SessionAuthCache::default();
        let enabled_cred = CredentialPolicy {
            enabled: true,
            require_os_verification: false,
        };

        let prompts_clone = Arc::clone(&prompts);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let responder = tokio::spawn(async move {
            let mut saw_warning_event = false;
            let mut saw_warning_notice = false;
            while let Some(ev) = ctrl_rx.recv().await {
                match ev {
                    SessionControlEvent::PluginEvent(pe) => {
                        match SshPluginEvent::from_plugin_event(&pe) {
                            Some(SshPluginEvent::AuthChallenge(prompt)) => {
                                prompts_clone
                                    .resolve_auth(
                                        prompt.request_id,
                                        AuthResponse::SubmitAndSave("proxy-secret".into()),
                                    )
                                    .unwrap();
                            }
                            Some(SshPluginEvent::SessionWarning(w)) => {
                                if matches!(
                                    w.kind,
                                    SshSessionWarningKind::CredentialSaveFailed { ref backend, ref detail }
                                        if backend == "Test Keychain" && detail.contains("keychain locked")
                                ) {
                                    saw_warning_event = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    SessionControlEvent::Notice(notice)
                        if notice.level == pawsh_core::NoticeLevel::Warning
                            && notice.message.contains("keychain locked") =>
                    {
                        saw_warning_notice = true;
                    }
                    _ => {}
                }
                if saw_warning_event && saw_warning_notice {
                    break;
                }
            }
            let _ = done_tx.send((saw_warning_event, saw_warning_notice));
        });

        let secret = resolve_proxy_password(
            &proxy,
            sid,
            &store,
            enabled_cred,
            &prompts,
            &ctrl_tx,
            &mut cache,
            false,
        )
        .await
        .unwrap()
        .expect("proxy password still returned even if save fails");
        assert_eq!(secret.expose(), "proxy-secret");

        let (saw_event, saw_notice) = tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .expect("expected credential save failure warning")
            .unwrap();
        responder.await.unwrap();
        assert!(saw_event);
        assert!(saw_notice);
    }
}
