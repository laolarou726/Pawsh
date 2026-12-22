//! Interactive SFTP transfer conflict resolution broker and "Apply to all" state machine.

use crate::i18n::SftpKey;
use crate::state::SftpInstanceKey;
use crate::transfers::TransferDirection;
use parking_lot::Mutex;
use pawsh_ssh::{ConflictTargetInfo, TransferConflictPolicy};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use tokio::sync::oneshot;

/// Unique identifier for an interactive transfer conflict prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConflictPromptId(pub u64);

/// User's response to a [`ConflictPromptSnapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Apply the chosen policy (Overwrite, Skip, Rename, OverwriteIfNewer).
    Apply(TransferConflictPolicy),
    /// Cancel the transfer immediately.
    Cancel,
}

/// Immutable snapshot of a pending transfer conflict rendered by the Conflict Modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictPromptSnapshot {
    pub id: ConflictPromptId,
    pub instance_key: SftpInstanceKey,
    pub direction: TransferDirection,
    pub file_name: String,
    pub source_path: String,
    pub target_path: String,
    pub source_info: ConflictTargetInfo,
    pub existing_info: ConflictTargetInfo,
    pub apply_to_all: bool,
}

struct PendingConflict {
    snapshot: ConflictPromptSnapshot,
    responder: oneshot::Sender<ConflictResolution>,
}

/// Thread-safe broker bridging async SFTP transfer tasks with the GPUI Transfer Conflict Modal.
pub struct ConflictBroker {
    next_id: AtomicU64,
    pending_len: AtomicUsize,
    inner: Mutex<ConflictBrokerState>,
}

#[derive(Default)]
struct ConflictBrokerState {
    queue: VecDeque<PendingConflict>,
    batch_overrides: HashMap<SftpInstanceKey, TransferConflictPolicy>,
}

