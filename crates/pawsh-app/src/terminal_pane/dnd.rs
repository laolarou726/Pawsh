//! External OS file drag-and-drop hover tracking, drop routing (local shell quoting vs
//! remote SCP/SFTP upload action), and cross-platform path quoting for [`TerminalPaneView`].

use super::TerminalPaneView;
use gpui_kit::{Context, ExternalPaths, Window};
use pawsh_core::TerminalInputEvent;
use pawsh_plugin_api::HostAction;
use std::path::Path;
use std::time::Duration;

/// Quotes a local filesystem path safely for pasting into a local terminal shell.
pub fn shell_quote_local_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return String::new();
    }
    #[cfg(target_os = "windows")]
    {
        if raw.chars().any(|c| {
            c.is_whitespace() || matches!(c, '&' | '|' | '(' | ')' | '^' | ';' | '\'' | '"')
        }) {
            format!("\"{}\"", raw.replace('"', "\\\""))
        } else {
            raw.into_owned()
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if raw.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+' | b'@' | b':' | b'~')
        }) {
            raw.into_owned()
        } else {
            format!("'{}'", raw.replace('\'', "'\\''"))
        }
    }
}

impl TerminalPaneView {
    pub(super) fn on_external_paths_hover(
        &mut self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_hovering = self.is_file_drag_over;
        self.is_file_drag_over = true;

        // Keep `is_file_drag_over` steady while the user holds files stationary over this pane
        // (`cx.has_active_drag()` + cursor inside pane bounds), clearing promptly once the drag
        // leaves the pane or finishes without dropping.
        if !was_hovering || self.drag_clear_task.is_none() {
            let pane_id = self.pane_id;
            let session_id = self.session_id;
            let on_hover = self.on_file_hover.clone();
            let window_handle = window.window_handle();
            self.drag_clear_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let mut keep_watching = false;
                    let ok = window_handle
                        .update(cx, |_, window, cx| {
                            let _ = this.update(cx, |pane, cx| {
                                if !pane.is_file_drag_over {
                                    return;
                                }
                                let still_dragging = cx.has_active_drag();
                                let cursor_inside =
                                    pane.bounds_cell.get().contains(&window.mouse_position());
                                if still_dragging && cursor_inside {
                                    keep_watching = true;
                                } else {
                                    pane.is_file_drag_over = false;
                                    pane.drag_clear_task = None;
                                    if let Some(cb) = &on_hover {
                                        cb(pane_id, session_id, false, 0, window, cx);
                                    }
                                    cx.notify();
                                }
                            });
                        })
                        .is_ok();
                    if !ok || !keep_watching {
                        break;
                    }
                }
            }));
        }

        if !was_hovering {
            if let Some(cb) = &self.on_file_hover {
                cb(self.pane_id, self.session_id, true, count, window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn on_external_paths_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_clear_task = None;
        let was_hovering = self.is_file_drag_over;
        self.is_file_drag_over = false;
        if was_hovering && let Some(cb) = &self.on_file_hover {
            cb(self.pane_id, self.session_id, false, 0, window, cx);
        }

        let dropped: Vec<_> = paths.paths().to_vec();
        if dropped.is_empty() {
            cx.notify();
            return;
        }

        if self.is_local {
            let escaped = dropped
                .iter()
                .map(|p| shell_quote_local_path(p))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !escaped.is_empty() {
                self.send_input(&TerminalInputEvent::Paste(escaped), cx);
            }
        } else {
            (self.action_sink)(
                HostAction::ExternalFilesDropped {
                    pane_id: self.pane_id,
                    session_id: self.session_id,
                    paths: dropped,
                },
                window,
                cx,
            );
        }
        cx.notify();
    }
}
