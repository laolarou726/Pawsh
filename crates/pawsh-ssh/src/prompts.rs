use crate::types::{
    AuthPrompt, AuthPromptKind, AuthResponse, HostKeyDecision, HostKeyPrompt, HostKeyStatus,
    SshPluginEvent,
};
use parking_lot::Mutex;
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::{mpsc, oneshot};

/// Coordinates asynchronous UI prompts (host key verification & interactive authentication)
/// between background `russh` tasks and the GPUI main thread without blocking either side.
#[derive(Default)]
pub struct SshPromptBroker {
    next_id: AtomicU64,
    closed: AtomicBool,
    pending_host_keys: Mutex<HashMap<u64, oneshot::Sender<HostKeyDecision>>>,
    pending_auth: Mutex<HashMap<u64, oneshot::Sender<AuthResponse>>>,
}

impl SshPromptBroker {
    pub fn new() -> Self {
        Self::default()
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

        rx.await.map_err(|_| TransportError::Closed)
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

        rx.await.map_err(|_| TransportError::Closed)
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
        self.closed.store(true, Ordering::Release);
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
}
