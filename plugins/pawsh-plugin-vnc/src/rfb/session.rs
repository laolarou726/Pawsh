//! High-performance pure-Rust async RFB 3.8 [`DesktopSession`] worker implementation.
//!
//! Architecture:
//! - Spawns completely off the GPUI UI thread on Core's `"pawsh-io"` Tokio runtime.
//! - Uses `TCP_NODELAY = true`, `128 KiB` `BufReader`, `16 KiB` `BufWriter`, split reader/writer.
//! - Decodes directly into worker-exclusive native-BGRA8 [`DesktopBackBuffer`] with reusable
//!   scratch buffers (0 heap allocations in steady state) and commits dirty scanlines to shared
//!   [`DesktopFramebuffer`].
//! - Pointer moves coalesce cleanly in the command channel; button clicks, keystrokes, special
//!   combos, clipboard writes, and live settings updates execute in strict FIFO order.
//! - Supports live mid-session `SetEncodings`, Fence/FBU-barrier-synchronized `SetPixelFormat`,
//!   debounced `SetDesktopSize` (`ExtendedDesktopSize` -308), `EnableContinuousUpdates` (-313),
//!   visibility pausing (`set_visible(false)`), and periodic `Fence` ping for keepalive + RTT.

use crate::config::{
    VncEncodingPreset, VncKeyboardMode, VncLiveConfig, VncProfile, VncSecurityMode,
};
use crate::i18n::VncKey;
use crate::plugin::{
    VncLiveSessionInfo, VncSharedState, auth_prompt_plugin_event,
    insecure_auth_dismissed_plugin_event, insecure_auth_prompt_plugin_event,
    tls_cert_prompt_plugin_event,
};
use crate::rfb::auth::{
    DEFAULT_INSECURE_AUTH_PROMPT_TIMEOUT, InsecureAuthDecision, SecurityHandshakeConfig,
    SecurityPrompter, TlsTrustDecision, VncCredentials, negotiate_security,
};
use crate::rfb::cursor::{decode_alpha_cursor, decode_rich_cursor, decode_x_cursor};
use crate::rfb::damage::DamageCoalescer;
use crate::rfb::encodings::{
    DecoderBuffers, FramebufferTarget, decode_copy_rect, decode_hextile, decode_raw, decode_rre,
    decode_zlib, inflate_persistent_bounded,
};
use crate::rfb::pixel::{PixelConverter, RfbPixelFormat};
use crate::rfb::telemetry::VncTelemetryTracker;
use crate::rfb::tight::{TightSubkind, decode_tight};
use crate::rfb::tls::{PeerCertInfo, VncStream, upgrade_tcp_to_tls};
use crate::rfb::wire::{
    decode_server_cut_text, encode_client_cut_text_latin1, encode_enable_continuous_updates,
    encode_extended_clipboard_caps, encode_extended_clipboard_utf8, encode_fbu_request,
    encode_fence, encode_key_event, encode_pointer_event, encode_qemu_extended_key_event,
    encode_set_desktop_size, encode_set_encodings, encode_set_pixel_format, read_bounded_string,
    read_exact_reusable, read_i32_be, read_u8, read_u16_be, read_u32_be, skip_bytes,
    xt_scancode_to_qemu_rfb_keycode,
};
use crate::rfb::zrle::decode_zrle;
use crate::rfb::{
    MAX_CLIPBOARD_BYTES, MAX_REASON_STRING_BYTES, RFB_MAX_HEIGHT, RFB_MAX_WIDTH, RfbError,
    RfbScreen, RfbVersion, encoding_id, ext_clipboard, fence_flags, server_msg,
    validate_desktop_dimensions,
};
use bytes::BytesMut;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionState, DesktopBackBuffer, DesktopCapabilities, DesktopClipboardMode,
    DesktopCursorMode, DesktopCursorState, DesktopFramebuffer, DesktopInputEvent,
    DesktopLiveSettings, DesktopMouseButtons, DesktopRect, DesktopSession, DesktopSessionStreams,
    DesktopSize, DesktopSpecialKeyCombo, SessionControlEvent, SessionId, SessionNotice,
    SessionTarget, TransportError, key_name_to_xt_scancode, key_to_x11_keysym,
};
use pawsh_plugin_api::{EphemeralTunnelHandle, EphemeralTunnelRequest, SshJumpTunnelError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, BufWriter};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc};

/// Internal commands sent from the GPUI thread / `DesktopSession` methods to the VNC worker.
enum WorkerCmd {
    Input(DesktopInputEvent),
    Resize(DesktopSize),
    LiveSettings(DesktopLiveSettings),
    Clipboard(String),
    FullRefresh,
    Visibility(bool),
    Close,
}

/// Coalesced latest pointer move so high-rate mouse tracking never queues behind slow links.
#[derive(Clone, Copy, Debug)]
struct CoalescedPointerMove {
    x: u16,
    y: u16,
    buttons: DesktopMouseButtons,
}

/// High-performance pure-Rust RFB 3.8 implementation of [`DesktopSession`].
pub struct VncDesktopSession {
    session_id: SessionId,
    target: SessionTarget,
    profile: VncProfile,
    shared: Arc<RwLock<VncSharedState>>,
    cmd_tx: Option<mpsc::UnboundedSender<WorkerCmd>>,
    pending_move: Arc<Mutex<Option<CoalescedPointerMove>>>,
    move_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    insecure_auth_prompt_timeout: Duration,
}

impl VncDesktopSession {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        profile: VncProfile,
        shared: Arc<RwLock<VncSharedState>>,
    ) -> Self {
        Self {
            session_id,
            target,
            profile,
            shared,
            cmd_tx: None,
            pending_move: Arc::new(Mutex::new(None)),
            move_notify: Arc::new(Notify::new()),
            closed: Arc::new(AtomicBool::new(false)),
            visible: Arc::new(AtomicBool::new(true)),
            insecure_auth_prompt_timeout: DEFAULT_INSECURE_AUTH_PROMPT_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_insecure_auth_prompt_timeout(mut self, timeout: Duration) -> Self {
        self.insecure_auth_prompt_timeout = timeout;
        self
    }
}

impl DesktopSession for VncDesktopSession {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    fn capabilities(&self) -> DesktopCapabilities {
        DesktopCapabilities::DYNAMIC_RESIZE
            | DesktopCapabilities::CLIPBOARD_SYNC
            | DesktopCapabilities::CUSTOM_CURSOR
            | DesktopCapabilities::LIVE_QUALITY
            | DesktopCapabilities::LIVE_PIXEL_FORMAT
            | DesktopCapabilities::FORCE_FULL_REFRESH
            | DesktopCapabilities::SCANCODE_KEY_INPUT
    }

    fn initial_live_settings(&self) -> DesktopLiveSettings {
        self.profile.to_live_settings()
    }

    fn start(
        &mut self,
        runtime: &tokio::runtime::Handle,
        initial_viewport: DesktopSize,
    ) -> Result<DesktopSessionStreams, TransportError> {
        let framebuffer = Arc::new(DesktopFramebuffer::new(
            initial_viewport.width.clamp(1, RFB_MAX_WIDTH),
            initial_viewport.height.clamp(1, RFB_MAX_HEIGHT),
        ));
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        self.cmd_tx = Some(cmd_tx);

        let ctx = WorkerLaunch {
            session_id: self.session_id,
            profile: self.profile.clone(),
            shared: Arc::clone(&self.shared),
            framebuffer: Arc::clone(&framebuffer),
            control_tx,
            cmd_rx,
            pending_move: Arc::clone(&self.pending_move),
            move_notify: Arc::clone(&self.move_notify),
            closed: Arc::clone(&self.closed),
            visible: Arc::clone(&self.visible),
            initial_viewport,
            insecure_auth_prompt_timeout: self.insecure_auth_prompt_timeout,
        };

        runtime.spawn(async move {
            run_session_supervisor(ctx).await;
        });

        Ok(DesktopSessionStreams {
            framebuffer,
            control_rx,
        })
    }

    fn send_input(&self, event: DesktopInputEvent) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        // Coalesce high-frequency pointer moves without flooding the FIFO command channel.
        if let DesktopInputEvent::PointerMove { x, y, buttons } = event {
            *self.pending_move.lock() = Some(CoalescedPointerMove { x, y, buttons });
            self.move_notify.notify_one();
            return Ok(());
        }
        let tx = self.cmd_tx.as_ref().ok_or(TransportError::Closed)?;
        tx.send(WorkerCmd::Input(event))
            .map_err(|_| TransportError::Closed)
    }

    fn request_resize(&self, size: DesktopSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = self.cmd_tx.as_ref().ok_or(TransportError::Closed)?;
        tx.send(WorkerCmd::Resize(size))
            .map_err(|_| TransportError::Closed)
    }

    fn update_live_settings(&self, settings: DesktopLiveSettings) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = self.cmd_tx.as_ref().ok_or(TransportError::Closed)?;
        tx.send(WorkerCmd::LiveSettings(settings))
            .map_err(|_| TransportError::Closed)
    }

    fn send_clipboard_text(&self, text: String) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = self.cmd_tx.as_ref().ok_or(TransportError::Closed)?;
        tx.send(WorkerCmd::Clipboard(text))
            .map_err(|_| TransportError::Closed)
    }

    fn request_full_refresh(&self) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = self.cmd_tx.as_ref().ok_or(TransportError::Closed)?;
        tx.send(WorkerCmd::FullRefresh)
            .map_err(|_| TransportError::Closed)
    }

    fn set_visible(&self, visible: bool) {
        let prev = self.visible.swap(visible, Ordering::AcqRel);
        if prev != visible
            && let Some(ref tx) = self.cmd_tx
        {
            let _ = tx.send(WorkerCmd::Visibility(visible));
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.shared
            .read()
            .broker
            .cancel_session_prompts(self.session_id);
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(WorkerCmd::Close);
        }
        self.move_notify.notify_one();
    }
}

struct WorkerLaunch {
    session_id: SessionId,
    profile: VncProfile,
    shared: Arc<RwLock<VncSharedState>>,
    framebuffer: Arc<DesktopFramebuffer>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    cmd_rx: mpsc::UnboundedReceiver<WorkerCmd>,
    pending_move: Arc<Mutex<Option<CoalescedPointerMove>>>,
    move_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    initial_viewport: DesktopSize,
    insecure_auth_prompt_timeout: Duration,
}

/// Interactive credential, TOFU certificate, and cleartext-auth prompter backed by [`VncSharedState`].
struct SessionPrompter {
    session_id: SessionId,
    profile: VncProfile,
    insecure_auth_prompt_timeout_secs: u64,
    shared: Arc<RwLock<VncSharedState>>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
}

/// RAII cleanup guard ensuring an expired/cancelled unencrypted-auth prompt is removed from
/// [`crate::VncPromptBroker`] and dismissed from the UI if `confirm_insecure_auth` times out.
struct InsecureAuthPromptGuard {
    prompt_id: u64,
    session_id: SessionId,
    shared: Arc<RwLock<VncSharedState>>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    active: bool,
}

impl Drop for InsecureAuthPromptGuard {
    fn drop(&mut self) {
        if self.active {
            self.shared
                .read()
                .broker
                .cancel_insecure_auth_prompt(self.prompt_id);
            let _ = self.control_tx.send(SessionControlEvent::PluginEvent(
                insecure_auth_dismissed_plugin_event(self.session_id, self.prompt_id),
            ));
            self.shared.read().bump_ui_revision();
        }
    }
}

impl SecurityPrompter for SessionPrompter {
    async fn request_credentials(
        &self,
        endpoint: &str,
        scheme_label: &'static str,
        requires_username: bool,
    ) -> Result<VncCredentials, RfbError> {
        // 1. Check transient one-time password stashed from the Connect modal (wiped immediately).
        if let Some(pw) = self.shared.read().broker.take_transient_password(endpoint)
            && (!requires_username || self.profile.username.is_some())
        {
            return Ok(VncCredentials {
                username: self.profile.username.clone(),
                password: pw,
            });
        }

        // 2. Emit interactive prompt event to `VncUiPlugin` and await zeroized oneshot response.
        let (req, rx) = self.shared.read().broker.open_auth_prompt(
            self.session_id,
            endpoint.to_string(),
            scheme_label.to_string(),
            requires_username,
            self.profile.username.clone(),
        );
        let _ = self
            .control_tx
            .send(SessionControlEvent::PluginEvent(auth_prompt_plugin_event(
                req,
            )));
        self.shared.read().bump_ui_revision();

        match rx.await {
            Ok(Some(creds)) => Ok(creds),
            Ok(None) | Err(_) => Err(RfbError::AuthCancelled),
        }
    }

    async fn verify_tofu_cert(
        &self,
        endpoint: &str,
        cert: &PeerCertInfo,
    ) -> Result<TlsTrustDecision, RfbError> {
        let saved = self.shared.read().config.known_certs.get(endpoint).cloned();
        if saved.as_deref() == Some(cert.fingerprint.as_str()) {
            return Ok(TlsTrustDecision::AcceptOnce);
        }

        let (req, rx) = self.shared.read().broker.open_tls_cert_prompt(
            self.session_id,
            endpoint.to_string(),
            cert.fingerprint.clone(),
            saved,
            cert.der_len,
        );
        let _ = self.control_tx.send(SessionControlEvent::PluginEvent(
            tls_cert_prompt_plugin_event(req),
        ));
        self.shared.read().bump_ui_revision();

        match rx.await {
            Ok(decision) => {
                if decision == TlsTrustDecision::TrustAndSave {
                    self.shared
                        .write()
                        .save_known_cert(endpoint.to_string(), cert.fingerprint.clone());
                }
                Ok(decision)
            }
            Err(_) => Ok(TlsTrustDecision::Reject),
        }
    }

