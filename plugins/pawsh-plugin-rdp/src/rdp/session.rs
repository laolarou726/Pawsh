//! High-performance async RDP [`DesktopSession`] and [`DesktopSessionProvider`]
//! built on `ironrdp-connector`, `ironrdp-session`, `ironrdp-tokio`, `ironrdp-tls` (`rustls-ring`),
//! `ironrdp-egfx` (pure Rust), `ironrdp-displaycontrol`, `ironrdp-cliprdr`, and `ironrdp-input`.

use crate::SCHEME_RDP;
use crate::config::{
    RdpAudioMode, RdpGraphicsPipeline, RdpLiveRuntimeSettings, RdpProfile, RdpReconnectPolicy,
    RdpSecurityProtocol, RdpTlsCertPolicy, clamp_rdp_dimensions,
};
use crate::gateway::{
    RdgConnectParams, RdgCredentialVault, RdgError, RdgTunnelStream, connect_rdg_tls_tunnel,
    gateway_launch_secret_key,
};
use crate::i18n::RdpKey;
use crate::multi_monitor::build_display_control_layout;
use crate::plugin::{ActiveRdpPrompt, RdpCredentialSubmission, RdpSharedState};
use crate::rdp::cliprdr::{PawshCliprdrBackend, RdpClipboardShared};
use crate::rdp::connector_cfg::build_connector_config;
use crate::rdp::egfx::{EgfxTelemetryHandle, PawshEgfxHandler};
use crate::rdp::framebuffer::{
    DirtyRegionAccumulator, MAX_DISJOINT_DIRTY_RECTS, convert_rdp_pointer_to_cursor,
    new_bgra_decoded_image, sync_decoded_image_to_backbuffer,
};
use crate::rdp::input::RdpInputTranslator;
use crate::rdp::telemetry::RdpTelemetryTracker;
use crate::rdp::tls::{
    RdpTlsError, TlsCertPromptInfo, TlsTrustDecision, upgrade_rdp_tls_nonblocking,
};
use crate::rdpdr::{
    PawshRdpdrProcessor, RdpdrSharedState, SandboxedDriveRoot, run_rdpdr_io_worker,
};
use crate::rdpsnd::{PawshRdpsndProcessor, RdpAudioShared};
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_cliprdr::backend::ClipboardMessage;
use ironrdp_connector::connection_activation::ConnectionActivationState;
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    ClientConnector, ClientConnectorState, ConnectionOutcome, ConnectionResult, ConnectorError,
    ConnectorErrorExt, ConnectorResult, Sequence as _, ServerName,
};
use ironrdp_core::WriteBuf;
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_pdu::nego::SecurityProtocol;
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, DrawingOrdersConfig};
use ironrdp_svc::{SvcMessage, SvcProcessorMessages};
use ironrdp_tls::TlsStream;
use ironrdp_tokio::{
    FramedWrite as _, NetworkClient, TokioFramed, connect_begin, connect_finalize,
    mark_as_upgraded, single_sequence_step, split_tokio_framed, unsplit_tokio_framed,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning, ConnectionTechDetail,
    SessionConnectionInfo,
};
use pawsh_core::{
    ConnectionState, DesktopBackBuffer, DesktopCapabilities, DesktopClipboardMode,
    DesktopCursorState, DesktopFramebuffer, DesktopInputEvent, DesktopLiveSettings,
    DesktopMouseButtons, DesktopSession, DesktopSessionStreams, DesktopSize, SecretString,
    SessionControlEvent, SessionId, SessionNotice, SessionTarget, TransportError,
    TransportPluginEvent,
};
use pawsh_plugin_api::{
    DesktopSessionProvider, EphemeralTunnelHandle, EphemeralTunnelRequest, SshJumpTunnelError,
};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_rustls::client::TlsStream as TokioTlsStream;

/// Plugin event kind emitted by [`RdpSession`] on `SessionControlEvent::PluginEvent`.
pub const RDP_EVENT_KIND: &str = "rdp.event";

/// Default timeout for interactive RDP TOFU certificate & credential prompts so abandoned
/// prompts never hang or leak session state.
pub const DEFAULT_RDP_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// Error returned when an interactive async RDP prompt does not yield a user decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RdpPromptError {
    #[error("prompt timed out after {}s", .0.as_secs().max(1))]
    TimedOut(Duration),
    #[error("prompt cancelled")]
    Cancelled,
}

/// Bounded queue capacity for discrete non-move input events (keys, clicks, wheel, combos).
const WORKER_INPUT_CAPACITY: usize = 512;

/// Presence bit in the lock-free coalesced `PointerMove` atomic slot.
const POINTER_MOVE_PRESENT: u64 = 1u64 << 63;

/// Debounce delay before issuing an MS-RDPEDISP resize request during pane drags.
const DISP_RESIZE_DEBOUNCE_MS: u64 = 150;

/// Maximum automatic reconnect attempts before transitioning to Failed/Disconnected.
const MAX_AUTO_RECONNECT_ATTEMPTS: u32 = 6;

/// Live per-session diagnostics exposed to the RDP live drawer and status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RdpSessionDiagnostics {
    pub endpoint: String,
    pub security_label: String,
    pub tls_cipher: Option<String>,
    pub active_codec: String,
    pub disp_ready: bool,
    pub cliprdr_ready: bool,
    pub egfx_active: bool,
    pub rdpsnd_ready: bool,
    pub audio_muted: bool,
    pub rdpdr_ready: bool,
    pub width: u32,
    pub height: u32,
    pub color_depth_bits: u8,
    /// Optional active SSH jump-tunnel badge (`"via <ssh-host> -> 127.0.0.1:<port>"`).
    pub via_ssh_badge: Option<String>,
    /// Optional active RD Gateway badge (`"RDG <gateway-host>:<port>"`).
    pub gateway_badge: Option<String>,
}

/// Plugin-private events emitted over `SessionControlEvent::PluginEvent` (strictly secret-free).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RdpPluginEvent {
    DiagnosticsUpdated(RdpSessionDiagnostics),
    PromptQueued,
    PromptDismissed,
    SaveKnownHost {
        endpoint: String,
        sha256_fingerprint: String,
    },
}

impl RdpPluginEvent {
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        TransportPluginEvent::new(SCHEME_RDP, session_id, RDP_EVENT_KIND, self)
    }

    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != SCHEME_RDP || event.kind != RDP_EVENT_KIND {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }
}

/// High-priority control commands delivered on an unbounded channel (NEVER dropped under input flood).
enum RdpControlCmd {
    Resize(DesktopSize),
    UpdateLiveSettings(DesktopLiveSettings),
    LocalClipboardText(String),
    RequestFullRefresh,
    SetVisible(bool),
    Close,
}

#[inline]
fn pack_pointer_move(x: u16, y: u16, buttons: DesktopMouseButtons) -> u64 {
    POINTER_MOVE_PRESENT | u64::from(x) | (u64::from(y) << 16) | (u64::from(buttons.bits()) << 32)
}

#[inline]
fn unpack_pointer_move(packed: u64) -> Option<DesktopInputEvent> {
    if packed & POINTER_MOVE_PRESENT == 0 {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "packed fields are explicitly bit-masked to u16/u8 widths"
    )]
    let x = (packed & 0xFFFF) as u16;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "packed fields are explicitly bit-masked to u16/u8 widths"
    )]
    let y = ((packed >> 16) & 0xFFFF) as u16;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "packed fields are explicitly bit-masked to u16/u8 widths"
    )]
    let buttons_bits = ((packed >> 32) & 0xFF) as u8;
    Some(DesktopInputEvent::PointerMove {
        x,
        y,
        buttons: DesktopMouseButtons::from_bits_truncate(buttons_bits),
    })
}

/// Underlying network transport carrying the RDP byte stream (direct TCP/SSH-tunnel or HTTPS RD Gateway).
enum BaseTransport {
    Tcp(TcpStream),
    Gateway(Box<RdgTunnelStream<TokioTlsStream<TcpStream>>>),
}

impl BaseTransport {
    fn local_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Tcp(s) => s.local_addr(),
            Self::Gateway(g) => Ok(g.local_addr()),
        }
    }
}

impl AsyncRead for BaseTransport {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            Self::Gateway(g) => Pin::new(g.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for BaseTransport {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            Self::Gateway(g) => Pin::new(g.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            Self::Gateway(g) => Pin::new(g.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            Self::Gateway(g) => Pin::new(g.as_mut()).poll_shutdown(cx),
        }
    }
}

/// Unified async stream supporting both Enhanced Security (TLS/NLA) and opt-in legacy Standard RDP,
/// over either a direct TCP socket or an HTTPS RD Gateway tunnel.
enum RdpStream {
    Plain(BaseTransport),
    Tls(Box<TlsStream<BaseTransport>>),
}

impl AsyncRead for RdpStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for RdpStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// Minimal `NetworkClient` for NTLM CredSSP (no external HTTP KDC proxy required).
struct NoopNetworkClient;

impl NetworkClient for NoopNetworkClient {
    fn send(&mut self, request: &NetworkRequest) -> impl Future<Output = ConnectorResult<Vec<u8>>> {
        let protocol = request.protocol;
        std::future::ready(Err(ConnectorError::reason(
            "CredSSP network client",
            format!(
                "external KDC proxy request ({protocol:?}) is not configured; using NTLM authentication"
            ),
        )))
    }
}

/// [`DesktopSessionProvider`] registering the `"rdp"` scheme with Pawsh's `PluginHost`.
pub struct RdpSessionProvider {
    shared: Arc<RwLock<RdpSharedState>>,
}

impl RdpSessionProvider {
    pub fn new(shared: Arc<RwLock<RdpSharedState>>) -> Self {
        Self { shared }
    }
}

impl DesktopSessionProvider for RdpSessionProvider {
    fn scheme(&self) -> &'static str {
        SCHEME_RDP
    }

    fn create_desktop_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn DesktopSession>, TransportError> {
        let profile = RdpProfile::from_session_target(target)?;
        Ok(Box::new(RdpSession::new(
            session_id,
            profile,
            Arc::clone(&self.shared),
        )))
    }
}

/// High-performance pure-Rust RDP [`DesktopSession`].
pub struct RdpSession {
    session_id: SessionId,
    profile: RdpProfile,
    target: SessionTarget,
    shared: Arc<RwLock<RdpSharedState>>,
    ctrl_tx: Mutex<Option<mpsc::UnboundedSender<RdpControlCmd>>>,
    input_tx: Mutex<Option<mpsc::Sender<DesktopInputEvent>>>,
    pending_move: Arc<AtomicU64>,
    move_notify: Arc<Notify>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
    gateway_secret_consumed: Arc<AtomicBool>,
}

impl RdpSession {
    pub fn new(
        session_id: SessionId,
        profile: RdpProfile,
        shared: Arc<RwLock<RdpSharedState>>,
    ) -> Self {
        let target = profile.to_session_target();
        Self {
            session_id,
            profile,
            target,
            shared,
            ctrl_tx: Mutex::new(None),
            input_tx: Mutex::new(None),
            pending_move: Arc::new(AtomicU64::new(0)),
            move_notify: Arc::new(Notify::new()),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
            gateway_secret_consumed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn base_capabilities(&self) -> DesktopCapabilities {
        let mut caps = DesktopCapabilities::DYNAMIC_RESIZE
            | DesktopCapabilities::CUSTOM_CURSOR
            | DesktopCapabilities::FORCE_FULL_REFRESH
            | DesktopCapabilities::UNICODE_KEY_INPUT
            | DesktopCapabilities::SCANCODE_KEY_INPUT;
        if !self.profile.disable_clipboard_channel {
            caps |= DesktopCapabilities::CLIPBOARD_SYNC;
        }
        if self.profile.security_protocol != RdpSecurityProtocol::StandardRdp {
            caps |= DesktopCapabilities::TLS_ENCRYPTED;
        }
        caps
    }

    fn send_ctrl(&self, cmd: RdpControlCmd) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let guard = self.ctrl_tx.lock();
        let tx = guard.as_ref().ok_or(TransportError::Closed)?;
        tx.send(cmd).map_err(|_| TransportError::Closed)
    }

    fn send_discrete_input(&self, event: DesktopInputEvent) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let guard = self.input_tx.lock();
        let tx = guard.as_ref().ok_or(TransportError::Closed)?;
        match tx.try_send(event) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(TransportError::Closed),
        }
    }
}

