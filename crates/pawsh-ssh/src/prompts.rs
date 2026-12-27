use crate::types::{
    AuthPrompt, AuthPromptKind, AuthResponse, HostKeyDecision, HostKeyPrompt, HostKeyStatus,
    SshNoticeKey, SshPluginEvent,
};
use parking_lot::Mutex;
use pawsh_core::{SessionControlEvent, SessionId, SessionNotice, TransportError};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};

/// Default timeout for unanswered interactive SSH prompts (host-key verification & auth)
/// so abandoned prompts never leak state or hang connections indefinitely.
pub const DEFAULT_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// Coordinates asynchronous UI prompts (host key verification & interactive authentication)
/// between background `russh` tasks and the GPUI main thread without blocking either side.
pub struct SshPromptBroker {
    next_id: AtomicU64,
    closed: AtomicBool,
    timeout: Duration,
    pending_host_keys: Mutex<HashMap<u64, oneshot::Sender<HostKeyDecision>>>,
    pending_auth: Mutex<HashMap<u64, oneshot::Sender<AuthResponse>>>,
    hardware_touch_cancel: Arc<AtomicBool>,
}

impl Default for SshPromptBroker {
    fn default() -> Self {
        Self::with_timeout(DEFAULT_PROMPT_TIMEOUT)
    }
}