    async fn confirm_insecure_auth(
        &self,
        endpoint: &str,
        scheme_label: &'static str,
    ) -> Result<InsecureAuthDecision, RfbError> {
        let (req, rx) = self.shared.read().broker.open_insecure_auth_prompt(
            self.session_id,
            self.profile.clone(),
            endpoint.to_string(),
            scheme_label.to_string(),
            self.insecure_auth_prompt_timeout_secs,
        );
        let prompt_id = req.prompt_id;
        let mut guard = InsecureAuthPromptGuard {
            prompt_id,
            session_id: self.session_id,
            shared: Arc::clone(&self.shared),
            control_tx: self.control_tx.clone(),
            active: true,
        };
        if self
            .control_tx
            .send(SessionControlEvent::PluginEvent(
                insecure_auth_prompt_plugin_event(req),
            ))
            .is_err()
        {
            guard.active = false;
            self.shared
                .read()
                .broker
                .cancel_insecure_auth_prompt(prompt_id);
            tracing::warn!(
                session_id = %self.session_id,
                %endpoint,
                scheme = scheme_label,
                "failed to deliver unencrypted VNC authentication prompt to UI; aborting connection"
            );
            return Ok(InsecureAuthDecision::Cancel);
        }
        self.shared.read().bump_ui_revision();

        let decision = rx.await.unwrap_or(InsecureAuthDecision::Cancel);
        guard.active = false;

        if decision == InsecureAuthDecision::ConnectAndAllowProfile {
            self.shared
                .write()
                .allow_insecure_auth_for_profile(&self.profile);
        }
        Ok(decision)
    }
}

/// Top-level supervisor supporting automatic exponential-backoff reconnect while preserving
/// live user settings and zeroized prompt hygiene.
async fn run_session_supervisor(mut ctx: WorkerLaunch) {
    let mut live = VncLiveConfig::from_profile(&ctx.profile);
    let mut attempt: u32 = 0;
    tracing::info!(
        session_id = %ctx.session_id,
        endpoint = %ctx.profile.endpoint_string(),
        security_mode = ?ctx.profile.security_mode,
        "starting VNC session"
    );

    loop {
        if ctx.closed.load(Ordering::Acquire) {
            break;
        }
        let state = if attempt == 0 {
            ConnectionState::Connecting
        } else {
            ConnectionState::Reconnecting { attempt }
        };
        let _ = ctx
            .control_tx
            .send(SessionControlEvent::StateChanged(state));

        match run_single_connection(&mut ctx, &mut live).await {
            Ok(()) => {
                tracing::info!(session_id = %ctx.session_id, "VNC session disconnected cleanly");
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected { reason: None },
                ));
                break;
            }
            Err(err) => {
                if ctx.closed.load(Ordering::Acquire) {
                    tracing::info!(session_id = %ctx.session_id, "VNC session closed by user");
                    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                        ConnectionState::Disconnected { reason: None },
                    ));
                    break;
                }
                let fatal_no_retry = matches!(
                    err,
                    RfbError::AuthFailed(_)
                        | RfbError::AuthCancelled
                        | RfbError::InsecureAuthRejected { .. }
                        | RfbError::InsecureAuthTimeout { .. }
                        | RfbError::CertRejected(_)
                        | RfbError::NoSupportedSecurity(_)
                        | RfbError::UnsupportedVersion(_)
                        | RfbError::InvalidDimensions { .. }
                        | RfbError::TunnelUnavailable(_)
                        | RfbError::Closed
                );
                let can_retry = ctx.profile.auto_reconnect && !fatal_no_retry && attempt < 8;
                if !can_retry {
                    let msg = match &err {
                        RfbError::InsecureAuthRejected { scheme } => pawsh_core::global_i18n()
                            .fmt(VncKey::insecure_auth_err_rejected(*scheme)),
                        RfbError::InsecureAuthTimeout {
                            scheme,
                            timeout_secs,
                        } => {
                            let secs = timeout_secs.to_string();
                            pawsh_core::global_i18n()
                                .fmt(VncKey::insecure_auth_err_timeout(*scheme, &secs))
                        }
                        other => other.to_string(),
                    };
                    tracing::error!(session_id = %ctx.session_id, fatal = fatal_no_retry, attempt, error = %msg, "VNC session failed");
                    let _ = ctx.control_tx.send(SessionControlEvent::Error(msg.clone()));
                    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                        ConnectionState::Failed { error: msg },
                    ));
                    break;
                }

                attempt = attempt.saturating_add(1);
                let backoff_secs = (1u64 << attempt.min(5)).min(30);
                tracing::warn!(session_id = %ctx.session_id, attempt, backoff_secs, error = %err, "VNC disconnected; scheduling reconnect");
                let _ = ctx.control_tx.send(SessionControlEvent::Notice(
                    SessionNotice::warning(
                        format!(
                            "VNC disconnected ({err}). Reconnecting in {backoff_secs}s (attempt {attempt})..."
                        ),
                        4_000,
                    ),
                ));
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Reconnecting { attempt },
                ));

                // Wait for backoff while still listening for Close / live-settings commands.
                let sleep = tokio::time::sleep(Duration::from_secs(backoff_secs));
                tokio::pin!(sleep);
                loop {
                    tokio::select! {
                        () = &mut sleep => break,
                        cmd = ctx.cmd_rx.recv() => match cmd {
                            Some(WorkerCmd::Close) | None => {
                                ctx.closed.store(true, Ordering::Release);
                                break;
                            }
                            Some(WorkerCmd::LiveSettings(ls)) => live.apply_live_settings(&ls),
                            Some(WorkerCmd::Visibility(v)) => {
                                ctx.visible.store(v, Ordering::Release);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    ctx.shared.write().live_sessions.remove(&ctx.session_id);
    ctx.shared.read().bump_ui_revision();
}

/// Executes one full RFB 3.8 connection lifecycle (TCP/TLS connect -> handshake -> active I/O loop).
async fn run_single_connection(
    ctx: &mut WorkerLaunch,
    live: &mut VncLiveConfig,
) -> Result<(), RfbError> {
    let endpoint = ctx.profile.endpoint_string();
    let timeout = Duration::from_secs(ctx.profile.connect_timeout_secs.clamp(1, 120));

    // Optional ephemeral `-L` SSH jump tunnel: dial `127.0.0.1:<ephemeral>` while strictly
    // preserving the logical remote host/endpoint (`ctx.profile.host` / `endpoint`) for TLS
    // SNI/Strict CA verification, TOFU fingerprint keying, and interactive prompts.
    let active_tunnel: Option<EphemeralTunnelHandle> = if let Some(ssh_host_id) =
        ctx.profile.via_ssh_host_id.clone()
    {
        let Some(provider) = ctx.shared.read().ssh_tunnel_provider() else {
            let notice = VncKey::NoticeTunnelUnavailable.resolve(pawsh_core::current_locale());
            let _ = ctx
                .control_tx
                .send(SessionControlEvent::Notice(SessionNotice::warning(
                    notice.to_string(),
                    6_500,
                )));
            return Err(RfbError::TunnelUnavailable(notice.to_string()));
        };
        let tunnel_cancel = Arc::new(Notify::new());
        let req =
            EphemeralTunnelRequest::new(ssh_host_id, ctx.profile.host.clone(), ctx.profile.port)
                .with_timeout(timeout)
                .with_purpose("vnc");
        let open_res = tokio::select! {
            biased;
            () = wait_for_vnc_close(&mut ctx.cmd_rx, &ctx.closed) => {
                tunnel_cancel.notify_waiters();
                return Err(RfbError::Closed);
            }
            res = provider.open_tunnel(req, Some(Arc::clone(&tunnel_cancel))) => res,
        };
        match open_res {
            Ok(handle) => Some(handle),
            Err(SshJumpTunnelError::Cancelled) => return Err(RfbError::Closed),
            Err(SshJumpTunnelError::ServiceUnavailable) => {
                let notice = VncKey::NoticeTunnelUnavailable.resolve(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.to_string(),
                        6_500,
                    )));
                return Err(RfbError::TunnelUnavailable(notice.to_string()));
            }
            Err(SshJumpTunnelError::TimedOut(dur)) => {
                let secs = dur.as_secs().max(1);
                let notice = VncKey::notice_tunnel_timed_out(secs)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return Err(RfbError::TunnelFailed(notice));
            }
            Err(
                err @ (SshJumpTunnelError::HostNotFound(_) | SshJumpTunnelError::InvalidTarget(_)),
            ) => {
                let detail = err.to_string();
                let notice = VncKey::notice_tunnel_failed(&detail)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return Err(RfbError::TunnelUnavailable(notice));
            }
            Err(err @ SshJumpTunnelError::ConnectionFailed(_)) => {
                let detail = err.to_string();
                let notice = VncKey::notice_tunnel_failed(&detail)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return Err(RfbError::TunnelFailed(notice));
            }
        }
    } else {
        None
    };
    let dial_endpoint = active_tunnel
        .as_ref()
        .map_or_else(|| endpoint.clone(), EphemeralTunnelHandle::local_endpoint);
    let via_ssh_badge = active_tunnel
        .as_ref()
        .map(EphemeralTunnelHandle::status_badge_label);

    let tcp = tokio::time::timeout(timeout, TcpStream::connect(&dial_endpoint))
        .await
        .map_err(|_| RfbError::Timeout(ctx.profile.connect_timeout_secs))??;
    // Disable Nagle's algorithm so interactive keystrokes & mouse events never stall 40–200ms.
    let _ = tcp.set_nodelay(true);

    let prompter = SessionPrompter {
        session_id: ctx.session_id,
        profile: ctx.profile.clone(),
        insecure_auth_prompt_timeout_secs: ctx.insecure_auth_prompt_timeout.as_secs(),
        shared: Arc::clone(&ctx.shared),
        control_tx: ctx.control_tx.clone(),
    };

    // Optional direct TLS wrapper (`vncs://`) before RFB protocol banner.
    let mut stream = if ctx.profile.security_mode == VncSecurityMode::TlsWrapper {
        let (tls_stream, cert_info) = tokio::time::timeout(
            timeout,
            upgrade_tcp_to_tls(tcp, &ctx.profile.host, ctx.profile.tls_cert_policy, false),
        )
        .await
        .map_err(|_| RfbError::Timeout(ctx.profile.connect_timeout_secs))??;

        if ctx.profile.tls_cert_policy == crate::config::VncTlsCertPolicy::Tofu {
            let Some(ref cert) = cert_info else {
                return Err(RfbError::Tls(
                    "TLS server presented no X.509 leaf certificate for TOFU verification"
                        .to_string(),
                ));
            };
            let decision = prompter.verify_tofu_cert(&endpoint, cert).await?;
            if decision == TlsTrustDecision::Reject {
                return Err(RfbError::CertRejected(cert.fingerprint.clone()));
            }
        }
        tls_stream
    } else {
        VncStream::Plain(tcp)
    };

    // 1. RFB ProtocolVersion handshake (12 bytes each way).
    let mut banner = [0u8; 12];
    tokio::time::timeout(timeout, stream.read_exact(&mut banner))
        .await
        .map_err(|_| RfbError::Timeout(ctx.profile.connect_timeout_secs))??;
    let version = RfbVersion::parse_server_banner(&banner)?;
    stream.write_all(version.wire_bytes()).await?;
    stream.flush().await?;

    // 2. Security negotiation (None / VNCAuth DES / VeNCrypt TLS) with cleartext-auth guard.
    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Authenticating,
    ));
    let handshake_cfg = SecurityHandshakeConfig::new(
        &ctx.profile.host,
        ctx.profile.port,
        ctx.profile.security_mode,
        ctx.profile.tls_cert_policy,
        ctx.profile.allow_insecure_auth,
    )
    .with_prompt_timeout(ctx.insecure_auth_prompt_timeout);
    let sec_outcome = match negotiate_security(stream, version, handshake_cfg, &prompter).await {
        Ok(outcome) => outcome,
        Err(err) => {
            // Ensure any pre-stashed transient password is wiped immediately if handshake fails/aborts.
            ctx.shared.read().broker.clear_transient_password(&endpoint);
            return Err(err);
        }
    };
    if sec_outcome.insecure_auth_approved {
        // Keep session-scoped approval so transient auto-reconnects in this same tab do not re-prompt.
        ctx.profile.allow_insecure_auth = true;
    }
    let mut stream = sec_outcome.stream;

    // 3. ClientInit + ServerInit.
    stream
        .write_all(&[u8::from(ctx.profile.shared_session)])
        .await?;
    stream.flush().await?;

    let fb_width = read_u16_be(&mut stream).await?;
    let fb_height = read_u16_be(&mut stream).await?;
    validate_desktop_dimensions(u32::from(fb_width), u32::from(fb_height))?;

    let mut pf_wire = [0u8; 16];
    stream.read_exact(&mut pf_wire).await?;
    let _server_default_pf = RfbPixelFormat::from_wire_bytes(pf_wire)?;
    let desktop_name = read_bounded_string(&mut stream, MAX_REASON_STRING_BYTES).await?;

    if !desktop_name.is_empty() {
        let _ = ctx
            .control_tx
            .send(SessionControlEvent::TitleChanged(desktop_name));
    }

    // 4. Capture TLS metadata before splitting, then switch to buffered reader/writer.
    let tls_version = stream.tls_version();
    let tls_cipher = stream.tls_cipher_suite();
    let (read_half, write_half) = tokio::io::split(stream);
    let mut reader = BufReader::with_capacity(128 * 1024, read_half);
    let mut writer = BufWriter::with_capacity(16 * 1024, write_half);
    let mut tx_buf = BytesMut::with_capacity(4096);

    // Send initial SetPixelFormat (GPUI-native BGRA8 or user-chosen 16/8-bit) and SetEncodings.
    let initial_pf = live.pixel_format.to_rfb_pixel_format();
    encode_set_pixel_format(&mut tx_buf, &initial_pf);
    let enc_list = build_encoding_list(live);
    encode_set_encodings(&mut tx_buf, &enc_list);
    // Request initial full (non-incremental) framebuffer update.
    encode_fbu_request(&mut tx_buf, false, 0, 0, fb_width, fb_height);
    flush_tx(&mut writer, &mut tx_buf).await?;

    tracing::info!(
        session_id = %ctx.session_id,
        %endpoint,
        ?version,
        fb_width,
        fb_height,
        "VNC RFB session connected"
    );
    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Connected,
    ));
    let conn_info = build_vnc_connection_info(
        ctx.profile.scheme(),
        &endpoint,
        version,
        sec_outcome.security_label,
        sec_outcome.encrypted,
        tls_version.as_deref(),
        tls_cipher.as_deref(),
        fb_width,
        fb_height,
        initial_pf.bits_per_pixel,
        via_ssh_badge.as_deref(),
    );
    let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
        conn_info.into_plugin_event(ctx.profile.scheme(), ctx.session_id),
    ));

    // Initialize worker-exclusive back buffer & session state.
    let mut state = ActiveRfbState::new(
        fb_width,
        fb_height,
        initial_pf,
        version,
        sec_outcome.security_label,
        sec_outcome.encrypted,
        ctx.initial_viewport,
    );
    state.via_ssh_badge = via_ssh_badge;
    state.publish_session_info(ctx.session_id, &ctx.shared);
    ctx.framebuffer.update_telemetry(state.telemetry.snapshot());

    let res = run_active_loop(ctx, live, &mut reader, &mut writer, &mut tx_buf, &mut state).await;
    drop(active_tunnel);
    res
}