impl DesktopSession for RdpSession {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    fn capabilities(&self) -> DesktopCapabilities {
        self.base_capabilities()
    }

    fn initial_live_settings(&self) -> DesktopLiveSettings {
        self.profile.to_live_settings()
    }

    fn start(
        &mut self,
        runtime: &tokio::runtime::Handle,
        initial_viewport: DesktopSize,
    ) -> Result<DesktopSessionStreams, TransportError> {
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "RDP session already started".to_string(),
            ));
        }

        if let Err(err) = self.profile.validate() {
            if !self.gateway_secret_consumed.swap(true, Ordering::AcqRel) {
                clear_staged_gateway_secret(&self.shared, &self.profile);
            }
            return Err(TransportError::ConnectionFailed(err.to_string()));
        }

        let (init_w, init_h) = self
            .profile
            .resolution_mode
            .resolve_dimensions(initial_viewport);
        let framebuffer = Arc::new(DesktopFramebuffer::new(
            u32::from(init_w),
            u32::from(init_h),
        ));
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let (input_tx, input_rx) = mpsc::channel(WORKER_INPUT_CAPACITY);

        self.pending_move.store(0, Ordering::Release);
        *self.ctrl_tx.lock() = Some(ctrl_tx);
        *self.input_tx.lock() = Some(input_tx);
        self.closed.store(false, Ordering::Release);

        let worker_ctx = WorkerBootstrap {
            session_id: self.session_id,
            profile: self.profile.clone(),
            initial_viewport,
            base_caps: self.base_capabilities(),
            shared: Arc::clone(&self.shared),
            framebuffer: Arc::clone(&framebuffer),
            control_tx,
            ctrl_rx,
            input_rx,
            pending_move: Arc::clone(&self.pending_move),
            move_notify: Arc::clone(&self.move_notify),
            closed: Arc::clone(&self.closed),
            gateway_secret_consumed: Arc::clone(&self.gateway_secret_consumed),
        };

        // Run each RDP session's I/O + software codec pipeline (RemoteFX/ClearCodec/Planar/ZGFX)
        // on a dedicated blocking-pool thread with its own lightweight current-thread Tokio reactor.
        // This keeps CPU-bound bitmap decoding and synchronous rustls TOFU callbacks off Pawsh's
        // shared async pool and off the GPUI UI thread, while remaining safe under both multi-thread
        // and single-thread runtimes.
        runtime.spawn_blocking(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(session_rt) => {
                    session_rt.block_on(run_rdp_session_supervisor(worker_ctx));
                }
                Err(err) => {
                    let msg = format!("failed to initialize RDP session reactor: {err}");
                    tracing::error!(session_id = %worker_ctx.session_id, error = %msg, "RDP session reactor init failed");
                    let _ = worker_ctx
                        .control_tx
                        .send(SessionControlEvent::Error(msg.clone()));
                    let _ = worker_ctx
                        .control_tx
                        .send(SessionControlEvent::StateChanged(ConnectionState::Failed {
                            error: msg,
                        }));
                }
            }
        });

        Ok(DesktopSessionStreams {
            framebuffer,
            control_rx,
        })
    }

    fn send_input(&self, event: DesktopInputEvent) -> Result<(), TransportError> {
        if let DesktopInputEvent::PointerMove { x, y, buttons } = event {
            if self.closed.load(Ordering::Acquire) {
                return Err(TransportError::Closed);
            }
            // Coalesce high-frequency (up to 1000 Hz) mouse motion outside the control channel
            // in a single lock-free atomic swap so control commands are never delayed or dropped.
            let prev = self
                .pending_move
                .swap(pack_pointer_move(x, y, buttons), Ordering::AcqRel);
            if prev == 0 {
                self.move_notify.notify_one();
            }
            return Ok(());
        }
        self.send_discrete_input(event)
    }

    fn request_resize(&self, size: DesktopSize) -> Result<(), TransportError> {
        self.send_ctrl(RdpControlCmd::Resize(size))
    }

    fn update_live_settings(&self, settings: DesktopLiveSettings) -> Result<(), TransportError> {
        self.send_ctrl(RdpControlCmd::UpdateLiveSettings(settings))
    }

    fn send_clipboard_text(&self, text: String) -> Result<(), TransportError> {
        self.send_ctrl(RdpControlCmd::LocalClipboardText(text))
    }

    fn request_full_refresh(&self) -> Result<(), TransportError> {
        self.send_ctrl(RdpControlCmd::RequestFullRefresh)
    }

    fn set_visible(&self, visible: bool) {
        let _ = self.send_ctrl(RdpControlCmd::SetVisible(visible));
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if !self.gateway_secret_consumed.swap(true, Ordering::AcqRel) {
            clear_staged_gateway_secret(&self.shared, &self.profile);
        }
        self.shared
            .read()
            .cancel_prompts_for_session(self.session_id);
        let ctrl_tx = self.ctrl_tx.lock().take();
        if let Some(tx) = ctrl_tx {
            let _ = tx.send(RdpControlCmd::Close);
        }
        drop(self.input_tx.lock().take());
        self.move_notify.notify_one();
    }
}

impl Drop for RdpSession {
    fn drop(&mut self) {
        self.close();
    }
}

struct WorkerBootstrap {
    session_id: SessionId,
    profile: RdpProfile,
    initial_viewport: DesktopSize,
    base_caps: DesktopCapabilities,
    shared: Arc<RwLock<RdpSharedState>>,
    framebuffer: Arc<DesktopFramebuffer>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    ctrl_rx: mpsc::UnboundedReceiver<RdpControlCmd>,
    input_rx: mpsc::Receiver<DesktopInputEvent>,
    pending_move: Arc<AtomicU64>,
    move_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    gateway_secret_consumed: Arc<AtomicBool>,
}

fn clear_staged_gateway_secret(shared: &Arc<RwLock<RdpSharedState>>, profile: &RdpProfile) {
    let gw = &profile.gateway;
    if gw.enabled && !gw.use_same_credentials && !gw.host.trim().is_empty() {
        let key = gateway_launch_secret_key(
            &gw.host,
            gw.port,
            gw.username.as_deref().unwrap_or_default(),
        );
        shared.read().gateway_launch_secrets.lock().remove(&key);
    }
}

struct StagedGatewaySecretGuard {
    shared: Arc<RwLock<RdpSharedState>>,
    profile: RdpProfile,
    consumed: Arc<AtomicBool>,
}

impl Drop for StagedGatewaySecretGuard {
    fn drop(&mut self) {
        if !self.consumed.swap(true, Ordering::AcqRel) {
            clear_staged_gateway_secret(&self.shared, &self.profile);
        }
    }
}

enum SessionLoopOutcome {
    ClosedByUser,
    GracefulDisconnect(String),
    TransportLost(String),
    Fatal(String),
}

