//! iTerm2-style [`TmuxControlAdapter`] translating Pawsh UI actions (keystrokes, resizes,
//! new tabs, splits, close pane, detach) into queued `tmux -CC` control-mode commands and
//! emitting native Pawsh tab & split-layout synchronization events.

use crate::tmux_protocol::{TmuxControlParser, TmuxEvent, TmuxPaneId, TmuxSessionId, TmuxWindowId};
use pawsh_core::{LayoutNode, PaneId, SessionId, SplitDirection, TabId};
use std::collections::{HashMap, HashSet, VecDeque};

/// Maximum raw input bytes encoded in a single `send-keys -H` command line.
const MAX_SEND_KEYS_CHUNK_BYTES: usize = 256;

/// Bidirectional mapping between tmux native IDs (`@win`, `%pane`) and Pawsh native IDs
/// (`TabId`, `PaneId`, `SessionId`).
#[derive(Clone, Debug, Default)]
pub struct TmuxPaneMapper {
    win_to_tab: HashMap<TmuxWindowId, TabId>,
    tab_to_win: HashMap<TabId, TmuxWindowId>,
    pane_to_pawsh: HashMap<TmuxPaneId, (PaneId, SessionId)>,
    pawsh_to_pane: HashMap<PaneId, TmuxPaneId>,
}

impl TmuxPaneMapper {
    pub fn ensure_tab(&mut self, win_id: TmuxWindowId) -> (TabId, bool) {
        if let Some(&tab_id) = self.win_to_tab.get(&win_id) {
            (tab_id, false)
        } else {
            let tab_id = TabId::new();
            self.win_to_tab.insert(win_id, tab_id);
            self.tab_to_win.insert(tab_id, win_id);
            (tab_id, true)
        }
    }

    pub fn remove_window(&mut self, win_id: TmuxWindowId) -> Option<TabId> {
        let tab_id = self.win_to_tab.remove(&win_id)?;
        self.tab_to_win.remove(&tab_id);
        Some(tab_id)
    }

    pub fn tab_for_window(&self, win_id: TmuxWindowId) -> Option<TabId> {
        self.win_to_tab.get(&win_id).copied()
    }

    pub fn window_for_tab(&self, tab_id: TabId) -> Option<TmuxWindowId> {
        self.tab_to_win.get(&tab_id).copied()
    }

    pub fn ensure_pane(&mut self, pane_id: TmuxPaneId) -> (PaneId, SessionId) {
        if let Some(&pair) = self.pane_to_pawsh.get(&pane_id) {
            pair
        } else {
            let pair = (PaneId::new(), SessionId::new());
            self.pane_to_pawsh.insert(pane_id, pair);
            self.pawsh_to_pane.insert(pair.0, pane_id);
            pair
        }
    }

    pub fn pawsh_for_pane(&self, pane_id: TmuxPaneId) -> Option<(PaneId, SessionId)> {
        self.pane_to_pawsh.get(&pane_id).copied()
    }

    pub fn tmux_for_pane(&self, pawsh_pane: PaneId) -> Option<TmuxPaneId> {
        self.pawsh_to_pane.get(&pawsh_pane).copied()
    }

    pub fn retain_panes(&mut self, live: &HashSet<TmuxPaneId>) {
        self.pane_to_pawsh.retain(|k, _| live.contains(k));
        self.pawsh_to_pane.retain(|_, v| live.contains(v));
    }

    pub fn pane_count(&self) -> usize {
        self.pane_to_pawsh.len()
    }

    pub fn window_count(&self) -> usize {
        self.win_to_tab.len()
    }
}

/// Per-window state tracked inside [`TmuxControlAdapter`].
#[derive(Clone, Debug)]
pub struct TmuxWindowState {
    pub window_id: TmuxWindowId,
    pub tab_id: TabId,
    pub title: String,
    pub layout: Option<LayoutNode>,
    pub panes: Vec<TmuxPaneId>,
    pub active_pane: Option<TmuxPaneId>,
}