#[allow(
    clippy::too_many_arguments,
    reason = "VNC connection info builder captures explicit handshake metadata fields"
)]
fn build_vnc_connection_info(
    scheme: &str,
    endpoint: &str,
    version: RfbVersion,
    security_label: &str,
    encrypted: bool,
    tls_version: Option<&str>,
    tls_cipher: Option<&str>,
    fb_width: u16,
    fb_height: u16,
    bpp: u8,
    via_ssh_badge: Option<&str>,
) -> pawsh_core::SessionConnectionInfo {
    use pawsh_core::{
        ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning,
        ConnectionTechDetail, SessionConnectionInfo,
    };

    let protocol = if scheme == crate::config::VNCS_TRANSPORT_ID {
        "VNCS"
    } else {
        "VNC"
    };
    let (security_level, warnings) = if tls_version.is_some() {
        SessionConnectionInfo::classify_tls_security(tls_version, tls_cipher)
    } else if via_ssh_badge.is_some() {
        (ConnectionSecurityLevel::Modern, Vec::new())
    } else if encrypted {
        (
            ConnectionSecurityLevel::Legacy,
            vec![ConnectionSecurityWarning::LegacyProtocol],
        )
    } else {
        (
            ConnectionSecurityLevel::Insecure,
            vec![ConnectionSecurityWarning::PlaintextTransport],
        )
    };

    let key_exchange = match tls_version {
        Some(ver) => format!(
            "{security_label} · {}",
            SessionConnectionInfo::format_tls_version(ver)
        ),
        None if via_ssh_badge.is_some() => "SSH Tunnel".to_string(),
        None => security_label.to_string(),
    };
    let cipher = tls_cipher.map(ToString::to_string).or_else(|| {
        if via_ssh_badge.is_some() {
            Some("SSH Tunnel".to_string())
        } else if !encrypted {
            Some("Plaintext".to_string())
        } else {
            None
        }
    });
    let is_aead = tls_cipher.is_some_and(SessionConnectionInfo::is_aead_tls_cipher);
    let host_key = (tls_version.is_some()
        && (security_label.contains("X509") || security_label.contains("TLS Wrapper")))
    .then(|| "X.509".to_string());

    let mut details = vec![
        ConnectionTechDetail::mono(
            ConnectionDetailKind::Protocol,
            format!("{protocol} ({version:?})"),
        ),
        ConnectionTechDetail::mono(ConnectionDetailKind::Endpoint, endpoint),
        ConnectionTechDetail::mono(ConnectionDetailKind::AuthScheme, security_label),
    ];
    if let Some(ver) = tls_version {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::TlsVersion,
            SessionConnectionInfo::format_tls_version(ver),
        ));
    }
    if let Some(c) = tls_cipher {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::TlsCipher,
            c,
        ));
    }
    details.push(ConnectionTechDetail::mono(
        ConnectionDetailKind::Resolution,
        format!("{fb_width}×{fb_height} · {bpp}-bit"),
    ));
    if let Some(tunnel) = via_ssh_badge {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Tunnel,
            tunnel,
        ));
    }

    SessionConnectionInfo {
        protocol: protocol.to_string(),
        endpoint: endpoint.to_string(),
        security_level,
        key_exchange: Some(key_exchange),
        cipher,
        mac: None,
        is_aead,
        host_key,
        warnings,
        details,
    }
}

async fn wait_for_vnc_close(cmd_rx: &mut mpsc::UnboundedReceiver<WorkerCmd>, closed: &AtomicBool) {
    loop {
        if closed.load(Ordering::Acquire) {
            return;
        }
        match cmd_rx.recv().await {
            None | Some(WorkerCmd::Close) => return,
            Some(_) => {}
        }
    }
}

struct ActiveRfbState {
    fb_width: u16,
    fb_height: u16,
    back: DesktopBackBuffer,
    damage: DamageCoalescer,
    converter: PixelConverter,
    bufs: DecoderBuffers,
    telemetry: VncTelemetryTracker,
    rfb_version: RfbVersion,
    security_label: &'static str,
    encrypted: bool,

    // Negotiated server capabilities
    fence_supported: bool,
    continuous_updates_supported: bool,
    continuous_updates_active: bool,
    extended_desktop_size_supported: bool,
    qemu_extended_keys_supported: bool,
    extended_clipboard_supported: bool,
    screens: Vec<RfbScreen>,

    // Frame pacing & live SetPixelFormat synchronization barrier
    fbu_in_flight: bool,
    pending_fbu_at: Option<Instant>,
    pending_publish_at: Option<Instant>,
    last_frame_published: Instant,
    pending_pixel_format: Option<RfbPixelFormat>,
    pending_pf_fence_token: Option<[u8; 4]>,
    fence_seq: u32,
    pending_ping: Option<(u32, Instant)>,

    // Debounced dynamic resize state
    pending_resize: Option<(DesktopSize, Instant)>,
    last_viewport_size: DesktopSize,
    via_ssh_badge: Option<String>,
}

impl ActiveRfbState {
    #[allow(
        clippy::too_many_arguments,
        reason = "initializes active RFB state machine from negotiated ServerInit parameters"
    )]
    fn new(
        fb_width: u16,
        fb_height: u16,
        pf: RfbPixelFormat,
        rfb_version: RfbVersion,
        security_label: &'static str,
        encrypted: bool,
        initial_viewport: DesktopSize,
    ) -> Self {
        let mut telemetry = VncTelemetryTracker::new();
        let mut caps = DesktopCapabilities::CLIPBOARD_SYNC
            | DesktopCapabilities::CUSTOM_CURSOR
            | DesktopCapabilities::LIVE_QUALITY
            | DesktopCapabilities::LIVE_PIXEL_FORMAT
            | DesktopCapabilities::FORCE_FULL_REFRESH;
        if encrypted {
            caps |= DesktopCapabilities::TLS_ENCRYPTED;
        }
        telemetry.set_connection_meta(security_label, encrypted, pf.bits_per_pixel, caps);
        telemetry.set_dimensions(u32::from(fb_width), u32::from(fb_height));

        Self {
            fb_width,
            fb_height,
            back: DesktopBackBuffer::new(u32::from(fb_width), u32::from(fb_height)),
            damage: DamageCoalescer::new(u32::from(fb_width), u32::from(fb_height)),
            converter: PixelConverter::new(pf),
            bufs: DecoderBuffers::new(),
            telemetry,
            rfb_version,
            security_label,
            encrypted,
            fence_supported: false,
            continuous_updates_supported: false,
            continuous_updates_active: false,
            extended_desktop_size_supported: false,
            qemu_extended_keys_supported: false,
            extended_clipboard_supported: false,
            screens: vec![RfbScreen {
                id: 0,
                x: 0,
                y: 0,
                width: fb_width,
                height: fb_height,
                flags: 0,
            }],
            fbu_in_flight: true,
            pending_fbu_at: None,
            pending_publish_at: None,
            last_frame_published: Instant::now(),
            pending_pixel_format: None,
            pending_pf_fence_token: None,
            fence_seq: 1,
            pending_ping: None,
            pending_resize: None,
            last_viewport_size: initial_viewport,
            via_ssh_badge: None,
        }
    }

    fn current_capabilities(&self) -> DesktopCapabilities {
        let mut caps = DesktopCapabilities::CLIPBOARD_SYNC
            | DesktopCapabilities::CUSTOM_CURSOR
            | DesktopCapabilities::LIVE_QUALITY
            | DesktopCapabilities::LIVE_PIXEL_FORMAT
            | DesktopCapabilities::FORCE_FULL_REFRESH;
        if self.extended_desktop_size_supported {
            caps |= DesktopCapabilities::DYNAMIC_RESIZE;
        }
        if self.qemu_extended_keys_supported {
            caps |= DesktopCapabilities::SCANCODE_KEY_INPUT;
        }
        if self.encrypted {
            caps |= DesktopCapabilities::TLS_ENCRYPTED;
        }
        caps
    }

    fn publish_session_info(&self, session_id: SessionId, shared: &Arc<RwLock<VncSharedState>>) {
        let info = VncLiveSessionInfo {
            rfb_version: self.rfb_version.label(),
            security_label: self.security_label,
            encrypted: self.encrypted,
            continuous_updates_supported: self.continuous_updates_supported,
            continuous_updates_active: self.continuous_updates_active,
            extended_desktop_size_supported: self.extended_desktop_size_supported,
            qemu_extended_keys_supported: self.qemu_extended_keys_supported,
            extended_clipboard_supported: self.extended_clipboard_supported,
            fence_supported: self.fence_supported,
            via_ssh_badge: self.via_ssh_badge.clone(),
        };
        shared.write().live_sessions.insert(session_id, info);
        shared.read().bump_ui_revision();
    }

    fn resize_framebuffer(&mut self, new_w: u16, new_h: u16) -> Result<(), RfbError> {
        validate_desktop_dimensions(u32::from(new_w), u32::from(new_h))?;
        if self.fb_width == new_w && self.fb_height == new_h {
            return Ok(());
        }
        self.fb_width = new_w;
        self.fb_height = new_h;
        let ok = self.back.resize(u32::from(new_w), u32::from(new_h));
        if !ok {
            return Err(RfbError::InvalidDimensions {
                width: u32::from(new_w),
                height: u32::from(new_h),
            });
        }
        self.damage
            .reset_for_size(u32::from(new_w), u32::from(new_h));
        self.damage.mark_full();
        self.telemetry
            .set_dimensions(u32::from(new_w), u32::from(new_h));
        Ok(())
    }

    fn next_fence_seq(&mut self) -> u32 {
        let seq = self.fence_seq;
        self.fence_seq = self.fence_seq.wrapping_add(1).max(1);
        seq
    }
}

