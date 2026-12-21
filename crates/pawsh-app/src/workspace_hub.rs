//! Shared multi-window workspace hub (`WorkspaceHubState`) and GPUI global bus
//! (`AppSharedContext`) coordinating live sessions, cross-window command broadcast,
//! shared Tokio I/O runtime, rotating logger handle, and live i18n/theme synchronization.

use crate::cli::CliLaunchOptions;
use crate::logging_init::LogRuntime;
use crate::updater::UpdateManager;
use gpui::Global;
use parking_lot::RwLock;
use pawsh_config::ConfigStore;
use pawsh_core::{PaneId, RgbColor, SessionId, TabId, WindowId};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{BroadcastTargetInfo, WorkspaceHub};
use pawsh_term::worker::SessionWorkerHandle;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::runtime::Runtime;

/// Live session record published by each open `PawshWorkbench` window into [`WorkspaceHubState`].
#[derive(Clone)]
pub struct WindowSessionEntry {
    pub info: BroadcastTargetInfo,
    pub worker: SessionWorkerHandle,
}

#[derive(Default)]
struct HubInner {
    window_order: Vec<WindowId>,
    by_window: HashMap<WindowId, Vec<WindowSessionEntry>>,
    workers: HashMap<SessionId, SessionWorkerHandle>,
}

/// Process-wide thread-safe [`WorkspaceHub`] tracking every live terminal pane across all
/// open Pawsh application windows.
#[derive(Default)]
pub struct WorkspaceHubState {
    inner: RwLock<HubInner>,
}

impl std::fmt::Debug for WorkspaceHubState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.inner.read();
        f.debug_struct("WorkspaceHubState")
            .field("windows", &guard.window_order.len())
            .field("sessions", &guard.workers.len())
            .finish()
    }
}

impl WorkspaceHubState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the published live pane list for `window_id` atomically.
    pub fn sync_window(&self, window_id: WindowId, entries: Vec<WindowSessionEntry>) {
        let mut guard = self.inner.write();
        if !guard.window_order.contains(&window_id) {
            guard.window_order.push(window_id);
        }
        guard.by_window.insert(window_id, entries);
        rebuild_worker_index(&mut guard);
    }

    /// Removes all entries owned by `window_id` (called when a window closes or drops).
    pub fn unregister_window(&self, window_id: WindowId) {
        let mut guard = self.inner.write();
        guard.by_window.remove(&window_id);
        guard.window_order.retain(|id| *id != window_id);
        rebuild_worker_index(&mut guard);
    }

    /// Writes `bytes` to a single live session across any open window; returns `true` if found.
    pub fn send_to_session(&self, session_id: SessionId, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        let worker = self.inner.read().workers.get(&session_id).cloned();
        if let Some(worker) = worker
            && !worker.is_closed()
        {
            worker.write_bytes(bytes.to_vec());
            return true;
        }
        false
    }

    /// Returns the number of currently registered open windows.
    pub fn window_count(&self) -> usize {
        self.inner.read().window_order.len()
    }

    /// Helper for building a [`BroadcastTargetInfo`] record.
    #[allow(clippy::too_many_arguments)]
    pub fn make_target_info(
        window_id: WindowId,
        window_title: String,
        tab_id: TabId,
        tab_title: String,
        pane_id: PaneId,
        session_id: SessionId,
        label: String,
        transport_id: String,
        env_tag: Option<String>,
        connected: bool,
    ) -> BroadcastTargetInfo {
        BroadcastTargetInfo {
            window_id,
            window_title,
            tab_id,
            tab_title,
            pane_id,
            session_id,
            label,
            transport_id,
            env_tag,
            connected,
        }
    }
}

fn rebuild_worker_index(inner: &mut HubInner) {
    inner.workers.clear();
    for entries in inner.by_window.values() {
        for entry in entries {
            inner
                .workers
                .insert(entry.info.session_id, entry.worker.clone());
        }
    }
}