async fn run_rdp_session_supervisor(mut ctx: WorkerBootstrap) {
    let _gw_secret_guard = StagedGatewaySecretGuard {
        shared: Arc::clone(&ctx.shared),
        profile: ctx.profile.clone(),
        consumed: Arc::clone(&ctx.gateway_secret_consumed),
    };
    let endpoint = ctx.profile.endpoint_string();
    tracing::info!(
        session_id = %ctx.session_id,
        %endpoint,
        security = ?ctx.profile.security_protocol,
        "starting RDP session"
    );
    let mut live =
        RdpLiveRuntimeSettings::from_live_settings(&ctx.profile.to_live_settings(), &ctx.profile);
    let mut current_viewport = ctx.initial_viewport;
    let mut visible = true;

    // 1. Check staged transient credentials from Connect modal (zeroized SecretString).
    let mut creds: Option<RdpCredentialSubmission> =
        ctx.shared.read().launch_secrets.lock().take(&endpoint);

    let needs_initial_creds = matches!(
        ctx.profile.security_protocol,
        RdpSecurityProtocol::Auto | RdpSecurityProtocol::Nla
    );

    if creds.is_none() && needs_initial_creds {
        let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Authenticating,
        ));
        let reply_rx = enqueue_credentials_prompt(
            ctx.session_id,
            &ctx.profile,
            &ctx.shared,
            &ctx.control_tx,
            &endpoint,
            None,
        );
        let cred_res = tokio::select! {
            biased;
            () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => Err(RdpPromptError::Cancelled),
            res = tokio::time::timeout(DEFAULT_RDP_PROMPT_TIMEOUT, reply_rx) => match res {
                Ok(Ok(Some(submitted))) => Ok(submitted),
                Ok(Ok(None) | Err(_)) => Err(RdpPromptError::Cancelled),
                Err(_elapsed) => Err(RdpPromptError::TimedOut(DEFAULT_RDP_PROMPT_TIMEOUT)),
            },
        };
        match cred_res {
            Ok(submitted) => {
                creds = Some(submitted);
            }
            Err(RdpPromptError::TimedOut(dur)) => {
                let removed = ctx.shared.read().cancel_prompts_for_session(ctx.session_id);
                let secs = dur.as_secs().max(1);
                let notice =
                    RdpKey::prompt_cred_timed_out(secs).format_static(pawsh_core::current_locale());
                if removed {
                    let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
                        RdpPluginEvent::PromptDismissed.into_plugin_event(ctx.session_id),
                    ));
                }
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice, 6_500,
                    )));
                let err = format!("RDP authentication prompt timed out after {secs}s");
                let _ = ctx.control_tx.send(SessionControlEvent::Error(err.clone()));
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Failed { error: err },
                ));
                return;
            }
            Err(RdpPromptError::Cancelled) => {
                if ctx.shared.read().cancel_prompts_for_session(ctx.session_id) {
                    let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
                        RdpPluginEvent::PromptDismissed.into_plugin_event(ctx.session_id),
                    ));
                }
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected {
                        reason: Some("authentication cancelled".to_string()),
                    },
                ));
                return;
            }
        }
    }

    let mut attempt: u32 = 0;
    let mut session_trusted_fp: Option<String> = None;

    loop {
        if ctx.closed.load(Ordering::Acquire) {
            let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected { reason: None },
            ));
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

        let (username, domain, password) = match creds.as_ref() {
            Some(c) => (c.username.clone(), c.domain.clone(), c.password.clone()),
            None => (
                ctx.profile.username.clone().unwrap_or_default(),
                ctx.profile.domain.clone(),
                SecretString::new(String::new()),
            ),
        };

        let outcome = Box::pin(run_single_rdp_connection(
            &mut ctx,
            endpoint.clone(),
            username,
            domain,
            password,
            &mut live,
            &mut current_viewport,
            &mut visible,
            &mut session_trusted_fp,
        ))
        .await;

        match outcome {
            SessionLoopOutcome::ClosedByUser => {
                tracing::info!(session_id = %ctx.session_id, %endpoint, "RDP session closed by user");
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected { reason: None },
                ));
                break;
            }
            SessionLoopOutcome::GracefulDisconnect(reason) => {
                tracing::info!(session_id = %ctx.session_id, %endpoint, %reason, "RDP session disconnected gracefully");
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected {
                        reason: Some(reason),
                    },
                ));
                break;
            }
            SessionLoopOutcome::Fatal(err) => {
                tracing::error!(session_id = %ctx.session_id, %endpoint, error = %err, "RDP session fatal error");
                let _ = ctx.control_tx.send(SessionControlEvent::Error(err.clone()));
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Failed { error: err },
                ));
                break;
            }
            SessionLoopOutcome::TransportLost(err) => {
                if ctx.closed.load(Ordering::Acquire)
                    || live.reconnect_policy != RdpReconnectPolicy::Auto
                    || attempt >= MAX_AUTO_RECONNECT_ATTEMPTS
                {
                    tracing::error!(session_id = %ctx.session_id, %endpoint, attempt, error = %err, "RDP transport lost; stopping reconnect");
                    let _ = ctx.control_tx.send(SessionControlEvent::Error(err.clone()));
                    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                        ConnectionState::Disconnected { reason: Some(err) },
                    ));
                    break;
                }

                attempt = attempt.saturating_add(1);
                let backoff_secs = (1u64 << attempt.min(5)).min(30);
                tracing::warn!(session_id = %ctx.session_id, %endpoint, attempt, backoff_secs, error = %err, "RDP transport lost; scheduling reconnect");
                let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Reconnecting { attempt },
                ));

                if !sleep_or_close(
                    &mut ctx.ctrl_rx,
                    &ctx.closed,
                    Duration::from_secs(backoff_secs),
                )
                .await
                {
                    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
                        ConnectionState::Disconnected { reason: None },
                    ));
                    break;
                }
            }
        }
    }

    // Explicitly clear transient in-memory credentials when supervisor exits.
    drop(creds);
    ctx.shared.read().cancel_prompts_for_session(ctx.session_id);
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal worker connection routine takes explicit mutable supervisor state to avoid shared lock overhead"
)]
async fn run_single_rdp_connection(
    ctx: &mut WorkerBootstrap,
    endpoint: String,
    username: String,
    domain: Option<String>,
    password: SecretString,
    live: &mut RdpLiveRuntimeSettings,
    current_viewport: &mut DesktopSize,
    visible: &mut bool,
    session_trusted_fp: &mut Option<String>,
) -> SessionLoopOutcome {
    let timeout_dur = Duration::from_secs(ctx.profile.connect_timeout_secs.clamp(1, 120));

    // Optional ephemeral `-L` SSH jump tunnel: dial `127.0.0.1:<ephemeral>` while strictly
    // preserving the logical remote host/endpoint (`ctx.profile.host` / `endpoint`) for TLS
    // hostname verification, TOFU certificate pinning, CredSSP SPN, and credential prompts.
    let active_tunnel: Option<EphemeralTunnelHandle> = if let Some(ssh_host_id) =
        ctx.profile.via_ssh_host_id.clone()
    {
        let Some(provider) = ctx.shared.read().ssh_tunnel_provider() else {
            let notice = RdpKey::NoticeTunnelUnavailable.resolve(pawsh_core::current_locale());
            let _ = ctx
                .control_tx
                .send(SessionControlEvent::Notice(SessionNotice::warning(
                    notice.to_string(),
                    6_500,
                )));
            return SessionLoopOutcome::Fatal(notice.to_string());
        };
        let tunnel_cancel = Arc::new(Notify::new());
        let req =
            EphemeralTunnelRequest::new(ssh_host_id, ctx.profile.host.clone(), ctx.profile.port)
                .with_timeout(timeout_dur)
                .with_purpose("rdp");
        let open_res = tokio::select! {
            biased;
            () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => {
                tunnel_cancel.notify_waiters();
                return SessionLoopOutcome::ClosedByUser;
            }
            res = provider.open_tunnel(req, Some(Arc::clone(&tunnel_cancel))) => res,
        };
        match open_res {
            Ok(handle) => Some(handle),
            Err(SshJumpTunnelError::Cancelled) => return SessionLoopOutcome::ClosedByUser,
            Err(SshJumpTunnelError::ServiceUnavailable) => {
                let notice = RdpKey::NoticeTunnelUnavailable.resolve(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.to_string(),
                        6_500,
                    )));
                return SessionLoopOutcome::Fatal(notice.to_string());
            }
            Err(SshJumpTunnelError::TimedOut(dur)) => {
                let secs = dur.as_secs().max(1);
                let notice = RdpKey::notice_tunnel_timed_out(secs)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return SessionLoopOutcome::TransportLost(notice);
            }
            Err(
                err @ (SshJumpTunnelError::HostNotFound(_) | SshJumpTunnelError::InvalidTarget(_)),
            ) => {
                let detail = err.to_string();
                let notice = RdpKey::notice_tunnel_failed(&detail)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return SessionLoopOutcome::Fatal(notice);
            }
            Err(err @ SshJumpTunnelError::ConnectionFailed(_)) => {
                let detail = err.to_string();
                let notice = RdpKey::notice_tunnel_failed(&detail)
                    .format_static(pawsh_core::current_locale());
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        notice.clone(),
                        6_500,
                    )));
                return SessionLoopOutcome::TransportLost(notice);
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

    let use_gateway =
        active_tunnel.is_none() && ctx.profile.gateway.is_active_for(&ctx.profile.host);
    let gateway_badge =
        use_gateway.then(|| format!("RDG {}", ctx.profile.gateway.endpoint_string()));

    // Prepare sandboxed local drive root asynchronously off the UI thread when drive redirection is enabled.
    let sandboxed_drive: Option<SandboxedDriveRoot> = if ctx.profile.drive_redirect.enabled {
        let drive_cfg = ctx.profile.drive_redirect.clone();
        match tokio::task::spawn_blocking(move || {
            SandboxedDriveRoot::open(
                &drive_cfg.local_path,
                drive_cfg.read_only,
                &drive_cfg.share_name,
            )
        })
        .await
        {
            Ok(Ok(root)) => Some(root),
            Ok(Err(err)) => {
                let detail = err.to_string();
                let msg = RdpKey::notice_drive_redirect_skipped(&detail)
                    .format_static(pawsh_core::current_locale());
                tracing::warn!(session_id = %ctx.session_id, error = %detail, "RDP drive redirection skipped");
                let _ = ctx
                    .control_tx
                    .send(SessionControlEvent::Notice(SessionNotice::warning(
                        msg, 6_500,
                    )));
                None
            }
            Err(err) => {
                tracing::warn!(session_id = %ctx.session_id, error = %err, "drive root setup task failed");
                None
            }
        }
    } else {
        None
    };

    // Resolve RD Gateway parameters & OS Keychain password once before dialing.
    let mut gateway_params: Option<RdgConnectParams> = if use_gateway {
        let gw = &ctx.profile.gateway;
        let gw_ep = gw.endpoint_string();
        let (gw_user, gw_domain, gw_pass) = if gw.use_same_credentials {
            ctx.gateway_secret_consumed.store(true, Ordering::Release);
            (username.clone(), domain.clone(), password.clone())
        } else {
            let u = gw.username.clone().unwrap_or_default();
            let d = gw.domain.clone();
            let key = gateway_launch_secret_key(&gw.host, gw.port, &u);
            let staged = ctx.shared.read().gateway_launch_secrets.lock().remove(&key);
            ctx.gateway_secret_consumed.store(true, Ordering::Release);
            let resolved_pwd = if let Some(p) = staged {
                p
            } else {
                let vault = RdgCredentialVault::system();
                match vault.get_password(&gw.host, gw.port, &u, false).await {
                    Ok(Some(secret)) => secret,
                    Ok(None) => SecretString::new(String::new()),
                    Err(err) => {
                        let detail = err.to_string();
                        tracing::warn!(
                            session_id = %ctx.session_id,
                            gateway = %gw_ep,
                            user = %u,
                            error = %detail,
                            "failed to load RD Gateway password from OS keychain"
                        );
                        let notice = RdpKey::notice_gateway_keychain_load_failed(&detail)
                            .format_static(pawsh_core::current_locale());
                        let _ = ctx.control_tx.send(SessionControlEvent::Notice(
                            SessionNotice::warning(notice, 6_500),
                        ));
                        SecretString::new(String::new())
                    }
                }
            };
            (u, d, resolved_pwd)
        };
        let client_name = ctx
            .profile
            .client_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("pawsh")
            .to_string();
        Some(RdgConnectParams {
            gateway_host: gw.host.clone(),
            gateway_port: gw.port,
            target_host: ctx.profile.host.clone(),
            target_port: ctx.profile.port,
            client_name,
            username: gw_user,
            domain: gw_domain,
            password: gw_pass,
            connect_timeout: timeout_dur,
        })
    } else {
        ctx.gateway_secret_consumed.store(true, Ordering::Release);
        None
    };

    // At most 2 attempts: round 0 connects and upgrades TLS without blocking any Tokio thread;
    // if an unpinned/mismatched TOFU certificate requires interactive user approval, round 0
    // awaits the async oneshot prompt (with timeout + cancellation) and round 1 reconnects
    // pinned strictly to the approved SHA-256 leaf fingerprint.
    let (
        mut connector,
        should_upgrade,
        mut framed,
        server_public_key,
        tls_cipher,
        tls_version,
        egfx_telemetry,
        mut clip_rx,
        clip_shared,
        audio_shared,
        rdpdr_shared,
        mut rdpdr_resp_rx,
        _rdpdr_worker_handle,
    ) = {
        let mut established = None;
        let mut pending_save_fp: Option<String> = None;
        for tls_round in 0..2 {
            let base_transport = if let Some(gw_params) =
                if tls_round > 0 || ctx.profile.tls_cert_policy != RdpTlsCertPolicy::Tofu {
                    gateway_params.take()
                } else {
                    gateway_params.clone()
                } {
                let gw_ep = ctx.profile.gateway.endpoint_string();
                let pinned_gw_fp = ctx
                    .shared
                    .read()
                    .config
                    .lookup_known_host(&gw_ep)
                    .map(ToString::to_string);
                let gw_res = tokio::select! {
                    biased;
                    () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => {
                        drop(gw_params);
                        drop(gateway_params);
                        return SessionLoopOutcome::ClosedByUser;
                    }
                    res = connect_rdg_tls_tunnel(&gw_params, ctx.profile.tls_cert_policy, pinned_gw_fp) => res,
                };
                // Immediately zeroize and drop the dialed RD Gateway credentials.
                drop(gw_params);
                match gw_res {
                    Ok(tunnel) => BaseTransport::Gateway(Box::new(tunnel)),
                    Err(err) => {
                        drop(gateway_params);
                        return classify_rdg_error(&gw_ep, &err);
                    }
                }
            } else {
                let connect_res = tokio::select! {
                    biased;
                    () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => {
                        return SessionLoopOutcome::ClosedByUser;
                    }
                    res = tokio::time::timeout(timeout_dur, TcpStream::connect(dial_endpoint.clone())) => res,
                };
                let tcp_stream = match connect_res {
                    Ok(Ok(stream)) => stream,
                    Ok(Err(err)) => {
                        return SessionLoopOutcome::TransportLost(format!(
                            "TCP connect to {endpoint} failed: {err}"
                        ));
                    }
                    Err(_) => {
                        return SessionLoopOutcome::TransportLost(format!(
                            "connection to {endpoint} timed out after {}s",
                            timeout_dur.as_secs()
                        ));
                    }
                };
                let _ = tcp_stream.set_nodelay(true);
                BaseTransport::Tcp(tcp_stream)
            };

            let client_addr = match base_transport.local_addr() {
                Ok(addr) => addr,
                Err(err) => {
                    return SessionLoopOutcome::TransportLost(format!(
                        "failed to read local socket address: {err}"
                    ));
                }
            };

            let connector_cfg = build_connector_config(
                &ctx.profile,
                username.clone(),
                domain.clone(),
                &password,
                *current_viewport,
            );
            let connector_client_name = connector_cfg.client_name.clone();

            let egfx_telemetry = Arc::new(EgfxTelemetryHandle::new());
            let (clip_tx, clip_rx) = mpsc::unbounded_channel::<ClipboardMessage>();
            let fb_for_clip = Arc::clone(&ctx.framebuffer);
            let ctrl_for_clip = ctx.control_tx.clone();
            let clip_shared = Arc::new(RdpClipboardShared::new(
                if ctx.profile.disable_clipboard_channel {
                    DesktopClipboardMode::Disabled
                } else {
                    live.clipboard_mode
                },
                clip_tx,
                move |remote_text| {
                    fb_for_clip.push_remote_clipboard(remote_text.clone());
                    let _ = ctrl_for_clip.send(SessionControlEvent::ClipboardStore(remote_text));
                },
            ));

            let mut drdynvc =
                DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|caps| {
                    tracing::debug!(?caps, "MS-RDPEDISP display control capabilities ready");
                    Ok(Vec::new())
                }));
            if matches!(ctx.profile.graphics_pipeline, RdpGraphicsPipeline::AutoEgfx) {
                drdynvc = drdynvc.with_dynamic_channel(PawshEgfxHandler::build_client(
                    !ctx.profile.bitmap_caching,
                    Arc::clone(&egfx_telemetry),
                ));
            }

            let mut connector =
                ClientConnector::new(connector_cfg, client_addr).with_static_channel(drdynvc);
            if ctx.profile.security_protocol == RdpSecurityProtocol::StandardRdp {
                connector = connector.with_rc4_encryption();
            }
            if !ctx.profile.disable_clipboard_channel {
                let clip_client = CliprdrClient::new(Box::new(PawshCliprdrBackend::new(
                    Arc::clone(&clip_shared),
                )));
                connector = connector.with_static_channel(clip_client);
            }

            // Register pure-Rust MS-RDPEA (`rdpsnd`) static virtual channel for PlayLocal audio.
            let audio_shared = if ctx.profile.audio_mode == RdpAudioMode::PlayLocal {
                let shared_audio =
                    Arc::new(RdpAudioShared::with_default_buffered_sink(live.audio_muted));
                connector = connector
                    .with_static_channel(PawshRdpsndProcessor::new(Arc::clone(&shared_audio)));
                Some(shared_audio)
            } else {
                None
            };

            // Register pure-Rust MS-RDPEFS (`rdpdr`) static virtual channel for sandboxed drive redirection.
            let (rdpdr_shared, rdpdr_resp_rx, rdpdr_worker_handle) =
                if let Some(ref root) = sandboxed_drive {
                    let shared_drive = Arc::new(RdpdrSharedState::new());
                    let (io_tx, io_rx) = mpsc::unbounded_channel();
                    let (resp_tx, resp_rx) = mpsc::unbounded_channel::<SvcMessage>();
                    let worker = tokio::spawn(run_rdpdr_io_worker(
                        root.clone(),
                        Arc::clone(&shared_drive),
                        io_rx,
                        resp_tx,
                    ));
                    connector = connector.with_static_channel(PawshRdpdrProcessor::new(
                        connector_client_name,
                        &ctx.profile.drive_redirect,
                        Arc::clone(&shared_drive),
                        io_tx,
                    ));
                    (Some(shared_drive), Some(resp_rx), Some(worker))
                } else {
                    (None, None, None)
                };

            // Stage 1: X.224 Negotiation (`connect_begin`).
            let mut framed_plain = TokioFramed::new(base_transport);
            let should_upgrade = tokio::select! {
                biased;
                () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => {
                    return SessionLoopOutcome::ClosedByUser;
                }
                res = connect_begin(&mut framed_plain, &mut connector) => match res {
                    Ok(u) => u,
                    Err(err) => return classify_connector_error(&err),
                },
            };

            let selected_is_standard_rdp = matches!(
                connector.state,
                ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol }
                    if selected_protocol.is_standard_rdp_security()
            );

            let (raw_transport, leftover) = framed_plain.into_inner();
            if selected_is_standard_rdp {
                established = Some((
                    connector,
                    should_upgrade,
                    TokioFramed::new_with_leftover(RdpStream::Plain(raw_transport), leftover),
                    Vec::new(),
                    None,
                    None,
                    egfx_telemetry,
                    clip_rx,
                    clip_shared,
                    audio_shared,
                    rdpdr_shared,
                    rdpdr_resp_rx,
                    rdpdr_worker_handle,
                ));
                break;
            }

            let pinned_fp = session_trusted_fp.clone().or_else(|| {
                ctx.shared
                    .read()
                    .config
                    .lookup_known_host(&endpoint)
                    .map(ToString::to_string)
            });

            let upgrade_res = tokio::select! {
                biased;
                () = wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed) => {
                    return SessionLoopOutcome::ClosedByUser;
                }
                res = upgrade_rdp_tls_nonblocking(
                    raw_transport,
                    ctx.profile.host.clone(),
                    endpoint.clone(),
                    ctx.profile.tls_cert_policy,
                    pinned_fp,
                ) => res,
            };

            match upgrade_res {
                Ok(outcome) => {
                    if let Some(fp_to_save) = pending_save_fp.take() {
                        let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
                            RdpPluginEvent::SaveKnownHost {
                                endpoint: endpoint.clone(),
                                sha256_fingerprint: fp_to_save,
                            }
                            .into_plugin_event(ctx.session_id),
                        ));
                    }
                    established = Some((
                        connector,
                        should_upgrade,
                        TokioFramed::new_with_leftover(
                            RdpStream::Tls(Box::new(outcome.stream)),
                            leftover,
                        ),
                        outcome.server_public_key,
                        outcome.negotiated.cipher_suite,
                        outcome.negotiated.version,
                        egfx_telemetry,
                        clip_rx,
                        clip_shared,
                        audio_shared,
                        rdpdr_shared,
                        rdpdr_resp_rx,
                        rdpdr_worker_handle,
                    ));
                    break;
                }
                Err(RdpTlsError::PromptRequired(info)) => {
                    if tls_round > 0 {
                        return SessionLoopOutcome::Fatal(
                            "TLS handshake failed: server certificate changed during verification"
                                .to_string(),
                        );
                    }
                    let fp_to_trust = info.fingerprint_sha256.clone();
                    let decision = await_tofu_prompt(
                        ctx.session_id,
                        *info,
                        &ctx.shared,
                        &ctx.control_tx,
                        DEFAULT_RDP_PROMPT_TIMEOUT,
                        wait_for_close_cmd(&mut ctx.ctrl_rx, &ctx.closed),
                    )
                    .await;
                    match decision {
                        Ok(TlsTrustDecision::TrustOnce) => {
                            *session_trusted_fp = Some(fp_to_trust);
                        }
                        Ok(TlsTrustDecision::TrustAndSave) => {
                            *session_trusted_fp = Some(fp_to_trust.clone());
                            // Defer `SaveKnownHost` until round 1 proves the pinned TLS handshake succeeds.
                            pending_save_fp = Some(fp_to_trust);
                        }
                        Ok(TlsTrustDecision::Reject) => {
                            return SessionLoopOutcome::Fatal(
                                "TLS handshake failed: server certificate rejected by user"
                                    .to_string(),
                            );
                        }
                        Err(RdpPromptError::TimedOut(dur)) => {
                            return SessionLoopOutcome::Fatal(format!(
                                "TLS handshake failed: certificate verification prompt timed out after {}s",
                                dur.as_secs().max(1)
                            ));
                        }
                        Err(RdpPromptError::Cancelled) => {
                            return SessionLoopOutcome::ClosedByUser;
                        }
                    }
                }
                Err(RdpTlsError::Io(err)) => {
                    return SessionLoopOutcome::Fatal(format!("TLS handshake failed: {err}"));
                }
            }
        }
        // Zeroize temporary RDP and RD Gateway passwords immediately after tunnel/TLS setup.
        drop(gateway_params);
        drop(password);
        match established {
            Some(v) => v,
            None => {
                return SessionLoopOutcome::Fatal(
                    "TLS handshake failed: server certificate changed during verification"
                        .to_string(),
                );
            }
        }
    };

    let upgraded = mark_as_upgraded(should_upgrade, &mut connector);

    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Authenticating,
    ));

    // Stage 2: CredSSP/NLA + MCS + Capability Exchange (`connect_finalize`).
    let mut noop_net = NoopNetworkClient;
    let server_name = ServerName::new(ctx.profile.host.clone());
    let conn_outcome = match connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut noop_net,
        server_name,
        server_public_key,
        None,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(err) => return classify_connector_error(&err),
    };

    let conn_result: ConnectionResult = match conn_outcome {
        ConnectionOutcome::Connected(res) => res,
        other @ ConnectionOutcome::Redirected(_) => {
            return SessionLoopOutcome::Fatal(format!(
                "server requested unsupported connection outcome ({other:?})"
            ));
        }
    };

    // Stage 3: Build ActiveStage, native BGRA8 DecodedImage, and DesktopBackBuffer.
    let init_w = conn_result.desktop_size.width;
    let init_h = conn_result.desktop_size.height;
    let mut image = new_bgra_decoded_image(init_w, init_h);
    let mut back_buf = DesktopBackBuffer::new(u32::from(init_w), u32::from(init_h));
    let mut dirty_acc = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);

    let security_label = format_security_label(
        conn_result.selected_protocol,
        tls_version.as_deref(),
        tls_cipher.as_deref(),
    );
    let encrypted = !conn_result.selected_protocol.is_standard_rdp_security();
    let rtt_ms = conn_result
        .network_characteristics
        .as_ref()
        .map(|nc| nc.average_rtt_ms);

    let mut telemetry = RdpTelemetryTracker::new(
        u32::from(init_w),
        u32::from(init_h),
        ctx.profile.color_depth.bits_u8(),
        ctx.base_caps,
    );
    telemetry.set_security(security_label.clone(), encrypted);
    telemetry.set_rtt_ms(rtt_ms);

    let refresh_rect_support = conn_result.refresh_rect_support;
    let suppress_output_support = conn_result.suppress_output_support;
    let mut activation_factory = conn_result.activation_factory;
    let mut active_stage = ActiveStageBuilder {
        static_channels: conn_result.static_channels,
        user_channel_id: conn_result.user_channel_id,
        io_channel_id: conn_result.io_channel_id,
        message_channel_id: conn_result.message_channel_id,
        share_id: conn_result.share_id,
        compression_type: conn_result.compression_type,
        enable_server_pointer: conn_result.enable_server_pointer,
        pointer_software_rendering: false,
    }
    .build();

    if let Some(depth) = conn_result.drawing_orders_color_depth {
        active_stage.set_drawing_orders(Some(DrawingOrdersConfig { color_depth: depth }));
    }

    let disp_ready = active_stage.display_control_ready().unwrap_or(false);
    let cliprdr_ready = clip_shared.is_ready();
    let egfx_active = egfx_telemetry.is_active();
    tracing::info!(
        session_id = %ctx.session_id,
        %endpoint,
        security = %security_label,
        width = init_w,
        height = init_h,
        disp_ready,
        cliprdr_ready,
        egfx_active,
        "RDP session connected"
    );
    let _ = ctx.control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Connected,
    ));
    let _ = ctx.control_tx.send(SessionControlEvent::TitleChanged(
        ctx.profile.display_name(),
    ));

    ctx.framebuffer.update_telemetry(telemetry.snapshot());
    emit_diagnostics(
        ctx,
        &endpoint,
        &security_label,
        tls_version.as_deref(),
        tls_cipher.as_deref(),
        &telemetry,
        disp_ready,
        cliprdr_ready,
        egfx_active,
        audio_shared.as_ref().is_some_and(|a| a.is_ready()),
        live.audio_muted,
        rdpdr_shared.as_ref().is_some_and(|d| d.is_ready()),
        via_ssh_badge.as_deref(),
        gateway_badge.as_deref(),
    );

    // Split framed stream for clean read/write concurrency inside select!.
    let (mut framed_read, mut framed_write) = split_tokio_framed(framed);

    let mut input_translator = RdpInputTranslator::new(
        live.keyboard_mode,
        live.passthrough_super_key,
        live.view_only,
    );
    let mut queued_inputs: Vec<DesktopInputEvent> = Vec::with_capacity(64);
    let mut encoded_events = Vec::with_capacity(64);

    let mut pending_resize: Option<(DesktopSize, Instant)> = None;
    let mut last_sent_resize: (u16, u16, u16) = (init_w, init_h, live.dpi_scale_percent);
    let mut output_suppressed = false;
    let mut min_commit_period = frame_commit_period(live.target_fps);
    let mut last_commit = Instant::now();
    let mut telemetry_tick = tokio::time::interval(Duration::from_millis(500));
    telemetry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        // Arm commit / resize deadline ONLY when dirty graphics or a debounced resize exist
        // (0 Hz wakeups when the remote session is idle).
        let next_deadline: Option<tokio::time::Instant> = {
            let commit_due = (!dirty_acc.is_empty()).then(|| last_commit + min_commit_period);
            let resize_due = pending_resize.map(|(_, dl)| dl);
            match (commit_due, resize_due) {
                (Some(a), Some(b)) => Some(tokio::time::Instant::from_std(a.min(b))),
                (Some(a), None) | (None, Some(a)) => Some(tokio::time::Instant::from_std(a)),
                (None, None) => None,
            }
        };

        tokio::select! {
            biased;

            // 1. High-priority control commands (NEVER dropped under input flood).
            maybe_ctrl = ctx.ctrl_rx.recv() => {
                let Some(first_ctrl) = maybe_ctrl else {
                    break SessionLoopOutcome::ClosedByUser;
                };

                let mut should_close = false;
                let mut want_refresh = false;
                let mut pending_local_clip: Option<String> = None;
                let mut settings_changed = false;

                let mut next_ctrl = Some(first_ctrl);
                while let Some(cmd) = next_ctrl {
                    match cmd {
                        RdpControlCmd::Resize(sz) => {
                            *current_viewport = sz;
                            pending_resize = Some((
                                sz,
                                Instant::now() + Duration::from_millis(DISP_RESIZE_DEBOUNCE_MS),
                            ));
                        }
                        RdpControlCmd::UpdateLiveSettings(new_live) => {
                            let parsed =
                                RdpLiveRuntimeSettings::from_live_settings(&new_live, &ctx.profile);
                            let dpi_changed = parsed.dpi_scale_percent != live.dpi_scale_percent;
                            let fps_changed = parsed.target_fps != live.target_fps;
                            *live = parsed;
                            clip_shared.set_mode(if ctx.profile.disable_clipboard_channel {
                                DesktopClipboardMode::Disabled
                            } else {
                                live.clipboard_mode
                            });
                            if let Some(ref audio) = audio_shared {
                                audio.set_muted(live.audio_muted);
                            }
                            if fps_changed {
                                min_commit_period = frame_commit_period(live.target_fps);
                            }
                            if dpi_changed {
                                pending_resize = Some((*current_viewport, Instant::now()));
                            }
                            settings_changed = true;
                        }
                        RdpControlCmd::LocalClipboardText(text) => {
                            pending_local_clip = Some(text);
                        }
                        RdpControlCmd::RequestFullRefresh => {
                            want_refresh = true;
                        }
                        RdpControlCmd::SetVisible(is_vis) => {
                            *visible = is_vis;
                        }
                        RdpControlCmd::Close => {
                            should_close = true;
                        }
                    }

                    if should_close {
                        break;
                    }
                    next_ctrl = ctx.ctrl_rx.try_recv().ok();
                }

                if should_close {
                    if let Ok(outputs) = active_stage.graceful_shutdown() {
                        for out in outputs {
                            if let ActiveStageOutput::ResponseFrame(frame) = out {
                                let _ = framed_write.write_all(&frame).await;
                            }
                        }
                    }
                    break SessionLoopOutcome::ClosedByUser;
                }

                if settings_changed {
                    active_stage.set_enable_server_pointer(live.server_cursor);
                    if !live.server_cursor {
                        ctx.framebuffer.set_cursor(DesktopCursorState::SystemDefault);
                    }
                    let released = input_translator.update_settings(
                        live.keyboard_mode,
                        live.passthrough_super_key,
                        live.view_only,
                    );
                    if !released.is_empty()
                        && let Ok(outputs) = active_stage.process_fastpath_input(&mut image, &released)
                    {
                        for out in outputs {
                            if let ActiveStageOutput::ResponseFrame(frame) = out {
                                telemetry.record_tx(frame.len());
                                if let Err(err) = framed_write.write_all(&frame).await {
                                    return SessionLoopOutcome::TransportLost(format!("write failed: {err}"));
                                }
                            }
                        }
                    }
                }

                // Handle visibility-driven SuppressOutputPdu (saves server encode CPU on hidden tabs).
                if suppress_output_support {
                    let should_suppress = !*visible && live.suppress_output_when_hidden;
                    if should_suppress && !output_suppressed {
                        if let Ok(frame) = active_stage.encode_suppress_output(None) {
                            telemetry.record_tx(frame.len());
                            let _ = framed_write.write_all(&frame).await;
                            output_suppressed = true;
                        }
                    } else if !should_suppress
                        && output_suppressed
                        && let Ok(frame) =
                            active_stage.encode_suppress_output(Some((image.width(), image.height())))
                    {
                        telemetry.record_tx(frame.len());
                        let _ = framed_write.write_all(&frame).await;
                        output_suppressed = false;
                    }
                }

                if let Some(clip_text) = pending_local_clip {
                    clip_shared.offer_local_text(clip_text);
                }

                if want_refresh
                    && let Ok(frames) = active_stage.request_full_redraw(
                        image.width(),
                        image.height(),
                        refresh_rect_support,
                        suppress_output_support,
                    )
                {
                    for frame in frames {
                        telemetry.record_tx(frame.len());
                        if let Err(err) = framed_write.write_all(&frame).await {
                            return SessionLoopOutcome::TransportLost(format!("refresh write failed: {err}"));
                        }
                    }
                }
            }

            // 2a. Discrete input events (keys, clicks, wheel, Unicode, special combos).
            maybe_input = ctx.input_rx.recv() => {
                let Some(first_ev) = maybe_input else {
                    break SessionLoopOutcome::ClosedByUser;
                };
                queued_inputs.clear();
                queued_inputs.push(first_ev);
                while queued_inputs.len() < 256 {
                    match ctx.input_rx.try_recv() {
                        Ok(ev) => queued_inputs.push(ev),
                        Err(_) => break,
                    }
                }
                if let Some(move_ev) = unpack_pointer_move(ctx.pending_move.swap(0, Ordering::AcqRel)) {
                    queued_inputs.push(move_ev);
                }
                input_translator.translate_batch(&queued_inputs, &mut encoded_events);
                if !encoded_events.is_empty()
                    && let Ok(outputs) = active_stage.process_fastpath_input(&mut image, &encoded_events)
                {
                    for out in outputs {
                        if let ActiveStageOutput::ResponseFrame(frame) = out {
                            telemetry.record_tx(frame.len());
                            if let Err(err) = framed_write.write_all(&frame).await {
                                return SessionLoopOutcome::TransportLost(format!("input write failed: {err}"));
                            }
                        }
                    }
                }
            }

            // 2b. Lock-free coalesced high-frequency pointer motion.
            () = ctx.move_notify.notified() => {
                if ctx.closed.load(Ordering::Acquire) {
                    break SessionLoopOutcome::ClosedByUser;
                }
                queued_inputs.clear();
                if let Some(move_ev) = unpack_pointer_move(ctx.pending_move.swap(0, Ordering::AcqRel)) {
                    queued_inputs.push(move_ev);
                }
                while queued_inputs.len() < 256 {
                    match ctx.input_rx.try_recv() {
                        Ok(ev) => queued_inputs.push(ev),
                        Err(_) => break,
                    }
                }
                if !queued_inputs.is_empty() {
                    input_translator.translate_batch(&queued_inputs, &mut encoded_events);
                    if !encoded_events.is_empty()
                        && let Ok(outputs) = active_stage.process_fastpath_input(&mut image, &encoded_events)
                    {
                        for out in outputs {
                            if let ActiveStageOutput::ResponseFrame(frame) = out {
                                telemetry.record_tx(frame.len());
                                if let Err(err) = framed_write.write_all(&frame).await {
                                    return SessionLoopOutcome::TransportLost(format!("pointer write failed: {err}"));
                                }
                            }
                        }
                    }
                }
            }

            // 2. Outbound CLIPRDR virtual channel messages.
            maybe_clip = clip_rx.recv() => {
                if let Some(clip_msg) = maybe_clip
                    && let Some(clip_proc) = active_stage.get_svc_processor_mut::<CliprdrClient>()
                {
                    let svc_res = match clip_msg {
                        ClipboardMessage::SendInitiateCopy(formats) => clip_proc.initiate_copy(&formats),
                        ClipboardMessage::SendFormatData(resp) => clip_proc.submit_format_data(resp),
                        ClipboardMessage::SendInitiatePaste(fmt_id) => clip_proc.initiate_paste(fmt_id),
                        ClipboardMessage::SendFileContentsResponse(resp) => clip_proc.submit_file_contents(resp),
                        ClipboardMessage::SendFileContentsRequest(_)
                        | ClipboardMessage::SendInitiateFileCopy(_)
                        | ClipboardMessage::Error(_) => continue,
                    };
                    if let Ok(messages) = svc_res
                        && let Ok(frame) = active_stage.process_svc_processor_messages(messages)
                    {
                        telemetry.record_tx(frame.len());
                        if let Err(err) = framed_write.write_all(&frame).await {
                            return SessionLoopOutcome::TransportLost(format!("cliprdr write failed: {err}"));
                        }
                    }
                }
            }

            // 2c. Outbound MS-RDPEFS (`rdpdr`) async I/O completions from the off-thread filesystem worker.
            maybe_rdpdr = async {
                match rdpdr_resp_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(svc_msg) = maybe_rdpdr
                    && let Ok(frame) = active_stage.process_svc_processor_messages(
                        SvcProcessorMessages::<PawshRdpdrProcessor>::new(vec![svc_msg]),
                    )
                {
                    telemetry.record_tx(frame.len());
                    if let Err(err) = framed_write.write_all(&frame).await {
                        return SessionLoopOutcome::TransportLost(format!("rdpdr write failed: {err}"));
                    }
                }
            }

            // 3. Inbound RDP PDU read & decode into native BGRA8 DecodedImage.
            pdu_res = framed_read.read_pdu() => {
                let (action, payload) = match pdu_res {
                    Ok(pair) => pair,
                    Err(err) => {
                        return SessionLoopOutcome::TransportLost(format!("RDP read error: {err}"));
                    }
                };
                telemetry.record_rx(payload.len());
                let received_at = framed_read.last_read_at();
                let decode_start = Instant::now();

                let outputs = match active_stage.process(&mut image, action, &payload, received_at) {
                    Ok(outs) => outs,
                    Err(err) => {
                        return SessionLoopOutcome::TransportLost(format!("RDP session error: {err}"));
                    }
                };

                let decode_elapsed = decode_start.elapsed();
                let mut had_graphics = false;
                let mut need_reactivate = false;

                for out in outputs {
                    match out {
                        ActiveStageOutput::ResponseFrame(frame) => {
                            telemetry.record_tx(frame.len());
                            if let Err(err) = framed_write.write_all(&frame).await {
                                return SessionLoopOutcome::TransportLost(format!("response write failed: {err}"));
                            }
                        }
                        ActiveStageOutput::GraphicsUpdate(region) => {
                            had_graphics = true;
                            let damage = active_stage.take_damage_regions();
                            let fw = u32::from(image.width());
                            let fh = u32::from(image.height());
                            if damage.is_empty() {
                                dirty_acc.push_inclusive(&region, fw, fh);
                            } else {
                                for r in &damage {
                                    dirty_acc.push_inclusive(r, fw, fh);
                                }
                            }
                        }
                        ActiveStageOutput::PointerDefault => {
                            ctx.framebuffer.set_cursor(DesktopCursorState::SystemDefault);
                        }
                        ActiveStageOutput::PointerHidden => {
                            ctx.framebuffer.set_cursor(DesktopCursorState::Hidden);
                        }
                        ActiveStageOutput::PointerBitmap(pointer) => {
                            if live.server_cursor
                                && let Some(shape) = convert_rdp_pointer_to_cursor(&pointer)
                            {
                                ctx.framebuffer.set_cursor(DesktopCursorState::Custom(shape));
                            }
                        }
                        ActiveStageOutput::DeactivateAll => {
                            need_reactivate = true;
                        }
                        ActiveStageOutput::Terminate(reason) => {
                            return SessionLoopOutcome::GracefulDisconnect(reason.description());
                        }
                        _ => {}
                    }
                }

                // Check for EGFX ResetGraphics desktop resize.
                if let Some((new_w, new_h)) = active_stage.take_graphics_output_reset() {
                    telemetry.set_dimensions(u32::from(new_w), u32::from(new_h));
                    dirty_acc.mark_full();
                    had_graphics = true;
                }

                // Handle server-requested bitmap error recovery redraw.
                if active_stage.take_bitmap_recovery_request()
                    && let Ok(frames) = active_stage.request_full_redraw(
                        image.width(),
                        image.height(),
                        refresh_rect_support,
                        suppress_output_support,
                    )
                {
                    for frame in frames {
                        telemetry.record_tx(frame.len());
                        let _ = framed_write.write_all(&frame).await;
                    }
                }

                if had_graphics {
                    let active_label = if egfx_telemetry.is_active() {
                        egfx_telemetry.last_codec().label()
                    } else {
                        match ctx.profile.graphics_pipeline {
                            RdpGraphicsPipeline::FastPathLegacy => "FastPath RLE",
                            _ => "FastPath RFX/Bitmap",
                        }
                    };
                    telemetry.set_active_encoding(active_label);
                    let rects = u32::try_from(dirty_acc.len()).unwrap_or(1);
                    telemetry.record_frame(decode_elapsed, rects);

                    // Commit immediately when uncapped (`target_fps == 0`) or frame budget elapsed;
                    // otherwise the conditional `next_deadline` flushes cleanly at the target cadence.
                    if min_commit_period.is_zero() || last_commit.elapsed() >= min_commit_period {
                        let _ = sync_decoded_image_to_backbuffer(&image, &mut back_buf, &mut dirty_acc);
                        back_buf.commit_to(&ctx.framebuffer);
                        last_commit = Instant::now();
                    }
                }

                // Handle Deactivation-Reactivation sequence (e.g. non-EGFX dynamic resize).
                if need_reactivate {
                    let mut unified = unsplit_tokio_framed(framed_read, framed_write);
                    match perform_reactivation(&mut unified, &mut activation_factory, &mut active_stage, &mut image).await {
                        Ok((new_w, new_h)) => {
                            telemetry.set_dimensions(u32::from(new_w), u32::from(new_h));
                            dirty_acc.mark_full();
                            let (r, w) = split_tokio_framed(unified);
                            framed_read = r;
                            framed_write = w;
                        }
                        Err(err) => {
                            return SessionLoopOutcome::TransportLost(format!("RDP reactivation failed: {err}"));
                        }
                    }
                }
            }

            // 4. Conditional frame-paced commit & debounced DISP resize (0 Hz wakeups when idle).
            () = async {
                match next_deadline {
                    Some(dl) => tokio::time::sleep_until(dl).await,
                    None => std::future::pending().await,
                }
            } => {
                if !dirty_acc.is_empty() && last_commit.elapsed() >= min_commit_period {
                    let _ = sync_decoded_image_to_backbuffer(&image, &mut back_buf, &mut dirty_acc);
                    back_buf.commit_to(&ctx.framebuffer);
                    last_commit = Instant::now();
                }

                // Fire debounced MS-RDPEDISP resize once drag settles.
                if let Some((req_size, deadline)) = pending_resize
                    && Instant::now() >= deadline
                {
                    pending_resize = None;
                    if live.dynamic_resize && active_stage.display_control_ready() == Some(true) {
                        let (w, h) = clamp_rdp_dimensions(
                            u16::try_from(req_size.width).unwrap_or(1280),
                            u16::try_from(req_size.height).unwrap_or(720),
                        );
                        let dpi = live.dpi_scale_percent.clamp(100, 500);
                        if (w, h, dpi) != last_sent_resize {
                            let encoded_disp = if ctx.profile.monitor_layout.is_multi_monitor() {
                                ctx.profile
                                    .monitor_layout
                                    .resolve_monitors(w, h, dpi)
                                    .ok()
                                    .and_then(|mons| build_display_control_layout(&mons).ok())
                                    .and_then(|layout| active_stage.encode_monitor_layout(&layout))
                            } else {
                                active_stage.encode_resize(
                                    u32::from(w),
                                    u32::from(h),
                                    Some(u32::from(dpi)),
                                    None,
                                )
                            };
                            if let Some(Ok(frame)) = encoded_disp {
                                telemetry.record_tx(frame.len());
                                if let Err(err) = framed_write.write_all(&frame).await {
                                    return SessionLoopOutcome::TransportLost(format!(
                                        "DISP resize write failed: {err}"
                                    ));
                                }
                                last_sent_resize = (w, h, dpi);
                            }
                        }
                    }
                }
            }

            // 5. Rolling telemetry & diagnostics broadcast (2 Hz).
            _ = telemetry_tick.tick() => {
                if let Some(snap) = telemetry.maybe_roll_and_snapshot(Duration::from_millis(450)) {
                    ctx.framebuffer.update_telemetry(snap);
                    emit_diagnostics(
                        ctx,
                        &endpoint,
                        &security_label,
                        tls_version.as_deref(),
                        tls_cipher.as_deref(),
                        &telemetry,
                        active_stage.display_control_ready().unwrap_or(false),
                        clip_shared.is_ready(),
                        egfx_telemetry.is_active(),
                        audio_shared.as_ref().is_some_and(|a| a.is_ready()),
                        live.audio_muted,
                        rdpdr_shared.as_ref().is_some_and(|d| d.is_ready()),
                        via_ssh_badge.as_deref(),
                        gateway_badge.as_deref(),
                    );
                }
            }
        }
    }
}