impl Default for ConflictBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl ConflictBroker {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            pending_len: AtomicUsize::new(0),
            inner: Mutex::new(ConflictBrokerState::default()),
        }
    }

    /// Returns the active effective policy for `instance_key`, honoring any "Apply to all"
    /// batch override set by the user during the current transfer session.
    pub fn effective_policy(
        &self,
        instance_key: SftpInstanceKey,
        configured_default: TransferConflictPolicy,
    ) -> TransferConflictPolicy {
        self.inner
            .lock()
            .batch_overrides
            .get(&instance_key)
            .copied()
            .unwrap_or(configured_default)
    }

    /// Explicitly sets a session-wide "Apply to all" override policy for `instance_key`.
    pub fn set_batch_override(
        &self,
        instance_key: SftpInstanceKey,
        policy: TransferConflictPolicy,
    ) {
        if policy != TransferConflictPolicy::Ask {
            self.inner
                .lock()
                .batch_overrides
                .insert(instance_key, policy);
        }
    }

    /// Clears any active "Apply to all" batch override for `instance_key`.
    pub fn clear_batch_override(&self, instance_key: SftpInstanceKey) {
        self.inner.lock().batch_overrides.remove(&instance_key);
    }

    /// Returns the currently set batch override for `instance_key`, if any.
    pub fn batch_override(&self, instance_key: SftpInstanceKey) -> Option<TransferConflictPolicy> {
        self.inner
            .lock()
            .batch_overrides
            .get(&instance_key)
            .copied()
    }

    /// Enqueues a new interactive conflict prompt and returns `(ConflictPromptId, Receiver)`.
    #[allow(
        clippy::too_many_arguments,
        reason = "conflict prompt request requires instance key, transfer direction, file paths, and both source/existing metadata"
    )]
    pub fn request_decision(
        &self,
        instance_key: SftpInstanceKey,
        direction: TransferDirection,
        file_name: impl Into<String>,
        source_path: impl Into<String>,
        target_path: impl Into<String>,
        source_info: ConflictTargetInfo,
        existing_info: ConflictTargetInfo,
    ) -> (ConflictPromptId, oneshot::Receiver<ConflictResolution>) {
        let id = ConflictPromptId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        let snapshot = ConflictPromptSnapshot {
            id,
            instance_key,
            direction,
            file_name: file_name.into(),
            source_path: source_path.into(),
            target_path: target_path.into(),
            source_info,
            existing_info,
            apply_to_all: false,
        };
        let mut guard = self.inner.lock();
        if let Some(&override_policy) = guard.batch_overrides.get(&instance_key) {
            let _ = tx.send(ConflictResolution::Apply(override_policy));
            return (id, rx);
        }
        guard.queue.push_back(PendingConflict {
            snapshot,
            responder: tx,
        });
        self.pending_len.store(guard.queue.len(), Ordering::Release);
        (id, rx)
    }

    /// Returns the front-most pending conflict prompt for `instance_key`, if any.
    pub fn active_prompt_for(
        &self,
        instance_key: SftpInstanceKey,
    ) -> Option<ConflictPromptSnapshot> {
        self.inner
            .lock()
            .queue
            .iter()
            .find(|p| p.snapshot.instance_key == instance_key)
            .map(|p| p.snapshot.clone())
    }

    /// Returns the front-most pending conflict prompt across all instances, if any.
    pub fn front_prompt(&self) -> Option<ConflictPromptSnapshot> {
        self.inner.lock().queue.front().map(|p| p.snapshot.clone())
    }

    /// Lock-free check for whether any interactive conflict prompt is currently pending.
    #[inline]
    pub fn has_pending(&self) -> bool {
        self.pending_len.load(Ordering::Acquire) > 0
    }

    /// Number of currently queued conflict prompts awaiting user input.
    pub fn pending_count(&self) -> usize {
        self.pending_len.load(Ordering::Acquire)
    }

    /// Toggles the "Apply to all" checkbox state on a pending conflict prompt.
    pub fn toggle_apply_to_all(&self, id: ConflictPromptId) -> Option<bool> {
        let mut guard = self.inner.lock();
        let entry = guard.queue.iter_mut().find(|p| p.snapshot.id == id)?;
        entry.snapshot.apply_to_all = !entry.snapshot.apply_to_all;
        Some(entry.snapshot.apply_to_all)
    }

    /// Sets the "Apply to all" checkbox state on a pending conflict prompt.
    pub fn set_apply_to_all(&self, id: ConflictPromptId, apply_to_all: bool) -> bool {
        let mut guard = self.inner.lock();
        if let Some(entry) = guard.queue.iter_mut().find(|p| p.snapshot.id == id) {
            entry.snapshot.apply_to_all = apply_to_all;
            return true;
        }
        false
    }

    /// Resolves a pending conflict prompt with `resolution`.
    ///
    /// When the prompt has `apply_to_all == true` and `resolution` is `Apply(policy)` (for a
    /// non-`Ask` policy), records a batch override for that instance and immediately resolves any
    /// additional queued prompts belonging to the same instance with the same policy.
    pub fn resolve(
        &self,
        id: ConflictPromptId,
        resolution: ConflictResolution,
    ) -> Option<SftpInstanceKey> {
        let mut to_notify: Vec<(oneshot::Sender<ConflictResolution>, ConflictResolution)> =
            Vec::new();
        let instance_key = {
            let mut guard = self.inner.lock();
            let pos = guard.queue.iter().position(|p| p.snapshot.id == id)?;
            let item = guard.queue.remove(pos)?;
            let key = item.snapshot.instance_key;
            let apply_all = item.snapshot.apply_to_all;
            to_notify.push((item.responder, resolution));

            if apply_all
                && let ConflictResolution::Apply(policy) = resolution
                && policy != TransferConflictPolicy::Ask
            {
                guard.batch_overrides.insert(key, policy);
                let mut remaining = VecDeque::with_capacity(guard.queue.len());
                while let Some(other) = guard.queue.pop_front() {
                    if other.snapshot.instance_key == key {
                        to_notify.push((other.responder, ConflictResolution::Apply(policy)));
                    } else {
                        remaining.push_back(other);
                    }
                }
                guard.queue = remaining;
            }
            self.pending_len.store(guard.queue.len(), Ordering::Release);
            key
        };

        for (tx, res) in to_notify {
            let _ = tx.send(res);
        }
        Some(instance_key)
    }

    /// Cancels all pending prompts and clears batch overrides for `instance_key`.
    pub fn cancel_for_instance(&self, instance_key: SftpInstanceKey) {
        let mut responders = Vec::new();
        {
            let mut guard = self.inner.lock();
            guard.batch_overrides.remove(&instance_key);
            let mut remaining = VecDeque::with_capacity(guard.queue.len());
            while let Some(item) = guard.queue.pop_front() {
                if item.snapshot.instance_key == instance_key {
                    responders.push(item.responder);
                } else {
                    remaining.push_back(item);
                }
            }
            guard.queue = remaining;
            self.pending_len.store(guard.queue.len(), Ordering::Release);
        }
        for tx in responders {
            let _ = tx.send(ConflictResolution::Cancel);
        }
    }

    /// Cancels all pending prompts and clears all batch overrides across all instances.
    pub fn cancel_all(&self) {
        let responders: Vec<_> = {
            let mut guard = self.inner.lock();
            guard.batch_overrides.clear();
            let out = guard.queue.drain(..).map(|p| p.responder).collect();
            self.pending_len.store(0, Ordering::Release);
            out
        };
        for tx in responders {
            let _ = tx.send(ConflictResolution::Cancel);
        }
    }
}

/// Cycles to the next [`TransferConflictPolicy`] in the toolbar selector.
pub const fn next_conflict_policy(policy: TransferConflictPolicy) -> TransferConflictPolicy {
    match policy {
        TransferConflictPolicy::Ask => TransferConflictPolicy::Overwrite,
        TransferConflictPolicy::Overwrite => TransferConflictPolicy::OverwriteIfNewer,
        TransferConflictPolicy::OverwriteIfNewer => TransferConflictPolicy::Rename,
        TransferConflictPolicy::Rename => TransferConflictPolicy::Skip,
        TransferConflictPolicy::Skip => TransferConflictPolicy::Ask,
    }
}

/// Typed translation key for a [`TransferConflictPolicy`]'s short UI label.
pub const fn conflict_policy_key(policy: TransferConflictPolicy) -> SftpKey {
    match policy {
        TransferConflictPolicy::Ask => SftpKey::ConflictPolicyAsk,
        TransferConflictPolicy::Overwrite => SftpKey::ConflictPolicyOverwrite,
        TransferConflictPolicy::OverwriteIfNewer => SftpKey::ConflictPolicyOverwriteNewer,
        TransferConflictPolicy::Rename => SftpKey::ConflictPolicyRename,
        TransferConflictPolicy::Skip => SftpKey::ConflictPolicySkip,
    }
}

/// Translation key for a [`TransferConflictPolicy`]'s short UI label.
pub const fn conflict_policy_i18n_key(policy: TransferConflictPolicy) -> &'static str {
    conflict_policy_key(policy).key()
}