impl SshPromptBroker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a broker with an explicit prompt response timeout.
    pub fn with_timeout(timeout: Duration) -> Self {
        let clamped = if timeout.is_zero() {
            Duration::from_millis(1)
        } else {
            timeout
        };
        Self {
            next_id: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            timeout: clamped,
            pending_host_keys: Mutex::new(HashMap::new()),
            pending_auth: Mutex::new(HashMap::new()),
            hardware_touch_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the shared cancellation flag observed by in-flight FIDO2 CTAPHID operations.
    pub fn hardware_touch_cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.hardware_touch_cancel)
    }

    /// Clears the FIDO2 hardware-touch cancellation flag before starting a new assertion,
    /// unless the broker is already permanently closed (in which case cancellation stays sticky).
    pub fn reset_hardware_touch_cancel(&self) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        self.hardware_touch_cancel.store(false, Ordering::SeqCst);
        if self.closed.load(Ordering::SeqCst) {
            self.hardware_touch_cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Signals any in-flight FIDO2 CTAPHID operation to send `CTAPHID_CANCEL` and abort.
    pub fn cancel_hardware_touch(&self) {
        self.hardware_touch_cancel.store(true, Ordering::SeqCst);
    }

    /// Returns the configured interactive prompt timeout.
    #[inline]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Returns `true` if the broker has been permanently closed (e.g. session disconnected).
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Returns the total number of currently outstanding host-key and auth prompts.
    pub fn pending_count(&self) -> usize {
        let hk = self.pending_host_keys.lock().len();
        let auth = self.pending_auth.lock().len();
        hk + auth
    }

    /// Registers a pending host-key verification request and returns `(request_id, receiver)`.
    ///
    /// If the broker is already closed, the returned receiver resolves immediately with `Err`.
    pub fn register_host_key(&self) -> (u64, oneshot::Receiver<HostKeyDecision>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        if !self.is_closed() {
            let mut map = self.pending_host_keys.lock();
            if !self.is_closed() {
                map.insert(id, tx);
            }
        }
        (id, rx)
    }

    /// Registers a pending interactive authentication request and returns `(request_id, receiver)`.
    ///
    /// If the broker is already closed, the returned receiver resolves immediately with `Err`.
    pub fn register_auth(&self) -> (u64, oneshot::Receiver<AuthResponse>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        if !self.is_closed() {
            let mut map = self.pending_auth.lock();
            if !self.is_closed() {
                map.insert(id, tx);
            }
        }
        (id, rx)
    }

    /// Emits a [`SessionControlEvent::PluginEvent`] carrying [`SshPluginEvent::HostKeyChallenge`]
    /// and asynchronously awaits the user's decision.
    ///
    /// Cleans up its registration automatically if the future is dropped or the broker is closed.
    #[allow(
        clippy::too_many_arguments,
        reason = "host key challenge event requires full session and host key metadata"
    )]
    pub async fn request_host_key(
        &self,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        session_id: SessionId,
        host: String,
        port: u16,
        key_type: String,
        fingerprint_sha256: String,
        status: HostKeyStatus,
    ) -> Result<HostKeyDecision, TransportError> {
        let (request_id, rx) = self.register_host_key();
        let _guard = HostKeyDropGuard {
            broker: self,
            request_id,
        };

        let prompt = HostKeyPrompt {
            request_id,
            session_id,
            host,
            port,
            key_type,
            fingerprint_sha256,
            status,
        };

        let plugin_event = SshPluginEvent::HostKeyChallenge(prompt).into_plugin_event(session_id);
        if control_tx
            .send(SessionControlEvent::PluginEvent(plugin_event))
            .is_err()
        {
            return Err(TransportError::Closed);
        }

        self.await_prompt_response(rx, control_tx, session_id, request_id, false, None)
            .await
    }

    /// Like [`Self::request_host_key`], additionally aborting immediately when `cancel_rx`
    /// transitions to `true`.
    pub async fn request_host_key_cancellable(
        &self,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        mut prompt: HostKeyPrompt,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<HostKeyDecision, TransportError> {
        if *cancel_rx.borrow() {
            return Err(TransportError::Closed);
        }
        let session_id = prompt.session_id;
        let (request_id, rx) = self.register_host_key();
        let _guard = HostKeyDropGuard {
            broker: self,
            request_id,
        };
        prompt.request_id = request_id;

        let plugin_event = SshPluginEvent::HostKeyChallenge(prompt).into_plugin_event(session_id);
        if control_tx
            .send(SessionControlEvent::PluginEvent(plugin_event))
            .is_err()
        {
            return Err(TransportError::Closed);
        }

        self.await_prompt_response(
            rx,
            control_tx,
            session_id,
            request_id,
            false,
            Some(cancel_rx),
        )
        .await
    }

    /// Emits a [`SessionControlEvent::PluginEvent`] carrying [`SshPluginEvent::AuthChallenge`]
    /// and asynchronously awaits the user's credentials.
    ///
    /// Cleans up its registration automatically if the future is dropped or the broker is closed.
    pub async fn request_auth(
        &self,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        session_id: SessionId,
        host: String,
        username: String,
        kind: AuthPromptKind,
    ) -> Result<AuthResponse, TransportError> {
        self.request_auth_with_options(
            control_tx, session_id, host, 22, username, kind, false, None,
        )
        .await
    }

    /// Emits an [`SshPluginEvent::AuthChallenge`] carrying port, save capability, and optional
    /// status hint, then asynchronously awaits the user's credentials.
    #[allow(
        clippy::too_many_arguments,
        reason = "auth challenge event requires full session, target, and UI hint metadata"
    )]
    pub async fn request_auth_with_options(
        &self,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        session_id: SessionId,
        host: String,
        port: u16,
        username: String,
        kind: AuthPromptKind,
        can_save: bool,
        status_hint: Option<String>,
    ) -> Result<AuthResponse, TransportError> {
        let (request_id, rx) = self.register_auth();
        let _guard = AuthDropGuard {
            broker: self,
            request_id,
        };

        let prompt = AuthPrompt {
            request_id,
            session_id,
            host,
            port,
            username,
            kind,
            can_save,
            status_hint,
        };

        let plugin_event = SshPluginEvent::AuthChallenge(prompt).into_plugin_event(session_id);
        if control_tx
            .send(SessionControlEvent::PluginEvent(plugin_event))
            .is_err()
        {
            return Err(TransportError::Closed);
        }

        self.await_prompt_response(rx, control_tx, session_id, request_id, true, None)
            .await
    }

    /// Like [`Self::request_auth_with_options`], additionally aborting immediately when
    /// `cancel_rx` transitions to `true`.
    pub async fn request_auth_cancellable(
        &self,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        mut prompt: AuthPrompt,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<AuthResponse, TransportError> {
        if *cancel_rx.borrow() {
            return Err(TransportError::Closed);
        }
        let session_id = prompt.session_id;
        let (request_id, rx) = self.register_auth();
        let _guard = AuthDropGuard {
            broker: self,
            request_id,
        };
        prompt.request_id = request_id;

        let plugin_event = SshPluginEvent::AuthChallenge(prompt).into_plugin_event(session_id);
        if control_tx
            .send(SessionControlEvent::PluginEvent(plugin_event))
            .is_err()
        {
            return Err(TransportError::Closed);
        }

        self.await_prompt_response(
            rx,
            control_tx,
            session_id,
            request_id,
            true,
            Some(cancel_rx),
        )
        .await
    }

    async fn await_prompt_response<T>(
        &self,
        rx: oneshot::Receiver<T>,
        control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
        session_id: SessionId,
        request_id: u64,
        is_auth: bool,
        cancel_rx: Option<&mut watch::Receiver<bool>>,
    ) -> Result<T, TransportError> {
        let timeout = self.timeout;
        let wait_cancel = async move {
            if let Some(rx) = cancel_rx {
                if *rx.borrow() {
                    return;
                }
                while rx.changed().await.is_ok() {
                    if *rx.borrow() {
                        return;
                    }
                }
            }
            std::future::pending::<()>().await;
        };

        let result = tokio::select! {
            biased;
            () = wait_cancel => {
                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                    SshPluginEvent::PromptExpired {
                        session_id,
                        request_id,
                    }
                    .into_plugin_event(session_id),
                ));
                return Err(TransportError::Closed);
            }
            res = tokio::time::timeout(timeout, rx) => res,
        };

        match result {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(_)) => Err(TransportError::Closed),
            Err(_elapsed) => {
                let secs = timeout.as_secs().max(1);
                let localized = SshNoticeKey::prompt_timed_out(secs)
                    .format_static(pawsh_core::current_locale());
                tracing::warn!(
                    %session_id,
                    request_id,
                    timeout_secs = secs,
                    is_auth,
                    "SSH interactive prompt timed out; cleaning up pending prompt"
                );
                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                    SshPluginEvent::PromptExpired {
                        session_id,
                        request_id,
                    }
                    .into_plugin_event(session_id),
                ));
                let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::warning(
                    localized, 6_500,
                )));
                let err_msg = format!(
                    "SSH {} prompt timed out after {}s",
                    if is_auth {
                        "authentication"
                    } else {
                        "host key verification"
                    },
                    secs
                );
                if is_auth {
                    Err(TransportError::AuthFailed(err_msg))
                } else {
                    Err(TransportError::ConnectionFailed(err_msg))
                }
            }
        }
    }

    /// Delivers the user's host-key decision to the waiting SSH handshake task.
    pub fn resolve_host_key(
        &self,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Result<(), TransportError> {
        let tx = self
            .pending_host_keys
            .lock()
            .remove(&request_id)
            .ok_or_else(|| {
                TransportError::Other(format!("no pending host-key request with id {request_id}"))
            })?;
        tx.send(decision).map_err(|_| TransportError::Closed)
    }

    /// Delivers the user's interactive auth response to the waiting SSH handshake task.
    pub fn resolve_auth(
        &self,
        request_id: u64,
        response: AuthResponse,
    ) -> Result<(), TransportError> {
        let tx = self
            .pending_auth
            .lock()
            .remove(&request_id)
            .ok_or_else(|| {
                TransportError::Other(format!("no pending auth request with id {request_id}"))
            })?;
        tx.send(response).map_err(|_| TransportError::Closed)
    }

    /// Cancels a single pending host-key prompt, waking its waiter with cancellation.
    pub fn cancel_host_key(&self, request_id: u64) -> bool {
        self.pending_host_keys.lock().remove(&request_id).is_some()
    }

    /// Cancels a single pending auth prompt, waking its waiter with cancellation.
    pub fn cancel_auth(&self, request_id: u64) -> bool {
        self.pending_auth.lock().remove(&request_id).is_some()
    }

    /// Cancels all currently pending host-key and auth prompts without closing the broker.
    pub fn cancel_all(&self) {
        self.pending_host_keys.lock().clear();
        self.pending_auth.lock().clear();
    }

    /// Marks the broker as permanently closed and cancels all pending prompts (e.g. on disconnect).
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.hardware_touch_cancel.store(true, Ordering::SeqCst);
        self.cancel_all();
    }
}