async fn perform_reactivation(
    framed: &mut TokioFramed<RdpStream>,
    factory: &mut ironrdp_connector::connection_activation::ConnectionActivationFactory,
    active_stage: &mut ActiveStage,
    image: &mut DecodedImage,
) -> ConnectorResult<(u16, u16)> {
    let mut seq = factory.create();
    let mut write_buf = WriteBuf::new();

    while !seq.state().is_terminal() {
        single_sequence_step(framed, &mut seq, &mut write_buf).await?;
    }

    match seq.connection_activation_state() {
        ConnectionActivationState::Finalized {
            desktop_size,
            share_id,
            static_channel_chunk_size,
            enable_server_pointer,
            drawing_orders_color_depth,
            ..
        } => {
            let io_id = factory.io_channel_id();
            let user_id = factory.user_channel_id();
            let _ = active_stage.reactivate(
                io_id,
                user_id,
                share_id,
                enable_server_pointer,
                false,
                static_channel_chunk_size,
            );
            active_stage.set_drawing_orders(
                drawing_orders_color_depth.map(|color_depth| DrawingOrdersConfig { color_depth }),
            );
            *image = new_bgra_decoded_image(desktop_size.width, desktop_size.height);
            Ok((desktop_size.width, desktop_size.height))
        }
        other => Err(ConnectorError::reason(
            "reactivation",
            format!("unexpected reactivation state: {other:?}"),
        )),
    }
}