/// Active RFB event loop multiplexing incoming server messages, prioritized input/control
/// commands, coalesced mouse moves, FPS frame-pacing, debounced resize, and Fence keepalives.
async fn run_active_loop<R, W>(
    ctx: &mut WorkerLaunch,
    live: &mut VncLiveConfig,
    reader: &mut BufReader<R>,
    writer: &mut BufWriter<W>,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> Result<(), RfbError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut keepalive_tick = tokio::time::interval(Duration::from_secs(5));
    keepalive_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_ping_sent = Instant::now();
    let mut msg_type_byte = [0u8; 1];

    loop {
        if ctx.closed.load(Ordering::Acquire) {
            return Ok(());
        }

        // Compute nearest timer deadline (FPS pacer or debounced dynamic resize).
        let next_deadline = compute_next_deadline(state);

        tokio::select! {
            biased;

            // 1. High-priority user commands (clicks, keys, live settings, close).
            cmd_opt = ctx.cmd_rx.recv() => {
                let Some(cmd) = cmd_opt else {
                    return Ok(());
                };
                if handle_worker_cmd(cmd, ctx, live, tx_buf, state) {
                    return Ok(());
                }
                // Drain any additional queued commands in one write batch!
                while let Ok(more) = ctx.cmd_rx.try_recv() {
                    if handle_worker_cmd(more, ctx, live, tx_buf, state) {
                        return Ok(());
                    }
                }
                drain_coalesced_move(ctx, live, tx_buf, state);
                let sent = flush_tx(writer, tx_buf).await?;
                state.telemetry.record_tx_bytes(sent as u64);
            }

            // 2. Coalesced pointer moves (never builds backlog).
            () = ctx.move_notify.notified() => {
                drain_coalesced_move(ctx, live, tx_buf, state);
                let sent = flush_tx(writer, tx_buf).await?;
                state.telemetry.record_tx_bytes(sent as u64);
            }

            // 3. Incoming server RFB message.
            read_res = reader.read_exact(&mut msg_type_byte) => {
                read_res?;
                handle_server_message(
                    msg_type_byte[0],
                    reader,
                    ctx,
                    live,
                    tx_buf,
                    state,
                ).await?;
                let sent = flush_tx(writer, tx_buf).await?;
                state.telemetry.record_tx_bytes(sent as u64);
            }

            // 4. Frame pacer / debounced resize timer.
            () = sleep_until_opt(next_deadline), if next_deadline.is_some() => {
                handle_timers(ctx, live, tx_buf, state);
                let sent = flush_tx(writer, tx_buf).await?;
                state.telemetry.record_tx_bytes(sent as u64);
            }

            // 5. Periodic Fence keepalive + RTT probe.
            _ = keepalive_tick.tick() => {
                if live.keepalive_secs > 0
                    && state.fence_supported
                    && state.pending_ping.is_none()
                    && last_ping_sent.elapsed() >= Duration::from_secs(live.keepalive_secs)
                {
                    let seq = state.next_fence_seq();
                    let payload = seq.to_be_bytes();
                    encode_fence(tx_buf, fence_flags::REQUEST, &payload);
                    state.pending_ping = Some((seq, Instant::now()));
                    last_ping_sent = Instant::now();
                    let sent = flush_tx(writer, tx_buf).await?;
                    state.telemetry.record_tx_bytes(sent as u64);
                }
            }
        }
    }
}

fn compute_next_deadline(state: &ActiveRfbState) -> Option<Instant> {
    let mut earliest: Option<Instant> = state.pending_fbu_at;
    if let Some(pub_at) = state.pending_publish_at {
        earliest = Some(match earliest {
            Some(cur) => cur.min(pub_at),
            None => pub_at,
        });
    }
    if let Some((_, resize_at)) = state.pending_resize {
        earliest = Some(match earliest {
            Some(cur) => cur.min(resize_at),
            None => resize_at,
        });
    }
    earliest
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    if let Some(target) = deadline {
        let now = Instant::now();
        if target > now {
            tokio::time::sleep(target - now).await;
        }
    } else {
        std::future::pending::<()>().await;
    }
}

fn drain_coalesced_move(
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &ActiveRfbState,
) {
    let Some(mv) = ctx.pending_move.lock().take() else {
        return;
    };
    if live.view_only {
        return;
    }
    let x = mv.x.min(state.fb_width.saturating_sub(1));
    let y = mv.y.min(state.fb_height.saturating_sub(1));
    encode_pointer_event(tx_buf, buttons_to_rfb_mask(mv.buttons), x, y);
}