/// High-level native Pawsh UI synchronization events emitted by [`TmuxControlAdapter`].
#[derive(Clone, Debug, PartialEq)]
pub enum NativeMuxSyncEvent {
    SessionChanged {
        tmux_session_id: TmuxSessionId,
        name: String,
    },
    SessionsChanged,
    TabCreated {
        window_id: TmuxWindowId,
        tab_id: TabId,
        title: String,
    },
    TabClosed {
        window_id: TmuxWindowId,
        tab_id: TabId,
    },
    TabRenamed {
        window_id: TmuxWindowId,
        tab_id: TabId,
        title: String,
    },
    LayoutSynced {
        window_id: TmuxWindowId,
        tab_id: TabId,
        layout: LayoutNode,
    },
    ActivePaneChanged {
        window_id: TmuxWindowId,
        tab_id: TabId,
        pane_id: TmuxPaneId,
        pawsh_pane_id: PaneId,
    },
    PaneOutput {
        pane_id: TmuxPaneId,
        pawsh_pane_id: PaneId,
        session_id: SessionId,
        data: Vec<u8>,
    },
    PanePaused {
        pane_id: TmuxPaneId,
    },
    PaneResumed {
        pane_id: TmuxPaneId,
    },
    CommandCompleted {
        command_number: u64,
        ok: bool,
        lines: Vec<String>,
    },
    Detached {
        reason: Option<String>,
    },
}

/// Stateful `tmux -CC` bidirectional adapter:
/// - **Inbound**: parses raw stdout chunks into [`NativeMuxSyncEvent`]s (native tabs, split
///   [`LayoutNode`]s, and per-pane raw byte streams).
/// - **Outbound**: queues safe `tmux` control commands (`send-keys -H`, `refresh-client -C`,
///   `new-window`, `split-window -h/-v`, `kill-pane`, `detach-client`).
#[derive(Default)]
pub struct TmuxControlAdapter {
    parser: TmuxControlParser,
    mapper: TmuxPaneMapper,
    session_id: Option<TmuxSessionId>,
    session_name: String,
    windows: HashMap<TmuxWindowId, TmuxWindowState>,
    active_pane: Option<TmuxPaneId>,
    paused_panes: HashSet<TmuxPaneId>,
    outgoing: VecDeque<String>,
    detached: bool,
}