fn enqueue_credentials_prompt(
    session_id: SessionId,
    profile: &RdpProfile,
    shared: &Arc<RwLock<RdpSharedState>>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    endpoint: &str,
    existing: Option<&RdpCredentialSubmission>,
) -> oneshot::Receiver<Option<RdpCredentialSubmission>> {
    let (reply_tx, reply_rx) = oneshot::channel();
    let initial_username = existing
        .map(|c| c.username.clone())
        .or_else(|| profile.username.clone())
        .unwrap_or_default();
    let initial_domain = existing
        .and_then(|c| c.domain.clone())
        .or_else(|| profile.domain.clone());

    shared.read().enqueue_prompt(ActiveRdpPrompt::Credentials {
        session_id,
        endpoint: endpoint.to_string(),
        initial_username,
        initial_domain,
        reply: reply_tx,
    });
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        RdpPluginEvent::PromptQueued.into_plugin_event(session_id),
    ));

    reply_rx
}

struct RdpPromptCleanupGuard<'a> {
    shared: &'a Arc<RwLock<RdpSharedState>>,
    session_id: SessionId,
    armed: bool,
}

impl RdpPromptCleanupGuard<'_> {
    fn cleanup_now(&mut self) -> bool {
        if self.armed {
            self.armed = false;
            self.shared
                .read()
                .cancel_prompts_for_session(self.session_id)
        } else {
            false
        }
    }
}