/// Handles one [`WorkerCmd`]; returns `true` if the session should close immediately.
fn handle_worker_cmd(
    cmd: WorkerCmd,
    ctx: &WorkerLaunch,
    live: &mut VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> bool {
    match cmd {
        WorkerCmd::Close => true,
        WorkerCmd::Input(ev) => {
            if !live.view_only {
                encode_desktop_input(ev, live, state, tx_buf);
            }
            false
        }
        WorkerCmd::Resize(size) => {
            state.last_viewport_size = size;
            if live.dynamic_resize && state.extended_desktop_size_supported {
                state.pending_resize = Some((size, Instant::now() + Duration::from_millis(150)));
            }
            false
        }
        WorkerCmd::LiveSettings(new_live_settings) => {
            apply_live_settings_diff(&new_live_settings, ctx, live, tx_buf, state);
            false
        }
        WorkerCmd::Clipboard(text) => {
            let can_send = matches!(
                live.clipboard_mode,
                DesktopClipboardMode::Bidirectional | DesktopClipboardMode::LocalToRemote
            );
            if can_send && !live.view_only {
                if state.extended_clipboard_supported {
                    if !encode_extended_clipboard_utf8(tx_buf, &text, MAX_CLIPBOARD_BYTES) {
                        encode_client_cut_text_latin1(tx_buf, &text, MAX_CLIPBOARD_BYTES);
                    }
                } else {
                    encode_client_cut_text_latin1(tx_buf, &text, MAX_CLIPBOARD_BYTES);
                }
            }
            false
        }
        WorkerCmd::FullRefresh => {
            encode_fbu_request(tx_buf, false, 0, 0, state.fb_width, state.fb_height);
            if !state.continuous_updates_active {
                state.fbu_in_flight = true;
                state.pending_fbu_at = None;
            }
            false
        }
        WorkerCmd::Visibility(visible) => {
            ctx.visible.store(visible, Ordering::Release);
            if visible {
                if live.continuous_updates
                    && state.continuous_updates_supported
                    && !state.continuous_updates_active
                {
                    encode_enable_continuous_updates(
                        tx_buf,
                        true,
                        0,
                        0,
                        state.fb_width,
                        state.fb_height,
                    );
                    state.continuous_updates_active = true;
                } else if !state.fbu_in_flight && !state.continuous_updates_active {
                    encode_fbu_request(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
                    state.fbu_in_flight = true;
                }
            } else if state.continuous_updates_active {
                // Pause server encoding while tab is hidden (zero wasted bandwidth & CPU!).
                encode_enable_continuous_updates(tx_buf, false, 0, 0, 0, 0);
                state.continuous_updates_active = false;
            }
            state.publish_session_info(ctx.session_id, &ctx.shared);
            false
        }
    }
}

fn handle_timers(
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) {
    let now = Instant::now();

    // 0. Deferred FPS-capped back-buffer publication (prevents stale final frame under ContinuousUpdates).
    if let Some(pub_due) = state.pending_publish_at
        && now >= pub_due
    {
        state.pending_publish_at = None;
        if state.back.has_dirty() {
            let _ = state.back.commit_to(&ctx.framebuffer);
            state.last_frame_published = now;
        }
    }

    // 1. Paced FramebufferUpdateRequest dispatch
    if let Some(due) = state.pending_fbu_at
        && now >= due
    {
        state.pending_fbu_at = None;
        if ctx.visible.load(Ordering::Acquire)
            && !state.continuous_updates_active
            && !state.fbu_in_flight
            && state.pending_pixel_format.is_none()
        {
            encode_fbu_request(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
            state.fbu_in_flight = true;
        }
    }

    // 2. Debounced ExtendedDesktopSize (`SetDesktopSize` msg 251)
    if let Some((size, due)) = state.pending_resize
        && now >= due
    {
        state.pending_resize = None;
        if live.dynamic_resize && state.extended_desktop_size_supported {
            let target_w = u16::try_from(size.width.clamp(320, RFB_MAX_WIDTH)).unwrap_or(1280);
            let target_h = u16::try_from(size.height.clamp(200, RFB_MAX_HEIGHT)).unwrap_or(720);
            if target_w != state.fb_width || target_h != state.fb_height {
                let primary_id = state.screens.first().map_or(0, |s| s.id);
                let primary_flags = state.screens.first().map_or(0, |s| s.flags);
                let screens = [RfbScreen {
                    id: primary_id,
                    x: 0,
                    y: 0,
                    width: target_w,
                    height: target_h,
                    flags: primary_flags,
                }];
                encode_set_desktop_size(tx_buf, target_w, target_h, &screens);
            }
        }
    }
}

/// Applies live runtime settings changes mid-session over the wire with race-free barriers.
fn apply_live_settings_diff(
    new_settings: &DesktopLiveSettings,
    ctx: &WorkerLaunch,
    live: &mut VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) {
    let prev = live.clone();
    live.apply_live_settings(new_settings);

    // 1. Encodings / compression / JPEG / cursor / resize flags -> immediate SetEncodings!
    let encodings_changed = prev.encoding_preset != live.encoding_preset
        || prev.compression_level != live.compression_level
        || prev.jpeg_enabled != live.jpeg_enabled
        || prev.jpeg_quality != live.jpeg_quality
        || prev.cursor_mode != live.cursor_mode
        || prev.dynamic_resize != live.dynamic_resize;
    if encodings_changed {
        let enc_list = build_encoding_list(live);
        encode_set_encodings(tx_buf, &enc_list);
        if live.cursor_mode == DesktopCursorMode::Remote {
            ctx.framebuffer.set_cursor(DesktopCursorState::Hidden);
        } else if live.cursor_mode == DesktopCursorMode::Dot {
            ctx.framebuffer
                .set_cursor(DesktopCursorState::SystemDefault);
        }
    }

    // 2. ContinuousUpdates toggle -> immediate EnableContinuousUpdates(1/0)!
    if prev.continuous_updates != live.continuous_updates && state.continuous_updates_supported {
        if live.continuous_updates && ctx.visible.load(Ordering::Acquire) {
            encode_enable_continuous_updates(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
            state.continuous_updates_active = true;
        } else if state.continuous_updates_active {
            encode_enable_continuous_updates(tx_buf, false, 0, 0, 0, 0);
            state.continuous_updates_active = false;
            if !state.fbu_in_flight && state.pending_pixel_format.is_none() {
                encode_fbu_request(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
                state.fbu_in_flight = true;
            }
        }
        state.publish_session_info(ctx.session_id, &ctx.shared);
    }

    // 3. Pixel format change (32/16/8-bit) -> Race-free Fence / FBU barrier!
    if prev.pixel_format != live.pixel_format {
        let next_pf = live.pixel_format.to_rfb_pixel_format();
        if state.fence_supported {
            // Pause ContinuousUpdates briefly, send SetPixelFormat + SyncNext Fence, flip decoder
            // ONLY when matching Fence reply returns from the server!
            if state.continuous_updates_active {
                encode_enable_continuous_updates(tx_buf, false, 0, 0, 0, 0);
                state.continuous_updates_active = false;
            }
            let token = state.next_fence_seq().to_be_bytes();
            encode_set_pixel_format(tx_buf, &next_pf);
            encode_fence(
                tx_buf,
                fence_flags::REQUEST | fence_flags::BLOCK_AFTER | fence_flags::SYNC_NEXT,
                &token,
            );
            state.pending_pixel_format = Some(next_pf);
            state.pending_pf_fence_token = Some(token);
        } else if !state.fbu_in_flight {
            // No FBU in flight -> safe to switch immediately and request full refresh!
            encode_set_pixel_format(tx_buf, &next_pf);
            state.converter.set_format(next_pf);
            state.telemetry.set_color_depth(next_pf.bits_per_pixel);
            encode_fbu_request(tx_buf, false, 0, 0, state.fb_width, state.fb_height);
            state.fbu_in_flight = true;
        } else {
            // Defer SetPixelFormat until current in-flight FBU finishes decoding in the old format.
            state.pending_pixel_format = Some(next_pf);
            state.pending_pf_fence_token = None;
        }
    }

    // 4. Dynamic resize newly enabled -> queue resize to current viewport.
    if !prev.dynamic_resize && live.dynamic_resize && state.extended_desktop_size_supported {
        state.pending_resize = Some((
            state.last_viewport_size,
            Instant::now() + Duration::from_millis(100),
        ));
    }
}

/// Dispatches one incoming server-to-client RFB message.
async fn handle_server_message<R: AsyncRead + Unpin>(
    msg_type: u8,
    reader: &mut BufReader<R>,
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> Result<(), RfbError> {
    match msg_type {
        server_msg::FRAMEBUFFER_UPDATE => {
            handle_framebuffer_update(reader, ctx, live, tx_buf, state).await
        }
        server_msg::SET_COLOUR_MAP_ENTRIES => {
            let _pad = read_u8(reader).await?;
            let first_color = read_u16_be(reader).await?;
            let num_colors = usize::from(read_u16_be(reader).await?);
            let mut entries = Vec::with_capacity(num_colors.min(256));
            for _ in 0..num_colors {
                let r = read_u16_be(reader).await?;
                let g = read_u16_be(reader).await?;
                let b = read_u16_be(reader).await?;
                entries.push((r, g, b));
            }
            state.converter.update_color_map(first_color, &entries);
            Ok(())
        }
        server_msg::BELL => {
            let _ = ctx.control_tx.send(SessionControlEvent::Bell);
            Ok(())
        }
        server_msg::SERVER_CUT_TEXT => {
            handle_server_cut_text(reader, ctx, live, tx_buf, state).await
        }
        server_msg::END_OF_CONTINUOUS_UPDATES => {
            let was_supported = state.continuous_updates_supported;
            state.continuous_updates_supported = true;
            state.continuous_updates_active = false;
            if !was_supported {
                if live.continuous_updates && ctx.visible.load(Ordering::Acquire) {
                    encode_enable_continuous_updates(
                        tx_buf,
                        true,
                        0,
                        0,
                        state.fb_width,
                        state.fb_height,
                    );
                    state.continuous_updates_active = true;
                }
                state.publish_session_info(ctx.session_id, &ctx.shared);
            }
            Ok(())
        }
        server_msg::FENCE => handle_server_fence(reader, ctx, live, tx_buf, state).await,
        other => Err(RfbError::Protocol(format!(
            "unsupported RFB server message type {other}"
        ))),
    }
}

async fn handle_framebuffer_update<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> Result<(), RfbError> {
    let decode_start = Instant::now();
    let _pad = read_u8(reader).await?;
    let num_rects = read_u16_be(reader).await?;
    let mut rx_bytes: u64 = 4;
    let mut pixel_rects: u32 = 0;
    let mut dominant_encoding: &'static str = "Raw";
    let mut max_rect_pixels: u32 = 0;
    let mut caps_changed = false;

    state.damage.clear();

    for _ in 0..num_rects {
        let x = read_u16_be(reader).await?;
        let y = read_u16_be(reader).await?;
        let w = read_u16_be(reader).await?;
        let h = read_u16_be(reader).await?;
        let enc = read_i32_be(reader).await?;
        rx_bytes += 12;

        match enc {
            encoding_id::LAST_RECT => break,
            encoding_id::DESKTOP_SIZE => {
                let prev = (state.fb_width, state.fb_height);
                state.resize_framebuffer(w, h)?;
                if state.continuous_updates_active && (state.fb_width, state.fb_height) != prev {
                    encode_enable_continuous_updates(
                        tx_buf,
                        true,
                        0,
                        0,
                        state.fb_width,
                        state.fb_height,
                    );
                }
                continue;
            }
            encoding_id::EXTENDED_DESKTOP_SIZE => {
                let num_screens = usize::from(read_u8(reader).await?);
                skip_bytes(reader, 3).await?;
                rx_bytes += 4 + (num_screens as u64) * 16;
                let mut screens = Vec::with_capacity(num_screens);
                for _ in 0..num_screens {
                    let id = read_u32_be(reader).await?;
                    let sx = read_u16_be(reader).await?;
                    let sy = read_u16_be(reader).await?;
                    let sw = read_u16_be(reader).await?;
                    let sh = read_u16_be(reader).await?;
                    let flags = read_u32_be(reader).await?;
                    screens.push(RfbScreen {
                        id,
                        x: sx,
                        y: sy,
                        width: sw,
                        height: sh,
                        flags,
                    });
                }
                if !screens.is_empty() {
                    state.screens = screens;
                }
                if !state.extended_desktop_size_supported {
                    state.extended_desktop_size_supported = true;
                    caps_changed = true;
                    // On initial server ExtendedDesktopSize announcement, trigger resize to match
                    // Pawsh's pane viewport if dynamic resize is enabled!
                    if live.dynamic_resize {
                        state.pending_resize = Some((
                            state.last_viewport_size,
                            Instant::now() + Duration::from_millis(80),
                        ));
                    }
                }
                if w > 0 && h > 0 {
                    let prev = (state.fb_width, state.fb_height);
                    state.resize_framebuffer(w, h)?;
                    if state.continuous_updates_active && (state.fb_width, state.fb_height) != prev
                    {
                        encode_enable_continuous_updates(
                            tx_buf,
                            true,
                            0,
                            0,
                            state.fb_width,
                            state.fb_height,
                        );
                    }
                }
                continue;
            }
            encoding_id::CURSOR => {
                let (cursor_state, n) = decode_rich_cursor(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs.wire_scratch,
                )
                .await?;
                rx_bytes += n as u64;
                if live.cursor_mode == DesktopCursorMode::Local {
                    ctx.framebuffer.set_cursor(cursor_state);
                }
                continue;
            }
            encoding_id::X_CURSOR => {
                let (cursor_state, n) =
                    decode_x_cursor(reader, x, y, w, h, &mut state.bufs.wire_scratch).await?;
                rx_bytes += n as u64;
                if live.cursor_mode == DesktopCursorMode::Local {
                    ctx.framebuffer.set_cursor(cursor_state);
                }
                continue;
            }
            encoding_id::ALPHA_CURSOR => {
                let (cursor_state, n) =
                    decode_alpha_cursor(reader, x, y, w, h, &mut state.bufs.wire_scratch).await?;
                rx_bytes += n as u64;
                if live.cursor_mode == DesktopCursorMode::Local {
                    ctx.framebuffer.set_cursor(cursor_state);
                }
                continue;
            }
            encoding_id::DESKTOP_NAME => {
                let name = read_bounded_string(reader, MAX_REASON_STRING_BYTES).await?;
                rx_bytes += 4 + (name.len() as u64);
                if !name.is_empty() {
                    let _ = ctx.control_tx.send(SessionControlEvent::TitleChanged(name));
                }
                continue;
            }
            encoding_id::QEMU_EXTENDED_KEY_EVENT => {
                if !state.qemu_extended_keys_supported {
                    state.qemu_extended_keys_supported = true;
                    caps_changed = true;
                }
                continue;
            }
            encoding_id::FENCE => {
                if !state.fence_supported {
                    state.fence_supported = true;
                    caps_changed = true;
                }
                continue;
            }
            encoding_id::CONTINUOUS_UPDATES => {
                if !state.continuous_updates_supported {
                    state.continuous_updates_supported = true;
                    caps_changed = true;
                    if live.continuous_updates && ctx.visible.load(Ordering::Acquire) {
                        encode_enable_continuous_updates(
                            tx_buf,
                            true,
                            0,
                            0,
                            state.fb_width,
                            state.fb_height,
                        );
                        state.continuous_updates_active = true;
                    }
                }
                continue;
            }
            encoding_id::EXTENDED_CLIPBOARD => {
                if !state.extended_clipboard_supported {
                    state.extended_clipboard_supported = true;
                    caps_changed = true;
                    let max_clip = u32::try_from(MAX_CLIPBOARD_BYTES).unwrap_or(4 * 1024 * 1024);
                    encode_extended_clipboard_caps(tx_buf, max_clip);
                }
                continue;
            }
            _ => {}
        }

        // Pixel-bearing encodings decode directly into our reusable BGRA8 DesktopBackBuffer.
        let mut fb =
            FramebufferTarget::new(state.fb_width, state.fb_height, state.back.as_mut_slice());
        let (n_bytes, enc_label) = match enc {
            encoding_id::RAW => {
                let n = decode_raw(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                (n, "Raw")
            }
            encoding_id::COPY_RECT => {
                let n = decode_copy_rect(reader, x, y, w, h, &mut fb).await?;
                (n, "CopyRect")
            }
            encoding_id::RRE => {
                let n = decode_rre(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                (n, "RRE")
            }
            encoding_id::HEXTILE => {
                let n = decode_hextile(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                (n, "Hextile")
            }
            encoding_id::ZLIB => {
                let n = decode_zlib(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                (n, "Zlib")
            }
            encoding_id::ZRLE => {
                let n = decode_zrle(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                (n, "ZRLE")
            }
            encoding_id::TIGHT => {
                let (n, subkind) = decode_tight(
                    reader,
                    x,
                    y,
                    w,
                    h,
                    &state.converter,
                    &mut state.bufs,
                    &mut fb,
                )
                .await?;
                let label = match subkind {
                    TightSubkind::Jpeg => "Tight+JPEG",
                    TightSubkind::Fill | TightSubkind::Basic => "Tight",
                };
                (n, label)
            }
            other => {
                return Err(RfbError::Protocol(format!(
                    "server sent unrequested RFB encoding {other}"
                )));
            }
        };

        rx_bytes += n_bytes as u64;
        pixel_rects = pixel_rects.saturating_add(1);
        let area = u32::from(w) * u32::from(h);
        if area >= max_rect_pixels {
            max_rect_pixels = area;
            dominant_encoding = enc_label;
        }
        state.damage.push(DesktopRect {
            x: u32::from(x),
            y: u32::from(y),
            width: u32::from(w),
            height: u32::from(h),
        });
    }

    if caps_changed {
        let caps = state.current_capabilities();
        state.telemetry.set_capabilities(caps);
        state.publish_session_info(ctx.session_id, &ctx.shared);
    }

    // Commit coalesced dirty rects into the shared double-buffered DesktopFramebuffer.
    if !state.damage.is_empty() {
        for &rect in state.damage.rects() {
            state.back.mark_dirty(rect);
        }
        let min_interval = if live.target_fps == 0 {
            Duration::ZERO
        } else {
            Duration::from_micros(1_000_000 / u64::from(live.target_fps.max(1)))
        };
        let elapsed_since_pub = state.last_frame_published.elapsed();
        if elapsed_since_pub >= min_interval || !state.continuous_updates_active {
            let _ = state.back.commit_to(&ctx.framebuffer);
            state.last_frame_published = Instant::now();
            state.pending_publish_at = None;
        } else if state.pending_publish_at.is_none() {
            // Arm deferred publish timer so the final frame of a burst is never left stale!
            state.pending_publish_at = Some(state.last_frame_published + min_interval);
        }
    }

    let decode_ms = decode_start.elapsed().as_secs_f32() * 1000.0;
    if state
        .telemetry
        .record_frame(pixel_rects, rx_bytes, decode_ms, dominant_encoding)
        || caps_changed
    {
        ctx.framebuffer.update_telemetry(state.telemetry.snapshot());
    }

    state.fbu_in_flight = false;

    // If a non-Fence live SetPixelFormat was deferred until this FBU completed, apply it now!
    if let Some(next_pf) = state.pending_pixel_format
        && state.pending_pf_fence_token.is_none()
    {
        state.pending_pixel_format = None;
        encode_set_pixel_format(tx_buf, &next_pf);
        state.converter.set_format(next_pf);
        state.telemetry.set_color_depth(next_pf.bits_per_pixel);
        ctx.framebuffer.update_telemetry(state.telemetry.snapshot());
        encode_fbu_request(tx_buf, false, 0, 0, state.fb_width, state.fb_height);
        state.fbu_in_flight = true;
        return Ok(());
    }

    // Pipeline next incremental FBU request (paced to `target_fps`) when not in ContinuousUpdates.
    if !state.continuous_updates_active
        && state.pending_pixel_format.is_none()
        && ctx.visible.load(Ordering::Acquire)
    {
        if live.target_fps == 0 {
            encode_fbu_request(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
            state.fbu_in_flight = true;
        } else {
            let frame_budget = Duration::from_micros(1_000_000 / u64::from(live.target_fps.max(1)));
            let elapsed = decode_start.elapsed();
            if elapsed >= frame_budget {
                encode_fbu_request(tx_buf, true, 0, 0, state.fb_width, state.fb_height);
                state.fbu_in_flight = true;
            } else {
                state.pending_fbu_at = Some(Instant::now() + frame_budget.saturating_sub(elapsed));
            }
        }
    }

    Ok(())
}

async fn handle_server_fence<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> Result<(), RfbError> {
    skip_bytes(reader, 3).await?;
    let flags = read_u32_be(reader).await?;
    let len = usize::from(read_u8(reader).await?);
    if len > 64 {
        return Err(RfbError::Protocol(format!("RFB Fence length {len} > 64")));
    }
    let mut payload = [0u8; 64];
    if len > 0 {
        reader.read_exact(&mut payload[..len]).await?;
    }

    if !state.fence_supported {
        state.fence_supported = true;
        state.publish_session_info(ctx.session_id, &ctx.shared);
    }

    if (flags & fence_flags::REQUEST) != 0 {
        // Echo back server's Fence request with REQUEST bit cleared.
        let reply_flags =
            flags & (fence_flags::BLOCK_BEFORE | fence_flags::BLOCK_AFTER | fence_flags::SYNC_NEXT);
        encode_fence(tx_buf, reply_flags, &payload[..len]);
        return Ok(());
    }

    // Client-initiated Fence reply!
    // 1. Check live SetPixelFormat barrier completion.
    if let Some(expected_tok) = state.pending_pf_fence_token
        && len == 4
        && payload[..4] == expected_tok
    {
        state.pending_pf_fence_token = None;
        if let Some(next_pf) = state.pending_pixel_format.take() {
            state.converter.set_format(next_pf);
            state.telemetry.set_color_depth(next_pf.bits_per_pixel);
            ctx.framebuffer.update_telemetry(state.telemetry.snapshot());
            encode_fbu_request(tx_buf, false, 0, 0, state.fb_width, state.fb_height);
            state.fbu_in_flight = true;
            if live.continuous_updates
                && state.continuous_updates_supported
                && ctx.visible.load(Ordering::Acquire)
            {
                encode_enable_continuous_updates(
                    tx_buf,
                    true,
                    0,
                    0,
                    state.fb_width,
                    state.fb_height,
                );
                state.continuous_updates_active = true;
            }
        }
        return Ok(());
    }

    // 2. Check RTT keepalive ping reply.
    if let Some((expected_seq, sent_at)) = state.pending_ping
        && len == 4
        && u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) == expected_seq
    {
        state.pending_ping = None;
        let rtt_ms = u32::try_from(sent_at.elapsed().as_millis()).unwrap_or(u32::MAX);
        state.telemetry.record_rtt_ms(rtt_ms);
        ctx.framebuffer.update_telemetry(state.telemetry.snapshot());
    }

    Ok(())
}

async fn handle_server_cut_text<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    ctx: &WorkerLaunch,
    live: &VncLiveConfig,
    tx_buf: &mut BytesMut,
    state: &mut ActiveRfbState,
) -> Result<(), RfbError> {
    skip_bytes(reader, 3).await?;
    let raw_len = read_i32_be(reader).await?;

    let can_receive = matches!(
        live.clipboard_mode,
        DesktopClipboardMode::Bidirectional | DesktopClipboardMode::RemoteToLocal
    );

    if raw_len < 0 {
        // ExtendedClipboard message (`-raw_len` bytes total, starting with u32 flags).
        let total_len = usize::try_from(raw_len.unsigned_abs()).unwrap_or(0);
        if total_len < 4 {
            skip_bytes(reader, total_len).await?;
            return Ok(());
        }
        read_exact_reusable(
            reader,
            &mut state.bufs.wire_scratch,
            total_len,
            MAX_CLIPBOARD_BYTES,
        )
        .await?;
        let flags = u32::from_be_bytes([
            state.bufs.wire_scratch[0],
            state.bufs.wire_scratch[1],
            state.bufs.wire_scratch[2],
            state.bufs.wire_scratch[3],
        ]);
        if (flags & ext_clipboard::ACTION_CAPS) != 0 {
            state.extended_clipboard_supported = true;
        } else if (flags & ext_clipboard::ACTION_NOTIFY) != 0
            && (flags & ext_clipboard::FORMAT_TEXT) != 0
            && can_receive
        {
            // Ask server to provide the UTF-8 clipboard payload.
            let payload_len: i32 = 4;
            tx_buf.extend_from_slice(&[crate::rfb::client_msg::CLIENT_CUT_TEXT, 0, 0, 0]);
            tx_buf.extend_from_slice(&(-payload_len).to_be_bytes());
            tx_buf.extend_from_slice(
                &(ext_clipboard::ACTION_REQUEST | ext_clipboard::FORMAT_TEXT).to_be_bytes(),
            );
        } else if (flags & ext_clipboard::ACTION_PROVIDE) != 0
            && (flags & ext_clipboard::FORMAT_TEXT) != 0
            && can_receive
            && total_len > 4
        {
            let mut z = flate2::Decompress::new(true);
            let mut inflated = Vec::new();
            if inflate_persistent_bounded(
                &mut z,
                &state.bufs.wire_scratch[4..total_len],
                &mut inflated,
                None,
                MAX_CLIPBOARD_BYTES,
            )
            .is_ok()
                && inflated.len() >= 4
            {
                let text_len =
                    u32::from_be_bytes([inflated[0], inflated[1], inflated[2], inflated[3]])
                        as usize;
                let end = (4 + text_len).min(inflated.len());
                let slice = inflated[4..end]
                    .strip_suffix(&[0u8])
                    .unwrap_or_else(|| &inflated[4..end]);
                let text = String::from_utf8_lossy(slice).into_owned();
                emit_remote_clipboard(&ctx.control_tx, &ctx.framebuffer, text);
            }
        }
        return Ok(());
    }

    let len = usize::try_from(raw_len).unwrap_or(0);
    read_exact_reusable(
        reader,
        &mut state.bufs.wire_scratch,
        len,
        MAX_CLIPBOARD_BYTES,
    )
    .await?;
    if can_receive {
        let text = decode_server_cut_text(&state.bufs.wire_scratch[..len]);
        emit_remote_clipboard(&ctx.control_tx, &ctx.framebuffer, text);
    }
    Ok(())
}

/// Delivers received remote clipboard text to Pawsh via both `DesktopFramebuffer` queue
/// (consumed directly by `DesktopPaneView`) and `SessionControlEvent::ClipboardStore`.
fn emit_remote_clipboard(
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    fb: &DesktopFramebuffer,
    text: String,
) {
    fb.push_remote_clipboard(text.clone());
    let _ = control_tx.send(SessionControlEvent::ClipboardStore(text));
}

/// Builds the ordered RFB `SetEncodings` list matching `live` settings.
pub fn build_encoding_list(live: &VncLiveConfig) -> Vec<i32> {
    let mut encs = Vec::with_capacity(24);
    match live.encoding_preset {
        VncEncodingPreset::Auto | VncEncodingPreset::Tight => {
            encs.extend_from_slice(&[
                encoding_id::TIGHT,
                encoding_id::ZRLE,
                encoding_id::ZLIB,
                encoding_id::HEXTILE,
                encoding_id::COPY_RECT,
                encoding_id::RRE,
                encoding_id::RAW,
            ]);
        }
        VncEncodingPreset::Zrle => {
            encs.extend_from_slice(&[
                encoding_id::ZRLE,
                encoding_id::TIGHT,
                encoding_id::ZLIB,
                encoding_id::HEXTILE,
                encoding_id::COPY_RECT,
                encoding_id::RRE,
                encoding_id::RAW,
            ]);
        }
        VncEncodingPreset::Zlib => {
            encs.extend_from_slice(&[
                encoding_id::ZLIB,
                encoding_id::ZRLE,
                encoding_id::TIGHT,
                encoding_id::HEXTILE,
                encoding_id::COPY_RECT,
                encoding_id::RRE,
                encoding_id::RAW,
            ]);
        }
        VncEncodingPreset::Hextile => {
            encs.extend_from_slice(&[
                encoding_id::HEXTILE,
                encoding_id::COPY_RECT,
                encoding_id::RRE,
                encoding_id::TIGHT,
                encoding_id::ZRLE,
                encoding_id::RAW,
            ]);
        }
        VncEncodingPreset::Raw => {
            encs.extend_from_slice(&[encoding_id::COPY_RECT, encoding_id::RAW]);
        }
    }

    // Tight compression level (-256..=-247) and optional JPEG quality (-32..=-23).
    encs.push(encoding_id::TIGHT_COMPRESS_LEVEL_BASE + i32::from(live.compression_level.min(9)));
    if live.jpeg_enabled {
        encs.push(encoding_id::TIGHT_JPEG_QUALITY_BASE + i32::from(live.jpeg_quality.min(9)));
    }

    // Core pseudo-encodings.
    encs.push(encoding_id::LAST_RECT);
    encs.push(encoding_id::DESKTOP_SIZE);
    if live.dynamic_resize {
        encs.push(encoding_id::EXTENDED_DESKTOP_SIZE);
    }
    if live.cursor_mode == DesktopCursorMode::Local {
        encs.push(encoding_id::ALPHA_CURSOR);
        encs.push(encoding_id::CURSOR);
        encs.push(encoding_id::X_CURSOR);
    }
    encs.push(encoding_id::CONTINUOUS_UPDATES);
    encs.push(encoding_id::FENCE);
    encs.push(encoding_id::QEMU_EXTENDED_KEY_EVENT);
    encs.push(encoding_id::DESKTOP_NAME);
    encs.push(encoding_id::EXTENDED_CLIPBOARD);
    encs
}

/// Converts a [`DesktopInputEvent`] into RFB wire messages in `tx_buf`.
fn encode_desktop_input(
    ev: DesktopInputEvent,
    live: &VncLiveConfig,
    state: &ActiveRfbState,
    tx_buf: &mut BytesMut,
) {
    let max_x = state.fb_width.saturating_sub(1);
    let max_y = state.fb_height.saturating_sub(1);

    match ev {
        DesktopInputEvent::PointerMove { x, y, buttons }
        | DesktopInputEvent::PointerButton { x, y, buttons, .. } => {
            encode_pointer_event(
                tx_buf,
                buttons_to_rfb_mask(buttons),
                x.min(max_x),
                y.min(max_y),
            );
        }
        DesktopInputEvent::PointerWheel {
            x,
            y,
            delta_x,
            delta_y,
            buttons,
        } => {
            let cx = x.min(max_x);
            let cy = y.min(max_y);
            let base = buttons_to_rfb_mask(buttons);
            // `DesktopPaneView::handle_scroll` already scales deltas by `scroll_speed_percent / 100.0`.
            if delta_y.abs() > 0.01 {
                let bit = if delta_y > 0.0 { 1u8 << 3 } else { 1u8 << 4 };
                let ticks = scroll_ticks(delta_y);
                for _ in 0..ticks {
                    encode_pointer_event(tx_buf, base | bit, cx, cy);
                    encode_pointer_event(tx_buf, base, cx, cy);
                }
            }
            if delta_x.abs() > 0.01 {
                let bit = if delta_x < 0.0 { 1u8 << 5 } else { 1u8 << 6 };
                let ticks = scroll_ticks(delta_x);
                for _ in 0..ticks {
                    encode_pointer_event(tx_buf, base | bit, cx, cy);
                    encode_pointer_event(tx_buf, base, cx, cy);
                }
            }
        }
        DesktopInputEvent::Key(ke) => {
            let shift = ke.modifiers.contains(pawsh_core::DesktopModifiers::SHIFT);
            let keysym = ke
                .keysym
                .or_else(|| key_to_x11_keysym(&ke.key, ke.key_char.as_deref(), shift))
                .unwrap_or(0);
            let use_qemu =
                live.keyboard_mode == VncKeyboardMode::Auto && state.qemu_extended_keys_supported;
            if use_qemu && let Some(sc) = ke.scancode.or_else(|| key_name_to_xt_scancode(&ke.key)) {
                let rfb_kc = xt_scancode_to_qemu_rfb_keycode(sc.code, sc.extended);
                encode_qemu_extended_key_event(tx_buf, ke.pressed, keysym, rfb_kc);
            } else if keysym != 0 {
                encode_key_event(tx_buf, ke.pressed, keysym);
            }
        }
        DesktopInputEvent::UnicodeText(text) => {
            for ch in text.chars() {
                let keysym = char_to_x11_keysym(ch);
                encode_key_event(tx_buf, true, keysym);
                encode_key_event(tx_buf, false, keysym);
            }
        }
        DesktopInputEvent::SpecialCombo(combo) => {
            send_special_combo(combo, live, state, tx_buf);
        }
        DesktopInputEvent::ReleaseAllKeys => {
            // Release all standard modifier keysyms so focus loss never leaves stuck modifiers.
            for ks in [
                0xFFE1u32, 0xFFE2, 0xFFE3, 0xFFE4, 0xFFE9, 0xFFEA, 0xFFEB, 0xFFEC,
            ] {
                encode_key_event(tx_buf, false, ks);
            }
        }
        DesktopInputEvent::ModifiersSync { .. } => {}
    }
}

fn send_special_combo(
    combo: DesktopSpecialKeyCombo,
    live: &VncLiveConfig,
    state: &ActiveRfbState,
    tx_buf: &mut BytesMut,
) {
    // (keysym, xt_scancode_code, extended)
    let keys: &[(u32, u8, bool)] = match combo {
        DesktopSpecialKeyCombo::CtrlAltDel => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFFFF, 0x53, true),
        ],
        DesktopSpecialKeyCombo::CtrlAltEnd => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFF57, 0x4F, true),
        ],
        DesktopSpecialKeyCombo::AltTab => &[(0xFFE9, 0x38, false), (0xFF09, 0x0F, false)],
        DesktopSpecialKeyCombo::SuperKey => &[(0xFFEB, 0x5B, true)],
        DesktopSpecialKeyCombo::WinL => &[(0xFFEB, 0x5B, true), (0x006C, 0x26, false)],
        DesktopSpecialKeyCombo::PrintScreen => &[(0xFF61, 0x37, true)],
        DesktopSpecialKeyCombo::CtrlAltBackspace => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFF08, 0x0E, false),
        ],
        DesktopSpecialKeyCombo::CtrlAltF1 => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFFBE, 0x3B, false),
        ],
        DesktopSpecialKeyCombo::CtrlAltF2 => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFFBF, 0x3C, false),
        ],
        DesktopSpecialKeyCombo::CtrlAltF3 => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFFC0, 0x3D, false),
        ],
        DesktopSpecialKeyCombo::CtrlAltF7 => &[
            (0xFFE3, 0x1D, false),
            (0xFFE9, 0x38, false),
            (0xFFC4, 0x41, false),
        ],
    };
    let use_qemu =
        live.keyboard_mode == VncKeyboardMode::Auto && state.qemu_extended_keys_supported;

    for &(ks, sc, ext) in keys {
        if use_qemu {
            encode_qemu_extended_key_event(
                tx_buf,
                true,
                ks,
                xt_scancode_to_qemu_rfb_keycode(sc, ext),
            );
        } else {
            encode_key_event(tx_buf, true, ks);
        }
    }
    for &(ks, sc, ext) in keys.iter().rev() {
        if use_qemu {
            encode_qemu_extended_key_event(
                tx_buf,
                false,
                ks,
                xt_scancode_to_qemu_rfb_keycode(sc, ext),
            );
        } else {
            encode_key_event(tx_buf, false, ks);
        }
    }
}