impl TmuxControlAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn session_id(&self) -> Option<TmuxSessionId> {
        self.session_id
    }

    pub fn session_name(&self) -> &str {
        &self.session_name
    }

    pub fn active_pane(&self) -> Option<TmuxPaneId> {
        self.active_pane
    }

    pub fn is_detached(&self) -> bool {
        self.detached
    }

    pub fn is_pane_paused(&self, pane_id: TmuxPaneId) -> bool {
        self.paused_panes.contains(&pane_id)
    }

    pub fn paused_count(&self) -> usize {
        self.paused_panes.len()
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    pub fn pane_count(&self) -> usize {
        self.mapper.pane_count()
    }

    pub fn window_state(&self, window_id: TmuxWindowId) -> Option<&TmuxWindowState> {
        self.windows.get(&window_id)
    }

    pub fn mapper(&self) -> &TmuxPaneMapper {
        &self.mapper
    }

    /// Feeds raw bytes from `tmux -CC` stdout and returns native Pawsh sync events.
    pub fn feed_bytes(&mut self, chunk: &[u8]) -> Vec<NativeMuxSyncEvent> {
        let raw_events = self.parser.feed(chunk);
        let mut out = Vec::with_capacity(raw_events.len());
        for ev in raw_events {
            out.extend(self.handle_event(ev));
        }
        out
    }

    /// Processes a single parsed [`TmuxEvent`] and updates internal session/window/layout state.
    pub fn handle_event(&mut self, event: TmuxEvent) -> Vec<NativeMuxSyncEvent> {
        match event {
            TmuxEvent::SessionChanged { session_id, name }
            | TmuxEvent::ClientSessionChanged {
                session_id, name, ..
            } => {
                self.session_id = Some(session_id);
                self.session_name.clone_from(&name);
                vec![NativeMuxSyncEvent::SessionChanged {
                    tmux_session_id: session_id,
                    name,
                }]
            }
            TmuxEvent::SessionRenamed { name } => {
                self.session_name.clone_from(&name);
                if let Some(sid) = self.session_id {
                    vec![NativeMuxSyncEvent::SessionChanged {
                        tmux_session_id: sid,
                        name,
                    }]
                } else {
                    Vec::new()
                }
            }
            TmuxEvent::SessionsChanged => vec![NativeMuxSyncEvent::SessionsChanged],
            TmuxEvent::WindowAdd { window_id } => {
                let (tab_id, created) = self.mapper.ensure_tab(window_id);
                let title = format!("tmux:{window_id}");
                self.windows
                    .entry(window_id)
                    .or_insert_with(|| TmuxWindowState {
                        window_id,
                        tab_id,
                        title: title.clone(),
                        layout: None,
                        panes: Vec::new(),
                        active_pane: None,
                    });
                if created {
                    vec![NativeMuxSyncEvent::TabCreated {
                        window_id,
                        tab_id,
                        title,
                    }]
                } else {
                    Vec::new()
                }
            }
            TmuxEvent::WindowClose { window_id } => {
                self.windows.remove(&window_id);
                let live_panes: HashSet<TmuxPaneId> = self
                    .windows
                    .values()
                    .flat_map(|w| w.panes.iter().copied())
                    .collect();
                self.mapper.retain_panes(&live_panes);
                if let Some(tab_id) = self.mapper.remove_window(window_id) {
                    vec![NativeMuxSyncEvent::TabClosed { window_id, tab_id }]
                } else {
                    Vec::new()
                }
            }
            TmuxEvent::WindowRenamed { window_id, name } => {
                let (tab_id, _) = self.mapper.ensure_tab(window_id);
                let entry = self
                    .windows
                    .entry(window_id)
                    .or_insert_with(|| TmuxWindowState {
                        window_id,
                        tab_id,
                        title: name.clone(),
                        layout: None,
                        panes: Vec::new(),
                        active_pane: None,
                    });
                entry.title.clone_from(&name);
                vec![NativeMuxSyncEvent::TabRenamed {
                    window_id,
                    tab_id,
                    title: name,
                }]
            }
            TmuxEvent::LayoutChange {
                window_id,
                parsed_layout,
                ..
            } => {
                let Some(parsed) = parsed_layout else {
                    return Vec::new();
                };
                let (tab_id, created) = self.mapper.ensure_tab(window_id);
                let panes = parsed.pane_ids();
                let layout = parsed.to_pawsh_layout_node(&mut |pid| self.mapper.ensure_pane(pid));
                if self.active_pane.is_none()
                    && let Some(&first_pane) = panes.first()
                {
                    self.active_pane = Some(first_pane);
                }

                let mut events = Vec::new();
                if created {
                    let title = format!("tmux:{window_id}");
                    self.windows.insert(
                        window_id,
                        TmuxWindowState {
                            window_id,
                            tab_id,
                            title: title.clone(),
                            layout: Some(layout.clone()),
                            panes,
                            active_pane: self.active_pane,
                        },
                    );
                    events.push(NativeMuxSyncEvent::TabCreated {
                        window_id,
                        tab_id,
                        title,
                    });
                } else if let Some(win) = self.windows.get_mut(&window_id) {
                    win.layout = Some(layout.clone());
                    win.panes = panes;
                }
                events.push(NativeMuxSyncEvent::LayoutSynced {
                    window_id,
                    tab_id,
                    layout,
                });
                events
            }
            TmuxEvent::WindowPaneChanged { window_id, pane_id } => {
                self.active_pane = Some(pane_id);
                let (tab_id, _) = self.mapper.ensure_tab(window_id);
                let (pawsh_pane_id, _) = self.mapper.ensure_pane(pane_id);
                if let Some(win) = self.windows.get_mut(&window_id) {
                    win.active_pane = Some(pane_id);
                }
                vec![NativeMuxSyncEvent::ActivePaneChanged {
                    window_id,
                    tab_id,
                    pane_id,
                    pawsh_pane_id,
                }]
            }
            TmuxEvent::Output { pane_id, data }
            | TmuxEvent::ExtendedOutput { pane_id, data, .. } => {
                if self.active_pane.is_none() {
                    self.active_pane = Some(pane_id);
                }
                let (pawsh_pane_id, session_id) = self.mapper.ensure_pane(pane_id);
                vec![NativeMuxSyncEvent::PaneOutput {
                    pane_id,
                    pawsh_pane_id,
                    session_id,
                    data,
                }]
            }
            TmuxEvent::Pause { pane_id } => {
                self.paused_panes.insert(pane_id);
                vec![NativeMuxSyncEvent::PanePaused { pane_id }]
            }
            TmuxEvent::Continue { pane_id } => {
                self.paused_panes.remove(&pane_id);
                vec![NativeMuxSyncEvent::PaneResumed { pane_id }]
            }
            TmuxEvent::CommandResponse {
                command_number,
                lines,
                is_error,
                ..
            } => vec![NativeMuxSyncEvent::CommandCompleted {
                command_number,
                ok: !is_error,
                lines,
            }],
            TmuxEvent::Exit { reason } => {
                self.detached = true;
                vec![NativeMuxSyncEvent::Detached { reason }]
            }
            TmuxEvent::UnlinkedWindowAdd { .. }
            | TmuxEvent::UnlinkedWindowClose { .. }
            | TmuxEvent::UnlinkedWindowRenamed { .. }
            | TmuxEvent::UnknownNotification { .. } => Vec::new(),
        }
    }

    // --- Pawsh UI Action -> Queued tmux Control Mode Commands ---

    /// Queues hex-encoded `send-keys -H` commands delivering raw keystroke bytes to `pane_id`.
    pub fn send_keys(&mut self, pane_id: TmuxPaneId, bytes: &[u8]) {
        for cmd in encode_send_keys_hex(pane_id, bytes) {
            self.outgoing.push_back(cmd);
        }
    }

    /// Queues `send-keys -H` targeting the currently active pane (or `%0` fallback).
    pub fn send_keys_active(&mut self, bytes: &[u8]) {
        let pane = self.active_pane.unwrap_or(TmuxPaneId(0));
        self.send_keys(pane, bytes);
    }

    /// Queues `refresh-client -C <cols>x<rows>` when Pawsh resizes the viewport.
    pub fn resize_client(&mut self, cols: u16, rows: u16) {
        let c = cols.max(2);
        let r = rows.max(1);
        self.outgoing
            .push_back(format!("refresh-client -C {c}x{r}"));
    }

    /// Queues `new-window` (optionally named) to create a new tmux window / Pawsh tab.
    pub fn new_window(&mut self, name: Option<&str>) {
        if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
            self.outgoing
                .push_back(format!("new-window -n {}", escape_tmux_arg(n)));
        } else {
            self.outgoing.push_back("new-window".to_string());
        }
    }

    /// Queues `split-window -h` (Horizontal side-by-side) or `split-window -v` (Vertical stacked).
    pub fn split_pane(&mut self, pane_id: TmuxPaneId, direction: SplitDirection) {
        let flag = match direction {
            SplitDirection::Horizontal => "-h",
            SplitDirection::Vertical => "-v",
        };
        self.outgoing
            .push_back(format!("split-window {flag} -t {pane_id}"));
    }

    /// Queues `kill-pane -t %<id>` to close a pane.
    pub fn close_pane(&mut self, pane_id: TmuxPaneId) {
        self.outgoing.push_back(format!("kill-pane -t {pane_id}"));
    }

    /// Queues `kill-window -t @<id>` to close an entire window / tab.
    pub fn close_window(&mut self, window_id: TmuxWindowId) {
        self.outgoing
            .push_back(format!("kill-window -t {window_id}"));
    }

    /// Queues `select-window -t @<id>`.
    pub fn select_window(&mut self, window_id: TmuxWindowId) {
        self.outgoing
            .push_back(format!("select-window -t {window_id}"));
    }

    /// Queues `select-pane -t %<id>`.
    pub fn select_pane(&mut self, pane_id: TmuxPaneId) {
        self.outgoing.push_back(format!("select-pane -t {pane_id}"));
    }

    /// Queues `rename-window -t @<id> -- <escaped>`.
    pub fn rename_window(&mut self, window_id: TmuxWindowId, name: &str) {
        self.outgoing.push_back(format!(
            "rename-window -t {window_id} -- {}",
            escape_tmux_arg(name)
        ));
    }

    /// Queues `detach-client` to detach cleanly while keeping all remote tmux windows alive.
    pub fn detach(&mut self) {
        self.outgoing.push_back("detach-client".to_string());
    }

    /// Queues `list-windows` for initial state hydration.
    pub fn list_windows(&mut self) {
        self.outgoing.push_back(
            "list-windows -F '#{window_id} #{window_layout} #{window_name}'".to_string(),
        );
    }

    /// Drains all queued control commands as individual lines (without trailing `\n`).
    pub fn drain_outgoing_commands(&mut self) -> Vec<String> {
        self.outgoing.drain(..).collect()
    }

    /// Drains all queued control commands joined with `\n` ready to write into `tmux -CC` stdin.
    pub fn take_outgoing_wire_bytes(&mut self) -> Vec<u8> {
        let mut buf = Vec::new();
        while let Some(cmd) = self.outgoing.pop_front() {
            buf.extend_from_slice(cmd.as_bytes());
            buf.push(b'\n');
        }
        buf
    }
}