impl Drop for RdpPromptCleanupGuard<'_> {
    fn drop(&mut self) {
        let _ = self.cleanup_now();
    }
}

/// Enqueues an interactive RDP TOFU certificate prompt using an async [`oneshot`] channel
/// with bounded [`tokio::time::timeout`] and cancellation handling (zero blocking on Tokio threads).
pub async fn await_tofu_prompt<F>(
    session_id: SessionId,
    info: TlsCertPromptInfo,
    shared: &Arc<RwLock<RdpSharedState>>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    timeout: Duration,
    cancel_fut: F,
) -> Result<TlsTrustDecision, RdpPromptError>
where
    F: Future<Output = ()>,
{
    let (reply_tx, reply_rx) = oneshot::channel::<TlsTrustDecision>();
    let mut guard = RdpPromptCleanupGuard {
        shared,
        session_id,
        armed: true,
    };

    shared
        .read()
        .enqueue_prompt(ActiveRdpPrompt::TlsCertificate {
            session_id,
            info,
            reply: reply_tx,
        });
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        RdpPluginEvent::PromptQueued.into_plugin_event(session_id),
    ));

    let res = tokio::select! {
        biased;
        () = cancel_fut => Err(RdpPromptError::Cancelled),
        timed = tokio::time::timeout(timeout, reply_rx) => match timed {
            Ok(Ok(decision)) => {
                guard.armed = false;
                Ok(decision)
            }
            Ok(Err(_)) => Err(RdpPromptError::Cancelled),
            Err(_elapsed) => Err(RdpPromptError::TimedOut(timeout)),
        },
    };

    match res {
        Ok(decision) => Ok(decision),
        Err(RdpPromptError::TimedOut(dur)) => {
            let removed = guard.cleanup_now();
            let secs = dur.as_secs().max(1);
            let notice =
                RdpKey::prompt_tls_timed_out(secs).format_static(pawsh_core::current_locale());
            tracing::warn!(%session_id, timeout_secs = secs, "RDP TOFU certificate prompt timed out");
            if removed {
                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                    RdpPluginEvent::PromptDismissed.into_plugin_event(session_id),
                ));
            }
            let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::warning(
                notice, 6_500,
            )));
            Err(RdpPromptError::TimedOut(dur))
        }
        Err(RdpPromptError::Cancelled) => {
            if guard.cleanup_now() {
                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                    RdpPluginEvent::PromptDismissed.into_plugin_event(session_id),
                ));
            }
            Err(RdpPromptError::Cancelled)
        }
    }
}

async fn wait_for_close_cmd(
    ctrl_rx: &mut mpsc::UnboundedReceiver<RdpControlCmd>,
    closed: &AtomicBool,
) {
    loop {
        if closed.load(Ordering::Acquire) {
            return;
        }
        match ctrl_rx.recv().await {
            None | Some(RdpControlCmd::Close) => return,
            Some(_) => {}
        }
    }
}