impl WorkspaceHub for WorkspaceHubState {
    fn list_targets(&self) -> Vec<BroadcastTargetInfo> {
        let guard = self.inner.read();
        let mut out = Vec::with_capacity(guard.workers.len());
        for window_id in &guard.window_order {
            if let Some(entries) = guard.by_window.get(window_id) {
                for entry in entries {
                    out.push(entry.info.clone());
                }
            }
        }
        out
    }

    fn send_bytes(&self, session_ids: &[SessionId], bytes: &[u8]) -> usize {
        if session_ids.is_empty() || bytes.is_empty() {
            return 0;
        }
        let workers: Vec<SessionWorkerHandle> = {
            let guard = self.inner.read();
            session_ids
                .iter()
                .filter_map(|sid| guard.workers.get(sid).cloned())
                .collect()
        };
        let mut sent = 0usize;
        for worker in workers {
            if !worker.is_closed() {
                worker.write_bytes(bytes.to_vec());
                sent += 1;
            }
        }
        sent
    }
}

/// Process-wide GPUI [`Global`] shared across every `PawshWorkbench` and standalone
/// `PluginWindowView` window.
///
/// Updating `revision` via `cx.update_global::<AppSharedContext, _>(...)` automatically
/// wakes all observing sibling windows and standalone plugin windows (e.g. on live locale
/// switching or cross-window UI updates).
pub struct AppSharedContext {
    pub revision: u64,
    pub locale_revision: u64,
    pub appearance_revision: u64,
    pub shared_motion_policy: Option<MotionPolicy>,
    pub ui_reduce_motion: Option<bool>,
    pub shared_system_accent: Option<RgbColor>,
    pub shared_plugin_configs: HashMap<String, toml::Value>,
    pub runtime: Arc<Runtime>,
    pub workspace_hub: Arc<WorkspaceHubState>,
    pub log_runtime: Arc<LogRuntime>,
    pub updater: Arc<UpdateManager>,
    pub config_store: ConfigStore,
    pub cli_opts: CliLaunchOptions,
}

impl Global for AppSharedContext {}