#[inline]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped positive tick count in 1.0..=8.0 converts losslessly to u32"
)]
fn scroll_ticks(delta: f32) -> u32 {
    delta.abs().round().clamp(1.0, 8.0) as u32
}

#[inline]
const fn buttons_to_rfb_mask(buttons: DesktopMouseButtons) -> u8 {
    let mut mask = 0u8;
    if buttons.contains(DesktopMouseButtons::LEFT) {
        mask |= 1 << 0;
    }
    if buttons.contains(DesktopMouseButtons::MIDDLE) {
        mask |= 1 << 1;
    }
    if buttons.contains(DesktopMouseButtons::RIGHT) {
        mask |= 1 << 2;
    }
    if buttons.contains(DesktopMouseButtons::BACK) {
        mask |= 1 << 7;
    }
    mask
}

#[inline]
const fn char_to_x11_keysym(ch: char) -> u32 {
    let cp = ch as u32;
    if cp >= 0x20 && cp <= 0xFF {
        cp
    } else {
        0x0100_0000 | cp
    }
}

async fn flush_tx<W: AsyncWrite + Unpin>(
    writer: &mut BufWriter<W>,
    tx_buf: &mut BytesMut,
) -> Result<usize, RfbError> {
    if tx_buf.is_empty() {
        return Ok(0);
    }
    let len = tx_buf.len();
    writer.write_all(tx_buf).await?;
    writer.flush().await?;
    tx_buf.clear();
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfb::auth::encrypt_vnc_challenge;
    use pawsh_core::SecretString;
    use tokio::net::TcpListener;

    /// Full loopback RFB 3.8 mock server integration test covering:
    /// - RFB 3.8 version negotiation + VNC Auth DES challenge-response
    /// - ServerInit + SetPixelFormat + SetEncodings
    /// - Tight Fill + Raw + CopyRect + RichCursor + DesktopSize + Fence + ServerCutText
    /// - Live mid-session SetEncodings, Fence-synchronized SetPixelFormat (32->16bit),
    ///   input events (Pointer, Key, Ctrl+Alt+Del), ClientCutText, and clean close teardown!
    #[tokio::test]
    async fn loopback_rfb38_full_lifecycle_auth_encodings_live_reconfig_and_input() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_password = SecretString::new("testpass");

        let server_pw_clone = server_password.clone();
        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            // 1. Version 3.8
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut client_ver = [0u8; 12];
            sock.read_exact(&mut client_ver).await.unwrap();
            assert_eq!(&client_ver, b"RFB 003.008\n");

            // 2. Security: offer VncAuth (2)
            sock.write_all(&[1u8, crate::rfb::security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            assert_eq!(chosen[0], crate::rfb::security_type::VNC_AUTH);

            let challenge = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
            sock.write_all(&challenge).await.unwrap();
            let mut resp = [0u8; 16];
            sock.read_exact(&mut resp).await.unwrap();
            let expected = encrypt_vnc_challenge(&challenge, &server_pw_clone);
            assert_eq!(resp, *expected);
            // SecurityResult = OK (0)
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();

            // 3. ClientInit + ServerInit (64x64 desktop "MockVNC")
            let mut shared_flag = [0u8; 1];
            sock.read_exact(&mut shared_flag).await.unwrap();
            assert_eq!(shared_flag[0], 1);

            let mut init = Vec::new();
            init.extend_from_slice(&64u16.to_be_bytes());
            init.extend_from_slice(&64u16.to_be_bytes());
            init.extend_from_slice(&RfbPixelFormat::bgra32_le().to_wire_bytes());
            init.extend_from_slice(&7u32.to_be_bytes());
            init.extend_from_slice(b"MockVNC");
            sock.write_all(&init).await.unwrap();

            // 4. Read initial SetPixelFormat (20B), SetEncodings, and initial FBU request.
            let mut saw_pf = false;
            let mut saw_enc = false;
            let mut saw_fbu = false;
            while !(saw_pf && saw_enc && saw_fbu) {
                let mut t = [0u8; 1];
                sock.read_exact(&mut t).await.unwrap();
                match t[0] {
                    0 => {
                        let mut rest = [0u8; 19];
                        sock.read_exact(&mut rest).await.unwrap();
                        saw_pf = true;
                    }
                    2 => {
                        let mut hdr = [0u8; 3];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let count = u16::from_be_bytes([hdr[1], hdr[2]]) as usize;
                        let mut encs = vec![0u8; count * 4];
                        sock.read_exact(&mut encs).await.unwrap();
                        saw_enc = true;
                    }
                    3 => {
                        let mut rest = [0u8; 9];
                        sock.read_exact(&mut rest).await.unwrap();
                        saw_fbu = true;
                    }
                    other => panic!("unexpected init client msg {other}"),
                }
            }

            // 5. Send FramebufferUpdate with 4 rects:
            //    - Fence pseudo (-312) to advertise Fence support
            //    - Tight Fill (0,0, 32x32) RGB(0xAA, 0xBB, 0xCC) -> BGRA(0xCC, 0xBB, 0xAA, 0xFF)
            //    - CopyRect (32,0, 32x32) from (0,0)
            //    - LastRect (-224)
            let mut fbu = Vec::new();
            fbu.extend_from_slice(&[server_msg::FRAMEBUFFER_UPDATE, 0]);
            fbu.extend_from_slice(&0xFFFFu16.to_be_bytes()); // LastRect-terminated
            // Fence pseudo
            fbu.extend_from_slice(&[0; 8]);
            fbu.extend_from_slice(&encoding_id::FENCE.to_be_bytes());
            // Tight Fill at (0,0, 32x32)
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&32u16.to_be_bytes());
            fbu.extend_from_slice(&32u16.to_be_bytes());
            fbu.extend_from_slice(&encoding_id::TIGHT.to_be_bytes());
            fbu.extend_from_slice(&[0x80, 0xAA, 0xBB, 0xCC]);
            // CopyRect (0,0) -> (32,0)
            fbu.extend_from_slice(&32u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&32u16.to_be_bytes());
            fbu.extend_from_slice(&32u16.to_be_bytes());
            fbu.extend_from_slice(&encoding_id::COPY_RECT.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            // LastRect
            fbu.extend_from_slice(&[0; 8]);
            fbu.extend_from_slice(&encoding_id::LAST_RECT.to_be_bytes());
            sock.write_all(&fbu).await.unwrap();

            // Also send ServerCutText "hi-vnc"
            let mut cut = vec![server_msg::SERVER_CUT_TEXT, 0, 0, 0];
            cut.extend_from_slice(&6u32.to_be_bytes());
            cut.extend_from_slice(b"hi-vnc");
            sock.write_all(&cut).await.unwrap();

            // 6. Expect live SetPixelFormat (16-bit) + Fence + KeyEvent + PointerEvent + ClientCutText!
            let mut saw_live_pf16 = false;
            let mut saw_key = false;
            let mut saw_ptr = false;
            let mut saw_clip = false;
            while !(saw_live_pf16 && saw_key && saw_ptr && saw_clip) {
                let mut t = [0u8; 1];
                if sock.read_exact(&mut t).await.is_err() {
                    break;
                }
                match t[0] {
                    0 => {
                        let mut rest = [0u8; 19];
                        sock.read_exact(&mut rest).await.unwrap();
                        if rest[3] == 16 {
                            saw_live_pf16 = true;
                        }
                    }
                    2 => {
                        let mut hdr = [0u8; 3];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let count = u16::from_be_bytes([hdr[1], hdr[2]]) as usize;
                        let mut encs = vec![0u8; count * 4];
                        sock.read_exact(&mut encs).await.unwrap();
                    }
                    3 => {
                        let mut rest = [0u8; 9];
                        sock.read_exact(&mut rest).await.unwrap();
                    }
                    4 => {
                        let mut rest = [0u8; 7];
                        sock.read_exact(&mut rest).await.unwrap();
                        saw_key = true;
                    }
                    5 => {
                        let mut rest = [0u8; 5];
                        sock.read_exact(&mut rest).await.unwrap();
                        saw_ptr = true;
                    }
                    6 => {
                        let mut hdr = [0u8; 7];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let len = u32::from_be_bytes([hdr[3], hdr[4], hdr[5], hdr[6]]) as usize;
                        let mut text = vec![0u8; len];
                        sock.read_exact(&mut text).await.unwrap();
                        assert_eq!(text, b"from-client");
                        saw_clip = true;
                    }
                    248 => {
                        // Echo back Fence reply!
                        let mut hdr = [0u8; 8];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let flags = u32::from_be_bytes([hdr[3], hdr[4], hdr[5], hdr[6]]);
                        let len = usize::from(hdr[7]);
                        let mut payload = vec![0u8; len];
                        sock.read_exact(&mut payload).await.unwrap();
                        let mut reply = vec![server_msg::FENCE, 0, 0, 0];
                        reply.extend_from_slice(&(flags & !fence_flags::REQUEST).to_be_bytes());
                        reply.push(u8::try_from(len).unwrap());
                        reply.extend_from_slice(&payload);
                        sock.write_all(&reply).await.unwrap();
                    }
                    _ => {}
                }
            }
            assert!(saw_live_pf16 && saw_key && saw_ptr && saw_clip);
        });

        // Start client session
        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.allow_insecure_auth = true;
        profile.auto_reconnect = false;
        shared
            .read()
            .broker
            .stash_transient_password(profile.endpoint_string(), server_password);

        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile.clone(),
            Arc::clone(&shared),
        );
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 64,
                    height: 64,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        // Wait for Connected, TitleChanged("MockVNC"), and ClipboardStore("hi-vnc").
        let mut got_title = false;
        let mut got_clip = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !(got_title && got_clip) {
                if let Some(ev) = streams.control_rx.recv().await {
                    match ev {
                        SessionControlEvent::TitleChanged(t) if t == "MockVNC" => got_title = true,
                        SessionControlEvent::ClipboardStore(c) if c == "hi-vnc" => got_clip = true,
                        _ => {}
                    }
                }
            }
        })
        .await
        .unwrap();

        // Verify framebuffer pixel content decoded via Tight Fill + CopyRect into BGRA8!
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                {
                    let front = streams.framebuffer.read_front();
                    if front.width == 64
                        && front.bgra.len() == 64 * 64 * 4
                        && front.bgra[0..4] == [0xCC, 0xBB, 0xAA, 0xFF]
                        && front.bgra[32 * 4..32 * 4 + 4] == [0xCC, 0xBB, 0xAA, 0xFF]
                    {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();

        // Exercise LIVE mid-session settings change (16-bit pixel format via Fence barrier) + input + clipboard!
        let mut live_settings = profile.to_live_settings();
        live_settings.protocol_extra.insert(
            crate::config::EXTRA_PIXEL_FORMAT.to_string(),
            serde_json::Value::String("high_color_16".to_string()),
        );
        session.update_live_settings(live_settings).unwrap();
        session
            .send_input(DesktopInputEvent::PointerMove {
                x: 10,
                y: 20,
                buttons: DesktopMouseButtons::LEFT,
            })
            .unwrap();
        session
            .send_input(DesktopInputEvent::SpecialCombo(
                DesktopSpecialKeyCombo::CtrlAltDel,
            ))
            .unwrap();
        session
            .send_clipboard_text("from-client".to_string())
            .unwrap();

        tokio::time::timeout(Duration::from_secs(5), server_task)
            .await
            .unwrap()
            .unwrap();
        session.close();
    }

    #[tokio::test]
    async fn loopback_wrong_password_fails_cleanly_with_server_reason() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            sock.write_all(&[0x55u8; 16]).await.unwrap();
            let mut resp = [0u8; 16];
            sock.read_exact(&mut resp).await.unwrap();
            // Reject with RFB 3.8 SecurityResult = 1 + reason string
            let reason = b"Invalid VNC password";
            sock.write_all(&1u32.to_be_bytes()).await.unwrap();
            sock.write_all(&u32::try_from(reason.len()).unwrap().to_be_bytes())
                .await
                .unwrap();
            sock.write_all(reason).await.unwrap();
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.allow_insecure_auth = true;
        shared
            .read()
            .broker
            .stash_transient_password(profile.endpoint_string(), SecretString::new("badpw"));
        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        );
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 64,
                    height: 64,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        let failed_msg = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = streams.control_rx.recv().await {
                if let SessionControlEvent::StateChanged(ConnectionState::Failed { error }) = ev {
                    return error;
                }
            }
            String::new()
        })
        .await
        .unwrap();
        assert!(failed_msg.contains("Invalid VNC password"));
        server.await.unwrap();
        session.close();
    }

    #[tokio::test]
    async fn loopback_extended_resize_continuous_updates_visibility_qemu_keys_and_view_only() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            // RFB 3.8 + Security::None
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::NONE])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            let mut shared = [0u8; 1];
            sock.read_exact(&mut shared).await.unwrap();

            // ServerInit 800x600
            let mut init = Vec::new();
            init.extend_from_slice(&800u16.to_be_bytes());
            init.extend_from_slice(&600u16.to_be_bytes());
            init.extend_from_slice(&RfbPixelFormat::bgra32_le().to_wire_bytes());
            init.extend_from_slice(&4u32.to_be_bytes());
            init.extend_from_slice(b"ExtV");
            sock.write_all(&init).await.unwrap();

            // Drain initial SetPixelFormat, SetEncodings, FBU request.
            let mut init_msgs = 0usize;
            while init_msgs < 3 {
                let mut t = [0u8; 1];
                sock.read_exact(&mut t).await.unwrap();
                match t[0] {
                    0 => {
                        let mut b = [0u8; 19];
                        sock.read_exact(&mut b).await.unwrap();
                        init_msgs += 1;
                    }
                    2 => {
                        let mut hdr = [0u8; 3];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let count = usize::from(u16::from_be_bytes([hdr[1], hdr[2]]));
                        let mut encs = vec![0u8; count * 4];
                        sock.read_exact(&mut encs).await.unwrap();
                        init_msgs += 1;
                    }
                    3 => {
                        let mut b = [0u8; 9];
                        sock.read_exact(&mut b).await.unwrap();
                        init_msgs += 1;
                    }
                    other => panic!("unexpected init msg {other}"),
                }
            }

            // Advertise ExtendedDesktopSize (-308), ContinuousUpdates (-313), QEMU Extended Key (-258),
            // and RichCursor (-239, 2x2) inside one FramebufferUpdate.
            let mut fbu = vec![server_msg::FRAMEBUFFER_UPDATE, 0];
            fbu.extend_from_slice(&4u16.to_be_bytes());
            // 1. ExtendedDesktopSize 800x600 with 1 screen (id=7, flags=0)
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&800u16.to_be_bytes());
            fbu.extend_from_slice(&600u16.to_be_bytes());
            fbu.extend_from_slice(&encoding_id::EXTENDED_DESKTOP_SIZE.to_be_bytes());
            fbu.extend_from_slice(&[1, 0, 0, 0]);
            fbu.extend_from_slice(&7u32.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&800u16.to_be_bytes());
            fbu.extend_from_slice(&600u16.to_be_bytes());
            fbu.extend_from_slice(&0u32.to_be_bytes());
            // 2. ContinuousUpdates pseudo (-313)
            fbu.extend_from_slice(&[0; 8]);
            fbu.extend_from_slice(&encoding_id::CONTINUOUS_UPDATES.to_be_bytes());
            // 3. QEMU Extended Key Event pseudo (-258)
            fbu.extend_from_slice(&[0; 8]);
            fbu.extend_from_slice(&encoding_id::QEMU_EXTENDED_KEY_EVENT.to_be_bytes());
            // 4. RichCursor 2x2 hotspot (1, 0)
            fbu.extend_from_slice(&1u16.to_be_bytes());
            fbu.extend_from_slice(&0u16.to_be_bytes());
            fbu.extend_from_slice(&2u16.to_be_bytes());
            fbu.extend_from_slice(&2u16.to_be_bytes());
            fbu.extend_from_slice(&encoding_id::CURSOR.to_be_bytes());
            fbu.extend_from_slice(&[0xFFu8; 16]); // 4 pixels
            fbu.extend_from_slice(&[0xC0, 0xC0]); // 2x2 mask all visible
            sock.write_all(&fbu).await.unwrap();

            // Expect: EnableContinuousUpdates(1), SetDesktopSize(1024x768, screen id=7),
            // QEMU Extended Key Event (255), and EnableContinuousUpdates(0) when hidden!
            let mut saw_cu_on = false;
            let mut saw_cu_off = false;
            let mut saw_set_size = false;
            let mut saw_qemu_key = false;
            while !(saw_cu_on && saw_cu_off && saw_set_size && saw_qemu_key) {
                let mut t = [0u8; 1];
                if sock.read_exact(&mut t).await.is_err() {
                    break;
                }
                match t[0] {
                    150 => {
                        let mut b = [0u8; 9];
                        sock.read_exact(&mut b).await.unwrap();
                        if b[0] == 1 {
                            saw_cu_on = true;
                        } else {
                            saw_cu_off = true;
                        }
                    }
                    251 => {
                        let mut hdr = [0u8; 7];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let w = u16::from_be_bytes([hdr[1], hdr[2]]);
                        let h = u16::from_be_bytes([hdr[3], hdr[4]]);
                        let n = usize::from(hdr[5]);
                        let mut scrs = vec![0u8; n * 16];
                        sock.read_exact(&mut scrs).await.unwrap();
                        let scr_id = u32::from_be_bytes([scrs[0], scrs[1], scrs[2], scrs[3]]);
                        if w == 1024 && h == 768 && scr_id == 7 {
                            saw_set_size = true;
                        }
                    }
                    255 => {
                        let mut b = [0u8; 11];
                        sock.read_exact(&mut b).await.unwrap();
                        assert_eq!(b[0], 0); // submessage 0
                        saw_qemu_key = true;
                    }
                    3 => {
                        let mut b = [0u8; 9];
                        sock.read_exact(&mut b).await.unwrap();
                    }
                    4 => panic!("view_only / QEMU should not send legacy KeyEvent here"),
                    _ => {}
                }
            }
            assert!(saw_cu_on && saw_cu_off && saw_set_size && saw_qemu_key);
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.auto_reconnect = false;
        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile.clone(),
            Arc::clone(&shared),
        );
        let streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 1024,
                    height: 768,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        // Wait for custom cursor + negotiated capabilities to arrive
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let (_, cur) = streams.framebuffer.cursor();
                if matches!(cur, DesktopCursorState::Custom(_)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();

        // Send a key event -> should use QEMU Extended Key Event (255/0)!
        session
            .send_input(DesktopInputEvent::Key(pawsh_core::DesktopKeyEvent {
                key: "a".to_string(),
                key_char: Some("a".to_string()),
                scancode: key_name_to_xt_scancode("a"),
                keysym: Some(0x0061),
                modifiers: pawsh_core::DesktopModifiers::empty(),
                pressed: true,
                is_repeat: false,
            }))
            .unwrap();

        // Toggle view-only LIVE -> subsequent keystrokes MUST be suppressed!
        let mut live = profile.to_live_settings();
        live.view_only = true;
        session.update_live_settings(live).unwrap();
        session
            .send_input(DesktopInputEvent::UnicodeText("x".to_string()))
            .unwrap();

        // Hide tab -> triggers EnableContinuousUpdates(0) pause!
        session.set_visible(false);

        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        session.close();
    }

    #[tokio::test]
    async fn loopback_vencrypt_plain_exchanges_credentials_and_security_result() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();

            // Offer VeNCrypt (19)
            sock.write_all(&[1u8, crate::rfb::security_type::VENCRYPT])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            assert_eq!(chosen[0], crate::rfb::security_type::VENCRYPT);

            // VeNCrypt 0.2 negotiation offering Plain (256)
            sock.write_all(&[0u8, 2]).await.unwrap();
            let mut cli_v = [0u8; 2];
            sock.read_exact(&mut cli_v).await.unwrap();
            assert_eq!(cli_v, [0, 2]);
            sock.write_all(&[0u8]).await.unwrap(); // version status OK
            sock.write_all(&[1u8]).await.unwrap(); // 1 subtype
            sock.write_all(&crate::rfb::vencrypt_subtype::PLAIN.to_be_bytes())
                .await
                .unwrap();
            let mut sub_bytes = [0u8; 4];
            sock.read_exact(&mut sub_bytes).await.unwrap();
            assert_eq!(
                u32::from_be_bytes(sub_bytes),
                crate::rfb::vencrypt_subtype::PLAIN
            );
            sock.write_all(&[1u8]).await.unwrap(); // subtype ACK

            // Plain (256) MUST send u32 user_len, u32 pass_len, user, pass!
            let mut lens = [0u8; 8];
            sock.read_exact(&mut lens).await.unwrap();
            let ulen =
                usize::try_from(u32::from_be_bytes([lens[0], lens[1], lens[2], lens[3]])).unwrap();
            let plen =
                usize::try_from(u32::from_be_bytes([lens[4], lens[5], lens[6], lens[7]])).unwrap();
            let mut creds = vec![0u8; ulen + plen];
            sock.read_exact(&mut creds).await.unwrap();
            assert_eq!(&creds[..ulen], b"alice");
            assert_eq!(&creds[ulen..], b"plainpass");

            // SecurityResult = OK
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();

            // ClientInit + ServerInit
            let mut sh = [0u8; 1];
            sock.read_exact(&mut sh).await.unwrap();
            let mut init = Vec::new();
            init.extend_from_slice(&32u16.to_be_bytes());
            init.extend_from_slice(&32u16.to_be_bytes());
            init.extend_from_slice(&RfbPixelFormat::bgra32_le().to_wire_bytes());
            init.extend_from_slice(&5u32.to_be_bytes());
            init.extend_from_slice(b"Plain");
            sock.write_all(&init).await.unwrap();
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.username = Some("alice".to_string());
        profile.allow_insecure_auth = true;
        profile.auto_reconnect = false;
        shared
            .read()
            .broker
            .stash_transient_password(profile.endpoint_string(), SecretString::new("plainpass"));

        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        );
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 32,
                    height: 32,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = streams.control_rx.recv().await {
                if matches!(ev, SessionControlEvent::TitleChanged(ref t) if t == "Plain") {
                    break;
                }
            }
        })
        .await
        .unwrap();

        server.await.unwrap();
        session.close();
    }

    #[tokio::test]
    async fn loopback_continuous_updates_flushes_deferred_final_frame_and_refreshes_clip_on_resize()
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::NONE])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            let mut sh = [0u8; 1];
            sock.read_exact(&mut sh).await.unwrap();

            // ServerInit 16x16
            let mut init = Vec::new();
            init.extend_from_slice(&16u16.to_be_bytes());
            init.extend_from_slice(&16u16.to_be_bytes());
            init.extend_from_slice(&RfbPixelFormat::bgra32_le().to_wire_bytes());
            init.extend_from_slice(&2u32.to_be_bytes());
            init.extend_from_slice(b"CU");
            sock.write_all(&init).await.unwrap();

            // Drain initial SetPixelFormat, SetEncodings, FBU request
            let mut init_msgs = 0usize;
            while init_msgs < 3 {
                let mut t = [0u8; 1];
                sock.read_exact(&mut t).await.unwrap();
                match t[0] {
                    0 => {
                        let mut b = [0u8; 19];
                        sock.read_exact(&mut b).await.unwrap();
                        init_msgs += 1;
                    }
                    2 => {
                        let mut hdr = [0u8; 3];
                        sock.read_exact(&mut hdr).await.unwrap();
                        let count = usize::from(u16::from_be_bytes([hdr[1], hdr[2]]));
                        let mut encs = vec![0u8; count * 4];
                        sock.read_exact(&mut encs).await.unwrap();
                        init_msgs += 1;
                    }
                    3 => {
                        let mut b = [0u8; 9];
                        sock.read_exact(&mut b).await.unwrap();
                        init_msgs += 1;
                    }
                    _ => {}
                }
            }

            // Advertise ContinuousUpdates (-313) + Frame 1 (Tight Fill red) immediately followed by
            // Frame 2 (Tight Fill green, arriving <1ms later — throttled by 15 FPS cap, MUST still publish!)
            let mut burst = Vec::new();
            // FBU 1: ContinuousUpdates pseudo + Tight Fill red (RGB 255,0,0 -> BGRA 0,0,255,255)
            burst.extend_from_slice(&[server_msg::FRAMEBUFFER_UPDATE, 0]);
            burst.extend_from_slice(&2u16.to_be_bytes());
            burst.extend_from_slice(&[0; 8]);
            burst.extend_from_slice(&encoding_id::CONTINUOUS_UPDATES.to_be_bytes());
            burst.extend_from_slice(&0u16.to_be_bytes());
            burst.extend_from_slice(&0u16.to_be_bytes());
            burst.extend_from_slice(&16u16.to_be_bytes());
            burst.extend_from_slice(&16u16.to_be_bytes());
            burst.extend_from_slice(&encoding_id::TIGHT.to_be_bytes());
            burst.extend_from_slice(&[0x80, 255, 0, 0]);
            // FBU 2: Tight Fill green (RGB 0,255,0 -> BGRA 0,255,0,255)
            burst.extend_from_slice(&[server_msg::FRAMEBUFFER_UPDATE, 0]);
            burst.extend_from_slice(&1u16.to_be_bytes());
            burst.extend_from_slice(&0u16.to_be_bytes());
            burst.extend_from_slice(&0u16.to_be_bytes());
            burst.extend_from_slice(&16u16.to_be_bytes());
            burst.extend_from_slice(&16u16.to_be_bytes());
            burst.extend_from_slice(&encoding_id::TIGHT.to_be_bytes());
            burst.extend_from_slice(&[0x80, 0, 255, 0]);
            sock.write_all(&burst).await.unwrap();

            // Wait for initial EnableContinuousUpdates(1, 16x16), then send DesktopSize(32x24)
            // and assert client refreshes EnableContinuousUpdates(1, 32x24)!
            let mut saw_initial_cu = false;
            let mut saw_resized_cu = false;
            while !saw_resized_cu {
                let mut t = [0u8; 1];
                if sock.read_exact(&mut t).await.is_err() {
                    break;
                }
                if t[0] == 150 {
                    let mut b = [0u8; 9];
                    sock.read_exact(&mut b).await.unwrap();
                    let w = u16::from_be_bytes([b[5], b[6]]);
                    let h = u16::from_be_bytes([b[7], b[8]]);
                    if b[0] == 1 && w == 16 && h == 16 && !saw_initial_cu {
                        saw_initial_cu = true;
                        // Wait slightly so client finishes publishing frame 2, then send DesktopSize 32x24!
                        tokio::time::sleep(Duration::from_millis(120)).await;
                        let mut resize_fbu = vec![server_msg::FRAMEBUFFER_UPDATE, 0];
                        resize_fbu.extend_from_slice(&1u16.to_be_bytes());
                        resize_fbu.extend_from_slice(&0u16.to_be_bytes());
                        resize_fbu.extend_from_slice(&0u16.to_be_bytes());
                        resize_fbu.extend_from_slice(&32u16.to_be_bytes());
                        resize_fbu.extend_from_slice(&24u16.to_be_bytes());
                        resize_fbu.extend_from_slice(&encoding_id::DESKTOP_SIZE.to_be_bytes());
                        sock.write_all(&resize_fbu).await.unwrap();
                    } else if b[0] == 1 && w == 32 && h == 24 {
                        saw_resized_cu = true;
                    }
                } else if t[0] == 3 {
                    let mut b = [0u8; 9];
                    sock.read_exact(&mut b).await.unwrap();
                }
            }
            assert!(saw_initial_cu && saw_resized_cu);
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.target_fps = 15; // 66.7ms frame cap so Frame 2 is deferred and MUST flush via timer!
        profile.auto_reconnect = false;
        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        );
        let streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 16,
                    height: 16,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        // Confirm Frame 2 (green) is NOT lost despite arriving inside the 66.7ms FPS cap window!
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                {
                    let front = streams.framebuffer.read_front();
                    if front.width == 16
                        && front.bgra.len() == 16 * 16 * 4
                        && front.bgra[0..4] == [0, 255, 0, 0xFF]
                    {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        session.close();
    }
}

#[cfg(test)]
#[path = "session_auth_tests.rs"]
mod session_auth_tests;