async fn sleep_or_close(
    ctrl_rx: &mut mpsc::UnboundedReceiver<RdpControlCmd>,
    closed: &AtomicBool,
    dur: Duration,
) -> bool {
    let sleep = tokio::time::sleep(dur);
    tokio::pin!(sleep);
    loop {
        if closed.load(Ordering::Acquire) {
            return false;
        }
        tokio::select! {
            biased;
            () = &mut sleep => return !closed.load(Ordering::Acquire),
            cmd = ctrl_rx.recv() => {
                match cmd {
                    None | Some(RdpControlCmd::Close) => return false,
                    _ => {}
                }
            }
        }
    }
}

#[inline]
fn frame_commit_period(target_fps: u16) -> Duration {
    if target_fps == 0 {
        Duration::ZERO
    } else {
        let fps = target_fps.clamp(5, 120);
        Duration::from_millis((1000u64 / u64::from(fps)).max(8))
    }
}

/// Returns `true` when an RD Gateway error is non-transient and MUST NOT trigger automatic
/// reconnect loops (preventing Active Directory account lockouts on bad credentials and pointless
/// retry storms on certificate/config/policy rejections).
pub(crate) fn is_fatal_rdg_error(err: &RdgError) -> bool {
    match err {
        RdgError::Unauthorized { .. }
        | RdgError::Tls(_)
        | RdgError::InvalidConfig(_)
        | RdgError::ServerRejected { .. } => true,
        RdgError::Http { status, .. } => !(500..=599).contains(status),
        RdgError::Io(_) | RdgError::Protocol(_) => false,
    }
}

fn classify_rdg_error(gw_ep: &str, err: &RdgError) -> SessionLoopOutcome {
    let msg = format!("RD Gateway connection via {gw_ep} failed: {err}");
    if is_fatal_rdg_error(err) {
        SessionLoopOutcome::Fatal(msg)
    } else {
        SessionLoopOutcome::TransportLost(msg)
    }
}

fn classify_connector_error(err: &ConnectorError) -> SessionLoopOutcome {
    use ironrdp_connector::ConnectorErrorKind;

    match err.kind() {
        ConnectorErrorKind::AccessDenied | ConnectorErrorKind::Credssp(_) => {
            SessionLoopOutcome::Fatal(format!("RDP authentication failed: {err}"))
        }
        ConnectorErrorKind::Negotiation(neg) => {
            SessionLoopOutcome::Fatal(format!("RDP negotiation rejected: {neg}"))
        }
        _ => SessionLoopOutcome::TransportLost(format!("RDP connection failed: {err}")),
    }
}