impl AppSharedContext {
    pub fn bump_ui_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn bump_locale_revision(&mut self) {
        self.locale_revision = self.locale_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn publish_plugin_config(&mut self, plugin_id: &str, config: toml::Value) {
        self.shared_plugin_configs
            .insert(plugin_id.to_string(), config);
    }

    pub fn bump_appearance_revision(
        &mut self,
        motion: MotionPolicy,
        ui_reduce_motion: Option<bool>,
        system_accent: Option<RgbColor>,
    ) {
        self.shared_motion_policy = Some(motion);
        self.ui_reduce_motion = ui_reduce_motion;
        self.shared_system_accent = system_accent;
        self.appearance_revision = self.appearance_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{
        SessionControlEvent, SessionTarget, SessionTransport, TerminalSize, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct DummyTransport {
        session_id: SessionId,
        target: SessionTarget,
        tx_written: mpsc::UnboundedSender<Vec<u8>>,
    }

    impl SessionTransport for DummyTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                let (out_tx, output_rx) = mpsc::channel(4);
                let (ctrl_tx, control_rx) = mpsc::unbounded_channel();
                tokio::spawn(async move {
                    let _keep = (out_tx, ctrl_tx);
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                });
                Ok(TransportStreams {
                    output_rx,
                    control_rx,
                })
            })
        }

        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let owned = data.to_vec();
            let tx = self.tx_written.clone();
            Box::pin(async move {
                let _ = tx.send(owned);
                Ok(())
            })
        }

        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { Ok(()) })
        }

        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { Ok(()) })
        }
    }

    #[test]
    fn workspace_hub_lists_targets_across_windows_and_broadcasts_bytes() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let hub = WorkspaceHubState::new();
        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel::<(SessionId, SessionControlEvent)>();
        let hooks = Arc::new(AtomicU64::new(0));
        let dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

        let (w1_tx, mut w1_rx) = mpsc::unbounded_channel();
        let (w2_tx, mut w2_rx) = mpsc::unbounded_channel();

        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let handle1 = SessionWorkerHandle::spawn(
            rt.handle(),
            s1,
            Box::new(DummyTransport {
                session_id: s1,
                target: SessionTarget::local_default(),
                tx_written: w1_tx,
            }),
            WorkerConfig::default(),
            Arc::clone(&hooks),
            Arc::clone(&dirty),
            ctrl_tx.clone(),
        );
        let handle2 = SessionWorkerHandle::spawn(
            rt.handle(),
            s2,
            Box::new(DummyTransport {
                session_id: s2,
                target: SessionTarget::local_default(),
                tx_written: w2_tx,
            }),
            WorkerConfig::default(),
            hooks,
            dirty,
            ctrl_tx,
        );

        let win1 = WindowId::new();
        let win2 = WindowId::new();
        let _ = SessionTarget::local_default();

        hub.sync_window(
            win1,
            vec![WindowSessionEntry {
                info: WorkspaceHubState::make_target_info(
                    win1,
                    "Window 1".into(),
                    TabId::new(),
                    "dev".into(),
                    PaneId::new(),
                    s1,
                    "dev-host".into(),
                    "ssh".into(),
                    Some("dev".into()),
                    true,
                ),
                worker: handle1.clone(),
            }],
        );
        hub.sync_window(
            win2,
            vec![WindowSessionEntry {
                info: WorkspaceHubState::make_target_info(
                    win2,
                    "Window 2".into(),
                    TabId::new(),
                    "prod".into(),
                    PaneId::new(),
                    s2,
                    "prod-host".into(),
                    "ssh".into(),
                    Some("prod".into()),
                    true,
                ),
                worker: handle2.clone(),
            }],
        );

        let targets = hub.list_targets();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].window_id, win1);
        assert_eq!(targets[1].window_id, win2);

        // Give spawned workers a moment to complete `start()` before writing.
        rt.block_on(async {
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        });

        let sent = hub.send_bytes(&[s1, s2], b"uptime\r");
        assert_eq!(sent, 2);

        let got1 = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), w1_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        let got2 = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), w2_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        assert_eq!(got1, b"uptime\r");
        assert_eq!(got2, b"uptime\r");

        hub.unregister_window(win1);
        assert_eq!(hub.list_targets().len(), 1);
        handle1.close();
        handle2.close();
    }

    #[test]
    fn shared_context_bump_appearance_revision_updates_system_accent() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let store = ConfigStore::at_dir(std::env::temp_dir().join("pawsh-hub-accent-test"));
        let log_runtime = LogRuntime::init(&pawsh_config::LogConfig::default(), store.root_dir());
        let updater = UpdateManager::new(
            Arc::new(rt),
            store.root_dir(),
            &pawsh_config::UpdateSettings::default(),
            true,
        );
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut shared = AppSharedContext {
            revision: 1,
            locale_revision: 1,
            appearance_revision: 1,
            shared_motion_policy: None,
            ui_reduce_motion: None,
            shared_system_accent: None,
            shared_plugin_configs: HashMap::new(),
            runtime,
            workspace_hub: Arc::new(WorkspaceHubState::new()),
            log_runtime,
            updater,
            config_store: store,
            cli_opts: CliLaunchOptions::default(),
        };

        let accent = RgbColor::from_u32(0xA3671E);
        shared.bump_appearance_revision(MotionPolicy::instant(), Some(false), Some(accent));
        assert_eq!(shared.appearance_revision, 2);
        assert_eq!(shared.revision, 2);
        assert_eq!(shared.shared_system_accent, Some(accent));
        assert_eq!(shared.ui_reduce_motion, Some(false));
    }
}