/// Encodes raw bytes into one or more `send-keys -H -t %<id> <hex>...` tmux commands.
pub fn encode_send_keys_hex(pane_id: TmuxPaneId, bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let mut cmds = Vec::new();
    for chunk in bytes.chunks(MAX_SEND_KEYS_CHUNK_BYTES) {
        let mut cmd = format!("send-keys -H -t {pane_id}");
        for &b in chunk {
            use std::fmt::Write;
            let _ = write!(cmd, " {b:02x}");
        }
        cmds.push(cmd);
    }
    cmds
}

/// Safely single-quotes an argument for tmux command-mode input, preventing injection.
pub fn escape_tmux_arg(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\n' && c != '\r' && c != '\0')
        .collect();
    let escaped = cleaned.replace('\'', "'\\''");
    format!("'{escaped}'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_translates_ui_actions_to_exact_tmux_control_commands() {
        let mut adapter = TmuxControlAdapter::new();
        adapter.send_keys(TmuxPaneId(3), b"ls\r");
        adapter.resize_client(140, 42);
        adapter.new_window(Some("build"));
        adapter.split_pane(TmuxPaneId(3), SplitDirection::Horizontal);
        adapter.split_pane(TmuxPaneId(3), SplitDirection::Vertical);
        adapter.close_pane(TmuxPaneId(4));
        adapter.detach();

        let cmds = adapter.drain_outgoing_commands();
        assert_eq!(
            cmds,
            vec![
                "send-keys -H -t %3 6c 73 0d",
                "refresh-client -C 140x42",
                "new-window -n 'build'",
                "split-window -h -t %3",
                "split-window -v -t %3",
                "kill-pane -t %4",
                "detach-client",
            ]
        );
    }

    #[test]
    fn adapter_syncs_tabs_split_layout_and_pane_output_from_stream() {
        let mut adapter = TmuxControlAdapter::new();
        let events = adapter.feed_bytes(
            concat!(
                "%session-changed $1 dev\n",
                "%window-add @2\n",
                "%window-renamed @2 logs\n",
                "%layout-change @2 bb62,160x40,0,0{80x40,0,0,5,79x40,81,0,6} bb62,160x40,0,0{80x40,0,0,5,79x40,81,0,6} *\n",
                "%output %6 ready\\012\n"
            )
            .as_bytes(),
        );

        assert_eq!(adapter.session_name(), "dev");
        assert_eq!(adapter.window_count(), 1);
        assert_eq!(adapter.pane_count(), 2);

        assert!(events.iter().any(|e| matches!(
            e,
            NativeMuxSyncEvent::LayoutSynced { layout, .. } if layout.pane_count() == 2
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            NativeMuxSyncEvent::PaneOutput {
                pane_id: TmuxPaneId(6),
                data,
                ..
            } if data == b"ready\n"
        )));

        // Verify LayoutNode leaf IDs match PaneOutput IDs 1:1
        let (expected_pane_id, expected_session_id) =
            adapter.mapper().pawsh_for_pane(TmuxPaneId(6)).unwrap();
        let synced_layout = events
            .iter()
            .find_map(|e| match e {
                NativeMuxSyncEvent::LayoutSynced { layout, .. } => Some(layout),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            synced_layout.session_for_pane(expected_pane_id),
            Some(expected_session_id)
        );

        // Verify send_keys chunks payloads larger than 256 bytes across multiple commands
        let big = vec![b'A'; 600];
        let chunked = encode_send_keys_hex(TmuxPaneId(6), &big);
        assert_eq!(chunked.len(), 3);
        assert!(chunked[0].starts_with("send-keys -H -t %6 41"));
    }
}