fn format_security_label(
    protocol: SecurityProtocol,
    tls_version: Option<&str>,
    tls_cipher: Option<&str>,
) -> String {
    let proto = if protocol.intersects(SecurityProtocol::HYBRID | SecurityProtocol::HYBRID_EX) {
        "NLA/CredSSP"
    } else if protocol.contains(SecurityProtocol::SSL) {
        "TLS"
    } else {
        "Standard RDP (RC4)"
    };
    match (tls_version, tls_cipher) {
        (Some(ver), _) => format!("{proto} · {ver}"),
        (None, _) => proto.to_string(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "diagnostics builder passes explicit scalar channel status flags"
)]
fn emit_diagnostics(
    ctx: &WorkerBootstrap,
    endpoint: &str,
    security_label: &str,
    tls_version: Option<&str>,
    tls_cipher: Option<&str>,
    telemetry: &RdpTelemetryTracker,
    disp_ready: bool,
    cliprdr_ready: bool,
    egfx_active: bool,
    rdpsnd_ready: bool,
    audio_muted: bool,
    rdpdr_ready: bool,
    via_ssh_badge: Option<&str>,
    gateway_badge: Option<&str>,
) {
    let snap = telemetry.snapshot();
    let diag = RdpSessionDiagnostics {
        endpoint: endpoint.to_string(),
        security_label: security_label.to_string(),
        tls_cipher: tls_cipher.map(ToString::to_string),
        active_codec: snap.active_encoding.clone(),
        disp_ready,
        cliprdr_ready,
        egfx_active,
        rdpsnd_ready,
        audio_muted,
        rdpdr_ready,
        width: snap.framebuffer_width,
        height: snap.framebuffer_height,
        color_depth_bits: snap.color_depth_bits,
        via_ssh_badge: via_ssh_badge.map(ToString::to_string),
        gateway_badge: gateway_badge.map(ToString::to_string),
    };
    let is_standard_rc4 = security_label.contains("Standard RDP");
    let (security_level, warnings) = if is_standard_rc4 {
        if via_ssh_badge.is_some() {
            (ConnectionSecurityLevel::Modern, Vec::new())
        } else {
            (
                ConnectionSecurityLevel::Legacy,
                vec![
                    ConnectionSecurityWarning::WeakCipher,
                    ConnectionSecurityWarning::LegacyProtocol,
                ],
            )
        }
    } else {
        SessionConnectionInfo::classify_tls_security(tls_version, tls_cipher)
    };
    let auth_scheme = if security_label.contains("NLA") {
        "NLA/CredSSP"
    } else if is_standard_rc4 {
        "Standard RDP (RC4)"
    } else {
        "TLS"
    };
    let mut details = vec![
        ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "RDP"),
        ConnectionTechDetail::mono(ConnectionDetailKind::Endpoint, endpoint),
        ConnectionTechDetail::mono(ConnectionDetailKind::AuthScheme, auth_scheme),
    ];
    if let Some(ver) = tls_version {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::TlsVersion,
            SessionConnectionInfo::format_tls_version(ver),
        ));
    }
    if let Some(cipher) = tls_cipher {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::TlsCipher,
            cipher,
        ));
    }
    details.push(ConnectionTechDetail::mono(
        ConnectionDetailKind::Codec,
        snap.active_encoding,
    ));
    details.push(ConnectionTechDetail::mono(
        ConnectionDetailKind::Resolution,
        format!(
            "{}×{} · {}-bit",
            snap.framebuffer_width, snap.framebuffer_height, snap.color_depth_bits
        ),
    ));
    if let Some(gw) = gateway_badge {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Gateway,
            gw,
        ));
    }
    if let Some(tunnel) = via_ssh_badge {
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Tunnel,
            tunnel,
        ));
    }
    let key_exchange = match tls_version {
        Some(ver) => format!(
            "{auth_scheme} · {}",
            SessionConnectionInfo::format_tls_version(ver)
        ),
        None => auth_scheme.to_string(),
    };
    let cipher = tls_cipher
        .map(ToString::to_string)
        .or_else(|| is_standard_rc4.then(|| "RC4".to_string()));
    let is_aead = tls_cipher.is_some_and(SessionConnectionInfo::is_aead_tls_cipher);
    let conn_info = SessionConnectionInfo {
        protocol: "RDP".to_string(),
        endpoint: endpoint.to_string(),
        security_level,
        key_exchange: Some(key_exchange),
        cipher,
        mac: None,
        is_aead,
        host_key: tls_version.map(|_| "X.509".to_string()),
        warnings,
        details,
    };
    let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
        conn_info.into_plugin_event(SCHEME_RDP, ctx.session_id),
    ));
    let _ = ctx.control_tx.send(SessionControlEvent::PluginEvent(
        RdpPluginEvent::DiagnosticsUpdated(diag).into_plugin_event(ctx.session_id),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdp::tls::TlsCertPromptInfo;
    use ironrdp_pdu::geometry::InclusiveRectangle;
    use tokio::net::TcpListener;

    #[test]
    fn provider_validates_scheme_and_profile_targets() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let provider = RdpSessionProvider::new(shared);
        assert_eq!(provider.scheme(), SCHEME_RDP);

        let valid_target = RdpProfile::new("win.lan", 3389).to_session_target();
        let session = provider
            .create_desktop_session(SessionId::new(), &valid_target)
            .expect("valid rdp target");
        assert_eq!(session.target().transport_id, SCHEME_RDP);
        assert!(
            session
                .capabilities()
                .contains(DesktopCapabilities::DYNAMIC_RESIZE)
        );
        assert!(
            session
                .capabilities()
                .contains(DesktopCapabilities::TLS_ENCRYPTED)
        );

        let wrong_scheme =
            SessionTarget::custom("vnc", "vnc://127.0.0.1:5900", &serde_json::json!({}))
                .expect("custom target");
        assert!(matches!(
            provider.create_desktop_session(SessionId::new(), &wrong_scheme),
            Err(TransportError::Other(_))
        ));
    }

    fn sample_tofu_info() -> TlsCertPromptInfo {
        TlsCertPromptInfo {
            endpoint: "selfsigned.lan:3389".to_string(),
            fingerprint_sha256: "ef".repeat(32),
            fingerprint_display: "EF:EF".to_string(),
            previous_fingerprint_display: None,
            is_mismatch: false,
            validation_error: "unknown issuer".to_string(),
        }
    }

    #[tokio::test]
    async fn async_tofu_prompt_handles_accept_reject_cancel_and_timeout() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let sid = SessionId::new();

        // 1. Accept (TrustOnce and TrustAndSave)
        for expected in [TlsTrustDecision::TrustOnce, TlsTrustDecision::TrustAndSave] {
            let ui_shared = Arc::clone(&shared);
            let resolver = tokio::spawn(async move {
                for _ in 0..50 {
                    let popped = ui_shared.read().prompt_queue.lock().pop_front();
                    if let Some(ActiveRdpPrompt::TlsCertificate { reply, .. }) = popped {
                        let _ = reply.send(expected);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                panic!("TOFU prompt never appeared in queue");
            });

            let decision = await_tofu_prompt(
                sid,
                sample_tofu_info(),
                &shared,
                &ctrl_tx,
                Duration::from_secs(2),
                std::future::pending(),
            )
            .await
            .expect("TOFU prompt accepted");
            resolver.await.unwrap();
            assert_eq!(decision, expected);
            assert!(shared.read().prompt_queue.lock().is_empty());
        }

        // 2. Reject
        {
            let ui_shared = Arc::clone(&shared);
            let resolver = tokio::spawn(async move {
                for _ in 0..50 {
                    let popped = ui_shared.read().prompt_queue.lock().pop_front();
                    if let Some(ActiveRdpPrompt::TlsCertificate { reply, .. }) = popped {
                        let _ = reply.send(TlsTrustDecision::Reject);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                panic!("TOFU prompt never appeared in queue");
            });
            let decision = await_tofu_prompt(
                sid,
                sample_tofu_info(),
                &shared,
                &ctrl_tx,
                Duration::from_secs(2),
                std::future::pending(),
            )
            .await
            .expect("TOFU prompt rejected cleanly");
            resolver.await.unwrap();
            assert_eq!(decision, TlsTrustDecision::Reject);
        }

        // 3. Cancellation via external cancellation future cleans up pending queue.
        {
            let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
            let cancel_trigger = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(15)).await;
                let _ = cancel_tx.send(());
            });
            let res = await_tofu_prompt(
                sid,
                sample_tofu_info(),
                &shared,
                &ctrl_tx,
                Duration::from_secs(5),
                async move {
                    let _ = cancel_rx.await;
                },
            )
            .await;
            cancel_trigger.await.unwrap();
            assert_eq!(res, Err(RdpPromptError::Cancelled));
            assert!(shared.read().prompt_queue.lock().is_empty());
        }

        // 4. Timeout removes pending prompt from queue and emits PromptDismissed + warning Notice.
        while ctrl_rx.try_recv().is_ok() {}
        let timed = await_tofu_prompt(
            sid,
            sample_tofu_info(),
            &shared,
            &ctrl_tx,
            Duration::from_millis(30),
            std::future::pending(),
        )
        .await;
        assert!(matches!(timed, Err(RdpPromptError::TimedOut(_))));
        assert!(
            shared.read().prompt_queue.lock().is_empty(),
            "timed-out TOFU prompt must be cleaned up"
        );

        let mut saw_dismissed = false;
        let mut saw_notice = false;
        while let Ok(ev) = ctrl_rx.try_recv() {
            match ev {
                SessionControlEvent::PluginEvent(pe)
                    if matches!(
                        RdpPluginEvent::from_plugin_event(&pe),
                        Some(RdpPluginEvent::PromptDismissed)
                    ) =>
                {
                    saw_dismissed = true;
                }
                SessionControlEvent::Notice(notice)
                    if notice.level == pawsh_core::NoticeLevel::Warning =>
                {
                    saw_notice = true;
                }
                _ => {}
            }
        }
        assert!(saw_dismissed, "expected PromptDismissed on TOFU timeout");
        assert!(saw_notice, "expected warning Notice on TOFU timeout");

        // 5. External removal (e.g. SessionClosed already cleared the queue) does NOT emit a
        //    spurious PromptDismissed that could close an unrelated active overlay.
        while ctrl_rx.try_recv().is_ok() {}
        let ext_shared = Arc::clone(&shared);
        let remover = tokio::spawn(async move {
            for _ in 0..50 {
                if ext_shared.read().cancel_prompts_for_session(sid) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("TOFU prompt never appeared for external removal");
        });
        let ext_res = await_tofu_prompt(
            sid,
            sample_tofu_info(),
            &shared,
            &ctrl_tx,
            Duration::from_secs(2),
            std::future::pending(),
        )
        .await;
        remover.await.unwrap();
        assert_eq!(ext_res, Err(RdpPromptError::Cancelled));
        while let Ok(ev) = ctrl_rx.try_recv() {
            if let SessionControlEvent::PluginEvent(pe) = ev {
                assert!(
                    !matches!(
                        RdpPluginEvent::from_plugin_event(&pe),
                        Some(RdpPluginEvent::PromptDismissed)
                    ),
                    "must not emit PromptDismissed when prompt was already cleared externally"
                );
            }
        }
    }

    #[test]
    fn pointer_move_atomic_pack_unpack_roundtrips_cleanly() {
        assert!(unpack_pointer_move(0).is_none());
        let buttons = DesktopMouseButtons::LEFT | DesktopMouseButtons::RIGHT;
        let packed = pack_pointer_move(1919, 1079, buttons);
        assert_eq!(
            unpack_pointer_move(packed),
            Some(DesktopInputEvent::PointerMove {
                x: 1919,
                y: 1079,
                buttons,
            })
        );
    }

    #[test]
    fn session_cancel_during_auth_prompt_and_loopback_connect_exits_cleanly() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime");

        // 1. Closing while awaiting interactive credentials prompt transitions cleanly to Disconnected.
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut prof_nla = RdpProfile::new("127.0.0.1", 3389);
        prof_nla.security_protocol = RdpSecurityProtocol::Nla;
        let mut sess_auth = RdpSession::new(SessionId::new(), prof_nla, Arc::clone(&shared));
        let mut streams = sess_auth
            .start(rt.handle(), DesktopSize::new(1280, 720, 100))
            .expect("start nla session");

        // Reject double-start cleanly.
        assert!(matches!(
            sess_auth.start(rt.handle(), DesktopSize::new(1280, 720, 100)),
            Err(TransportError::Other(_))
        ));

        rt.block_on(async {
            // Wait for PromptQueued event, then close session (cancels prompt).
            let mut saw_prompt = false;
            for _ in 0..8 {
                if let Ok(Some(ev)) =
                    tokio::time::timeout(Duration::from_secs(2), streams.control_rx.recv()).await
                    && matches!(ev, SessionControlEvent::PluginEvent(_))
                {
                    saw_prompt = true;
                    break;
                }
            }
            assert!(saw_prompt, "expected PromptQueued event");
            sess_auth.close();

            let mut saw_disconnected = false;
            for _ in 0..8 {
                if let Ok(Some(ev)) =
                    tokio::time::timeout(Duration::from_secs(2), streams.control_rx.recv()).await
                    && matches!(
                        ev,
                        SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })
                    )
                {
                    saw_disconnected = true;
                    break;
                }
            }
            assert!(
                saw_disconnected,
                "expected Disconnected after prompt cancel"
            );
        });

        // 2. Live loopback TCP listener that holds socket open: flooding 2000 pointer moves
        //    must NEVER drop Resize / UpdateLiveSettings / Close control commands.
        let listener_port = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind loopback listener");
            let port = listener.local_addr().expect("local addr").port();
            tokio::spawn(async move {
                if let Ok((_sock, _)) = listener.accept().await {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
            port
        });

        let mut prof_tls = RdpProfile::new("127.0.0.1", listener_port);
        prof_tls.security_protocol = RdpSecurityProtocol::Tls;
        prof_tls.reconnect_policy = RdpReconnectPolicy::Off;
        let mut sess_tcp = RdpSession::new(SessionId::new(), prof_tls, Arc::clone(&shared));
        let mut streams_tcp = sess_tcp
            .start(rt.handle(), DesktopSize::new(1280, 720, 100))
            .expect("start loopback session");

        // Flood 2000 pointer moves, then issue control commands + Close.
        for i in 0..2000u16 {
            sess_tcp
                .send_input(DesktopInputEvent::PointerMove {
                    x: i % 1280,
                    y: i % 720,
                    buttons: DesktopMouseButtons::empty(),
                })
                .expect("coalesced pointer move");
        }
        sess_tcp
            .request_resize(DesktopSize::new(1600, 900, 100))
            .expect("resize control cmd");
        sess_tcp
            .update_live_settings(DesktopLiveSettings::default())
            .expect("live settings control cmd");
        sess_tcp.close();

        rt.block_on(async {
            let mut saw_disconnected = false;
            for _ in 0..10 {
                if let Ok(Some(ev)) =
                    tokio::time::timeout(Duration::from_secs(2), streams_tcp.control_rx.recv())
                        .await
                    && matches!(
                        ev,
                        SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })
                    )
                {
                    saw_disconnected = true;
                    break;
                }
            }
            assert!(
                saw_disconnected,
                "expected clean Disconnected after closing loopback connect"
            );
        });
    }

    #[test]
    fn security_label_plugin_event_and_bgra_frame_pipeline_roundtrip() {
        assert_eq!(
            format_security_label(SecurityProtocol::HYBRID, Some("TLSv1_3"), None),
            "NLA/CredSSP · TLSv1_3"
        );
        assert_eq!(
            format_security_label(SecurityProtocol::SSL, Some("TLSv1_2"), None),
            "TLS · TLSv1_2"
        );
        assert_eq!(
            format_security_label(SecurityProtocol::empty(), None, None),
            "Standard RDP (RC4)"
        );

        let sid = SessionId::new();
        let ev = RdpPluginEvent::SaveKnownHost {
            endpoint: "rdp.lan:3389".to_string(),
            sha256_fingerprint: "aa".repeat(32),
        };
        let wrapped = ev.clone().into_plugin_event(sid);
        assert_eq!(RdpPluginEvent::from_plugin_event(&wrapped), Some(ev));

        // End-to-end BGRA8 DecodedImage -> DirtyRegionAccumulator -> DesktopBackBuffer -> DesktopFramebuffer.
        let image = new_bgra_decoded_image(128, 64);
        let mut back = DesktopBackBuffer::new(128, 64);
        let fb = DesktopFramebuffer::new(128, 64);
        let mut dirty = DirtyRegionAccumulator::with_capacity(MAX_DISJOINT_DIRTY_RECTS);
        dirty.push_inclusive(
            &InclusiveRectangle {
                left: 8,
                top: 8,
                right: 39,
                bottom: 39,
            },
            128,
            64,
        );
        assert_eq!(
            sync_decoded_image_to_backbuffer(&image, &mut back, &mut dirty),
            1
        );
        let generation = back.commit_to(&fb);
        assert!(generation >= 1);
        assert_eq!(fb.frame_generation(), generation);
    }

    #[test]
    fn rdg_error_classification_prevents_retry_lockout_on_non_transient_errors() {
        // Non-transient auth / TLS / config / policy rejections MUST be Fatal (zero auto-retry).
        for fatal in [
            RdgError::Unauthorized { status: 401 },
            RdgError::Unauthorized { status: 403 },
            RdgError::Tls("untrusted certificate".to_string()),
            RdgError::InvalidConfig("missing gateway host".to_string()),
            RdgError::ServerRejected {
                stage: "tunnel_authorize",
                code: 0x8007_0005,
            },
            RdgError::Http {
                status: 404,
                detail: "Not Found".to_string(),
            },
        ] {
            assert!(
                is_fatal_rdg_error(&fatal),
                "expected {fatal:?} to be classified as fatal"
            );
            assert!(
                matches!(
                    classify_rdg_error("rdg.corp.example.com:443", &fatal),
                    SessionLoopOutcome::Fatal(_)
                ),
                "expected {fatal:?} to map to SessionLoopOutcome::Fatal"
            );
        }

        // Transient I/O, timeout, and 5xx gateway errors remain retryable TransportLost.
        for transient in [
            RdgError::Io(io::Error::new(io::ErrorKind::TimedOut, "RDG TCP timed out")),
            RdgError::Io(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "connection reset",
            )),
            RdgError::Http {
                status: 503,
                detail: "Service Unavailable".to_string(),
            },
        ] {
            assert!(
                !is_fatal_rdg_error(&transient),
                "expected {transient:?} to be classified as transient"
            );
            assert!(
                matches!(
                    classify_rdg_error("rdg.corp.example.com:443", &transient),
                    SessionLoopOutcome::TransportLost(_)
                ),
                "expected {transient:?} to map to SessionLoopOutcome::TransportLost"
            );
        }
    }

    #[test]
    fn staged_gateway_secret_cleared_on_cancel_and_isolated_by_username() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime");

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let key_alice = gateway_launch_secret_key("rdg.corp.example.com", 443, "alice");
        let key_bob = gateway_launch_secret_key("rdg.corp.example.com", 443, "bob");
        {
            let st = shared.read();
            let mut map = st.gateway_launch_secrets.lock();
            map.insert(key_alice.clone(), SecretString::new("AliceGwSecret!"));
            map.insert(key_bob.clone(), SecretString::new("BobGwSecret!"));
        }

        let mut prof_alice = RdpProfile::new("prod.corp.example.com", 3389);
        prof_alice.security_protocol = RdpSecurityProtocol::Nla;
        prof_alice.gateway.enabled = true;
        prof_alice.gateway.host = "rdg.corp.example.com".to_string();
        prof_alice.gateway.port = 443;
        prof_alice.gateway.use_same_credentials = false;
        prof_alice.gateway.username = Some("alice".to_string());

        let mut sess = RdpSession::new(SessionId::new(), prof_alice, Arc::clone(&shared));
        let mut streams = sess
            .start(rt.handle(), DesktopSize::new(1280, 720, 100))
            .expect("start session");

        rt.block_on(async {
            // Wait for initial NLA prompt, then cancel the connect attempt before RDG dialing.
            for _ in 0..8 {
                if let Ok(Some(SessionControlEvent::PluginEvent(_))) =
                    tokio::time::timeout(Duration::from_secs(2), streams.control_rx.recv()).await
                {
                    break;
                }
            }
            sess.close();
            for _ in 0..8 {
                if let Ok(Some(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected { .. },
                ))) =
                    tokio::time::timeout(Duration::from_secs(2), streams.control_rx.recv()).await
                {
                    break;
                }
            }
        });

        let st = shared.read();
        let map = st.gateway_launch_secrets.lock();
        assert!(
            !map.contains_key(&key_alice),
            "cancelled connect attempt must clear its staged gateway secret"
        );
        assert_eq!(
            map.get(&key_bob).map(SecretString::expose),
            Some("BobGwSecret!"),
            "sibling username staged secret must remain isolated"
        );
    }
}
