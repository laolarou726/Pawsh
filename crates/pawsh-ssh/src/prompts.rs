use parking_lot::Mutex;
use pawsh_core::{AuthResponse, HostKeyDecision, TransportError};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;

/// Coordinates asynchronous UI prompts (host key verification & interactive authentication)
/// between background `russh` tasks and the GPUI main thread without blocking either side.
#[derive(Default)]
pub struct SshPromptBroker {
    next_id: AtomicU64,
    pending_host_keys: Mutex<HashMap<u64, oneshot::Sender<HostKeyDecision>>>,
    pending_auth: Mutex<HashMap<u64, oneshot::Sender<AuthResponse>>>,
}

impl SshPromptBroker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a pending host-key verification request and returns `(request_id, receiver)`.
    pub fn register_host_key(&self) -> (u64, oneshot::Receiver<HostKeyDecision>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending_host_keys.lock().insert(id, tx);
        (id, rx)
    }

    /// Registers a pending interactive authentication request and returns `(request_id, receiver)`.
    pub fn register_auth(&self) -> (u64, oneshot::Receiver<AuthResponse>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending_auth.lock().insert(id, tx);
        (id, rx)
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
        tx.send(decision)
            .map_err(|_| TransportError::Closed)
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
        tx.send(response)
            .map_err(|_| TransportError::Closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(auth_rx.await.unwrap(), AuthResponse::Submit("secret".into()));
    }
}