struct HostKeyDropGuard<'a> {
    broker: &'a SshPromptBroker,
    request_id: u64,
}

impl Drop for HostKeyDropGuard<'_> {
    fn drop(&mut self) {
        self.broker
            .pending_host_keys
            .lock()
            .remove(&self.request_id);
    }
}

struct AuthDropGuard<'a> {
    broker: &'a SshPromptBroker,
    request_id: u64,
}

impl Drop for AuthDropGuard<'_> {
    fn drop(&mut self) {
        self.broker.pending_auth.lock().remove(&self.request_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn prompt_broker_resolves_host_key_and_auth() {
        let broker = SshPromptBroker::new();
        let (hk_id, hk_rx) = broker.register_host_key();
        broker
            .resolve_host_key(hk_id, HostKeyDecision::AcceptAndSave)
            .unwrap();
        assert_eq!(hk_rx.await.unwrap(), HostKeyDecision::AcceptAndSave);

        let (auth_id, auth_rx) = broker.register_auth();
        broker
            .resolve_auth(auth_id, AuthResponse::Submit("secret".into()))
            .unwrap();
        assert_eq!(
            auth_rx.await.unwrap(),
            AuthResponse::Submit("secret".into())
        );
        assert_eq!(broker.pending_count(), 0);
    }

    #[tokio::test]
    async fn prompt_broker_async_event_roundtrip_and_cancellation() {
        let broker = Arc::new(SshPromptBroker::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sid = SessionId::new();

        // Host key request/response via SessionEvent
        let b1 = Arc::clone(&broker);
        let tx1 = tx.clone();
        let hk_task = tokio::spawn(async move {
            b1.request_host_key(
                &tx1,
                sid,
                "example.com".into(),
                22,
                "ssh-ed25519".into(),
                "SHA256:abc".into(),
                HostKeyStatus::Unknown,
            )
            .await
        });

        let event = rx.recv().await.unwrap();
        let req_id = match event {
            SessionControlEvent::PluginEvent(ev) => match SshPluginEvent::from_plugin_event(&ev) {
                Some(SshPluginEvent::HostKeyChallenge(p)) => {
                    assert_eq!(p.host, "example.com");
                    p.request_id
                }
                other => panic!("expected HostKeyChallenge, got {other:?}"),
            },
            other => panic!("expected PluginEvent, got {other:?}"),
        };
        assert_eq!(broker.pending_count(), 1);
        broker
            .resolve_host_key(req_id, HostKeyDecision::AcceptOnce)
            .unwrap();
        assert_eq!(hk_task.await.unwrap().unwrap(), HostKeyDecision::AcceptOnce);
        assert_eq!(broker.pending_count(), 0);

        // Auth cancellation on disconnect/close
        let b2 = Arc::clone(&broker);
        let tx2 = tx.clone();
        let auth_task = tokio::spawn(async move {
            b2.request_auth(
                &tx2,
                sid,
                "example.com".into(),
                "alice".into(),
                AuthPromptKind::Password,
            )
            .await
        });

        let event = rx.recv().await.unwrap();
        assert!(matches!(
            event,
            SessionControlEvent::PluginEvent(ref ev)
                if matches!(
                    SshPluginEvent::from_plugin_event(ev),
                    Some(SshPluginEvent::AuthChallenge(_))
                )
        ));
        assert_eq!(broker.pending_count(), 1);

        broker.close();
        assert!(broker.is_closed());
        assert_eq!(broker.pending_count(), 0);
        assert!(matches!(
            auth_task.await.unwrap(),
            Err(TransportError::Closed)
        ));

        // New requests after close fail immediately instead of hanging
        let post_close = broker
            .request_auth(
                &tx,
                sid,
                "example.com".into(),
                "alice".into(),
                AuthPromptKind::Password,
            )
            .await;
        assert!(matches!(post_close, Err(TransportError::Closed)));
    }

    #[tokio::test]
    async fn prompt_broker_times_out_abandoned_prompts_and_cleans_up_state() {
        let broker = SshPromptBroker::with_timeout(Duration::from_millis(40));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sid = SessionId::new();

        // 1. Host key prompt timeout cleans up pending map and emits PromptExpired + Notice.
        let hk_res = broker
            .request_host_key(
                &tx,
                sid,
                "timeout.example.com".into(),
                22,
                "ssh-ed25519".into(),
                "SHA256:timeout".into(),
                HostKeyStatus::Unknown,
            )
            .await;
        assert!(matches!(
            hk_res,
            Err(TransportError::ConnectionFailed(ref m)) if m.contains("timed out")
        ));
        assert_eq!(
            broker.pending_count(),
            0,
            "timed-out host-key prompt must be removed from pending map"
        );

        let mut saw_expired = false;
        let mut saw_notice = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if matches!(
                        SshPluginEvent::from_plugin_event(&pe),
                        Some(SshPluginEvent::PromptExpired { session_id, .. }) if session_id == sid
                    ) {
                        saw_expired = true;
                    }
                }
                SessionControlEvent::Notice(notice) => {
                    assert_eq!(notice.level, pawsh_core::NoticeLevel::Warning);
                    saw_notice = true;
                }
                _ => {}
            }
        }
        assert!(saw_expired, "expected PromptExpired event on timeout");
        assert!(saw_notice, "expected warning Notice on timeout");

        // 2. Auth prompt timeout also cleans up pending state and returns AuthFailed.
        let auth_res = broker
            .request_auth(
                &tx,
                sid,
                "timeout.example.com".into(),
                "alice".into(),
                AuthPromptKind::Password,
            )
            .await;
        assert!(matches!(
            auth_res,
            Err(TransportError::AuthFailed(ref m)) if m.contains("timed out")
        ));
        assert_eq!(broker.pending_count(), 0);
    }

    #[tokio::test]
    async fn prompt_broker_cancellable_aborts_immediately_and_cleans_up() {
        let broker = Arc::new(SshPromptBroker::with_timeout(Duration::from_secs(30)));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let sid = SessionId::new();

        let b_clone = Arc::clone(&broker);
        let tx_clone = tx.clone();
        let task = tokio::spawn(async move {
            b_clone
                .request_auth_cancellable(
                    &tx_clone,
                    AuthPrompt {
                        request_id: 0,
                        session_id: sid,
                        host: "cancel.example.com".into(),
                        port: 22,
                        username: "bob".into(),
                        kind: AuthPromptKind::Password,
                        can_save: false,
                        status_hint: None,
                    },
                    &mut cancel_rx,
                )
                .await
        });

        // Wait for AuthChallenge to be emitted, then cancel via watch token.
        let challenge = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(challenge, SessionControlEvent::PluginEvent(_)));
        assert_eq!(broker.pending_count(), 1);

        cancel_tx.send(true).unwrap();
        let res = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("cancelled prompt must finish immediately")
            .unwrap();
        assert!(matches!(res, Err(TransportError::Closed)));
        assert_eq!(broker.pending_count(), 0);

        let expired = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            expired,
            SessionControlEvent::PluginEvent(ref pe)
                if matches!(
                    SshPluginEvent::from_plugin_event(pe),
                    Some(SshPluginEvent::PromptExpired { session_id, .. }) if session_id == sid
                )
        ));
    }

    #[test]
    fn prompt_broker_close_keeps_hardware_touch_cancel_sticky_across_reset() {
        let broker = SshPromptBroker::new();
        let token = broker.hardware_touch_cancel_token();
        assert!(!token.load(Ordering::Acquire));

        // While open, cancel_hardware_touch can be cleared for a subsequent assertion.
        broker.cancel_hardware_touch();
        assert!(token.load(Ordering::Acquire));
        broker.reset_hardware_touch_cancel();
        assert!(!token.load(Ordering::Acquire));

        // Once permanently closed, cancellation MUST remain sticky even if reset is called.
        broker.close();
        assert!(broker.is_closed());
        assert!(token.load(Ordering::Acquire));
        broker.reset_hardware_touch_cancel();
        assert!(
            token.load(Ordering::Acquire),
            "reset_hardware_touch_cancel must not clear cancellation on a closed broker"
        );
    }
}
