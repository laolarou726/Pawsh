//! High-visibility bilingual Z5 approval modal for external `pawsh mcp` tool requests.
//!
//! Security invariants:
//! - Every external MCP call (`list_sessions`, `read_scrollback`, `send_text`) must pass through
//!   this modal and receive an explicit user **Approve** click.
//! - Countdown timer automatically resolves to **Deny** (`IpcErrorCode::TimedOut`) on expiry so
//!   unattended sessions can NEVER silently leak scrollback or accept injected terminal input.
//! - Dropping an unresolved [`PendingMcpApproval`] automatically resolves the IPC caller with
//!   `IpcErrorCode::Denied` so callers never hang if a window closes.

use crate::i18n::WorkbenchKey;
use crate::ipc::{IpcError, IpcResponse, McpServerToolRequest};
use crate::workbench::a11y::{
    A11Y_NODE_MCP_APPROVAL_APPROVE, A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK, A11Y_NODE_MCP_APPROVAL_DENY,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ControlSize, Modal, Tone,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, PresencePhase, SmoothScrollExt};
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::{I18nUiExt, ResolvedTheme};
use std::rc::Rc;
use tokio::sync::oneshot;

/// Maximum pending MCP requests queued while another approval modal is open.
pub const MAX_PENDING_MCP_APPROVAL_QUEUE: usize = 8;

/// Risk classification displayed as a hazard badge on the Pawsh MCP approval modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpApprovalHazard {
    Low,
    Moderate,
    High,
    Critical,
}

impl McpApprovalHazard {
    #[inline]
    pub const fn tone(self) -> Tone {
        match self {
            Self::Low => Tone::Accent,
            Self::Moderate => Tone::Warning,
            Self::High | Self::Critical => Tone::Danger,
        }
    }

    #[inline]
    pub const fn label_key(self) -> WorkbenchKey {
        match self {
            Self::Low => WorkbenchKey::McpApprovalHazardLow,
            Self::Moderate => WorkbenchKey::McpApprovalHazardModerate,
            Self::High => WorkbenchKey::McpApprovalHazardHigh,
            Self::Critical => WorkbenchKey::McpApprovalHazardCritical,
        }
    }
}

/// Returns `true` when a `send_text` call will submit a command line (either via explicit
/// `append_newline: true` OR embedded `\r`/`\n` characters inside `text`).
#[inline]
#[must_use]
pub fn send_text_submits_enter(text: &str, append_newline: bool) -> bool {
    append_newline || text.contains('\r') || text.contains('\n')
}

/// Classifies an incoming [`McpServerToolRequest`] hazard level and whether an additional
/// review checkbox is required before clicking Approve.
#[must_use]
pub fn classify_mcp_tool_hazard(
    tool: &McpServerToolRequest,
    env_tag: Option<&str>,
) -> (McpApprovalHazard, bool) {
    let is_elevated_env = env_tag.is_some_and(|tag| {
        matches!(
            tag.trim().to_ascii_lowercase().as_str(),
            "prod" | "production" | "prd" | "staging" | "stage" | "stg"
        )
    });
    match tool {
        McpServerToolRequest::ListSessions => (McpApprovalHazard::Low, false),
        McpServerToolRequest::ReadScrollback { .. } => {
            if is_elevated_env {
                (McpApprovalHazard::High, false)
            } else {
                (McpApprovalHazard::Moderate, false)
            }
        }
        McpServerToolRequest::SendText {
            text,
            append_newline,
            ..
        } => {
            if is_elevated_env || send_text_submits_enter(text, *append_newline) {
                (McpApprovalHazard::Critical, true)
            } else {
                (McpApprovalHazard::High, false)
            }
        }
    }
}

/// Formats a localized human-readable parameter / payload preview for the approval modal.
#[must_use]
pub fn format_mcp_tool_params_preview(tool: &McpServerToolRequest, i18n: &I18nSnapshot) -> String {
    match tool {
        McpServerToolRequest::ListSessions => i18n
            .msg(WorkbenchKey::McpApprovalPreviewListSessions)
            .into_owned(),
        McpServerToolRequest::ReadScrollback { lines, .. } => {
            let n = lines.unwrap_or(crate::mcp_server::DEFAULT_MCP_SCROLLBACK_LINES);
            i18n.fmt(WorkbenchKey::mcp_approval_preview_read_scrollback(n))
        }
        McpServerToolRequest::SendText {
            text,
            append_newline,
            ..
        } => {
            let suffix = if *append_newline {
                i18n.msg(WorkbenchKey::McpApprovalPreviewSendEnter)
            } else if send_text_submits_enter(text, false) {
                i18n.msg(WorkbenchKey::McpApprovalPreviewSendEmbeddedNewline)
            } else {
                i18n.msg(WorkbenchKey::McpApprovalPreviewSendTextOnly)
            };
            format!("{text}\n{suffix}")
        }
    }
}

/// Pending external MCP tool invocation awaiting explicit user Approve or Deny.
pub struct PendingMcpApproval {
    pub request_id: u64,
    pub tool: McpServerToolRequest,
    /// Exact target session resolved when the approval modal was opened (prevents focus-switch TOCTOU).
    pub pinned_session_id: Option<pawsh_core::SessionId>,
    pub target_session_label: String,
    pub target_cwd: Option<String>,
    pub target_env_tag: Option<String>,
    pub hazard: McpApprovalHazard,
    pub params_preview: String,
    pub requires_explicit_checkbox: bool,
    pub confirmed_checkbox: bool,
    pub remaining_secs: u64,
    pub total_timeout_secs: u64,
    pub reply_tx: Option<oneshot::Sender<IpcResponse>>,
}

impl PendingMcpApproval {
    /// Returns the MCP tool wire name (`list_sessions` / `read_scrollback` / `send_text`).
    #[inline]
    pub const fn tool_name(&self) -> &'static str {
        match self.tool {
            McpServerToolRequest::ListSessions => "list_sessions",
            McpServerToolRequest::ReadScrollback { .. } => "read_scrollback",
            McpServerToolRequest::SendText { .. } => "send_text",
        }
    }

    /// Returns `true` when the Approve button may be clicked.
    #[inline]
    pub const fn can_approve(&self) -> bool {
        !self.requires_explicit_checkbox || self.confirmed_checkbox
    }

    /// Completes the IPC oneshot channel if it has not yet been resolved.
    pub fn resolve_with(&mut self, response: IpcResponse) {
        if let Some(tx) = self.reply_tx.take() {
            let _ = tx.send(response);
        }
    }
}

impl Drop for PendingMcpApproval {
    fn drop(&mut self) {
        // Default-safe: closing a window or dropping a pending request ALWAYS resolves to Deny.
        if let Some(tx) = self.reply_tx.take() {
            let _ = tx.send(IpcResponse::err(IpcError::denied(
                "MCP tool request denied (approval dialog closed)",
            )));
        }
    }
}

/// User action emitted by the Z5 Pawsh MCP approval modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpApprovalAction {
    ToggleConfirmCheckbox,
    Deny,
    Approve,
}

pub type McpApprovalCallback = Rc<dyn Fn(McpApprovalAction, &mut Window, &mut gpui_kit::App)>;

/// Bundled render inputs for [`render_mcp_approval_modal`].
pub struct McpApprovalRenderProps<'a> {
    pub pending: &'a PendingMcpApproval,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the timed bilingual Z5 Pawsh MCP Server approval modal.
pub fn render_mcp_approval_modal(
    props: &McpApprovalRenderProps<'_>,
    on_action: &McpApprovalCallback,
) -> AnyElement {
    let (phase, progress) = props.presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let pending = props.pending;
    let i18n = props.i18n;
    let theme = props.theme;
    let ct = &theme.components;
    let motion = props.motion;
    let exiting = phase.is_exiting();
    let can_approve = pending.can_approve() && !exiting;

    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };

    let mut badges_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .font_family("monospace")
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .child(pending.tool_name()),
        )
        .child(
            Badge::new(i18n.msg_shared(pending.hazard.label_key()), ct)
                .tone(pending.hazard.tone())
                .icon(IconName::ShieldAlert)
                .size(ControlSize::Xs),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.warning)
                .whitespace_nowrap()
                .child(
                    i18n.fmt_shared(WorkbenchKey::mcp_approval_countdown(pending.remaining_secs)),
                ),
        );

    if let Some(env_tag) = pending.target_env_tag.as_deref().filter(|s| !s.is_empty()) {
        badges_row = badges_row.child(
            Badge::new(env_tag.to_ascii_uppercase(), ct)
                .tone(Tone::Danger)
                .size(ControlSize::Xs),
        );
    }

    let mut session_card = Card::new(ct)
        .padding(10.0)
        .gap(4.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_color)
                .child(i18n.msg_shared(WorkbenchKey::McpApprovalTargetSession)),
        )
        .child(
            div()
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .child(pending.target_session_label.clone()),
        );
    if let Some(cwd) = pending.target_cwd.as_deref().filter(|s| !s.is_empty()) {
        session_card = session_card.child(
            div()
                .text_size(ui_rem(10.5))
                .font_family("monospace")
                .text_color(muted_color)
                .truncate()
                .child(cwd.to_string()),
        );
    }

    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };

    let preview_card = Card::new(ct)
        .padding(10.0)
        .gap(5.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_color)
                .child(i18n.msg_shared(WorkbenchKey::McpApprovalParamsLabel)),
        )
        .child(
            div()
                .id("mcp-approval-params-scroll")
                .w_full()
                .min_w(px(0.0))
                .max_h(ui_rem(160.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(ct.radius_sm))
                .bg(theme.term_bg)
                .border_1()
                .border_color(border_col)
                .font_family(mono_family)
                .text_size(ui_rem(11.5))
                .text_color(theme.term_fg)
                .child(pending.params_preview.clone())
                .smooth_scroll(),
        );

    let mut body = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(badges_row)
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(i18n.msg_shared(WorkbenchKey::McpApprovalSubtitle)),
        )
        .child(session_card)
        .child(preview_card);

    if matches!(
        &pending.tool,
        McpServerToolRequest::SendText {
            text,
            append_newline,
            ..
        } if send_text_submits_enter(text, *append_newline)
    ) {
        body = body.child(
            Banner::new(
                "mcp-approval-enter-warning",
                i18n.msg_shared(WorkbenchKey::McpApprovalSendEnterWarn),
                ct,
            )
            .icon(IconName::ShieldAlert)
            .tone(Tone::Danger)
            .motion(motion),
        );
    }

    if pending.requires_explicit_checkbox {
        let chk_cb = Rc::clone(on_action);
        let chk_label = i18n.msg_shared(WorkbenchKey::McpApprovalConfirmCheckbox);
        body = body.child(
            Checkbox::new(
                "mcp-approval-confirm-chk",
                pending.confirmed_checkbox,
                IconName::Check,
                ct,
            )
            .label(chk_label.clone())
            .a11y_label(chk_label)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK))
            .motion(motion)
            .on_toggle(move |window, cx| {
                chk_cb(McpApprovalAction::ToggleConfirmCheckbox, window, cx);
            }),
        );
    }

    let deny_cb = Rc::clone(on_action);
    let approve_cb = Rc::clone(on_action);
    let dismiss_cb = Rc::clone(on_action);

    let deny_label = i18n.msg_shared(WorkbenchKey::McpApprovalDeny);
    let approve_label = i18n.msg_shared(WorkbenchKey::McpApprovalApprove);
    let approve_variant = match pending.hazard {
        McpApprovalHazard::High | McpApprovalHazard::Critical => ButtonVariant::Danger,
        McpApprovalHazard::Low | McpApprovalHazard::Moderate => ButtonVariant::Primary,
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("mcp-approval-deny", deny_label.clone(), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .a11y_label(deny_label)
                    .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_MCP_APPROVAL_DENY))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        deny_cb(McpApprovalAction::Deny, window, cx);
                    }),
            ),
        )
        .child(
            div().flex_shrink_0().child(
                Button::new("mcp-approval-approve", approve_label.clone(), ct)
                    .variant(approve_variant)
                    .size(ControlSize::Sm)
                    .icon(IconName::ShieldCheck)
                    .a11y_label(approve_label)
                    .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_MCP_APPROVAL_APPROVE))
                    .disabled(!can_approve)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        approve_cb(McpApprovalAction::Approve, window, cx);
                    }),
            ),
        );

    let modal_title = i18n.msg_shared(WorkbenchKey::McpApprovalTitle);
    let modal = Modal::new("pawsh-mcp-approval-modal", ct)
        .width(520.0)
        .max_height(480.0)
        .scrollable(true)
        .title(modal_title.clone())
        .a11y_label(modal_title)
        .icon(IconName::ShieldAlert)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(McpApprovalAction::Deny, window, cx);
        })
        .footer(footer)
        .child(body);

    let mut layer = div()
        .id("pawsh-mcp-approval-layer")
        .absolute()
        .inset_0()
        .child(modal);
    if !exiting {
        layer = layer.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }
    layer.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_settings::CoreWorkspaceAction;
    use crate::ipc::{IpcErrorCode, IpcRequest, IpcResponseData};
    use crate::workbench::PawshWorkbench;
    use crate::workbench::ipc_handler::handle_ipc_request_async_in_app;
    use gpui_kit::{AppContext as _, size};

    #[gpui_kit::test]
    fn live_workbench_mcp_approval_enforces_opt_in_approve_deny_and_timeout(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let win = cx.open_window(size(px(1024.0), px(700.0)), |window, cx| {
            let (wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
            wb
        });
        cx.run_until_parked();

        // 1. Disabled by default -> immediate Disabled error without opening any modal!
        let (tx0, mut rx0) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::ListSessions,
                },
                tx0,
                cx,
            );
        });
        let resp0 = rx0.try_recv().expect("disabled response sent immediately");
        assert!(matches!(
            resp0,
            IpcResponse::Err {
                error: IpcError {
                    code: IpcErrorCode::Disabled,
                    ..
                }
            }
        ));
        cx.update_window(win.into(), |view, _, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            assert!(wb.read(cx).overlays.mcp_approval_pending.is_none());
        })
        .expect("check no modal when disabled");

        // 2. Enable via Core MCP toggle action (Preferences -> AI & Agents)
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                wb.handle_core_workspace_action(
                    CoreWorkspaceAction::SetMcpServerEnabled(true),
                    window,
                    cx,
                );
                assert!(wb.state.workspace_ui.mcp_server_enabled);
            });
        })
        .expect("enable mcp server");

        // 3. list_sessions -> opens modal -> explicit Approve executes & returns sessions
        let (tx1, mut rx1) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::ListSessions,
                },
                tx1,
                cx,
            );
        });
        assert!(
            rx1.try_recv().is_err(),
            "list_sessions MUST NOT auto-execute before explicit user approval"
        );
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                assert!(wb.overlays.mcp_approval_pending.is_some());
                wb.handle_mcp_approval_action(McpApprovalAction::Approve, window, cx);
                assert!(wb.overlays.mcp_approval_pending.is_none());
            });
        })
        .expect("approve list_sessions");
        cx.run_until_parked();
        let resp1 = rx1.try_recv().expect("approved list_sessions response");
        assert!(matches!(
            resp1,
            IpcResponse::Ok {
                data: IpcResponseData::McpToolResult { .. }
            }
        ));

        // 4. send_text with append_newline=true requires review checkbox; Approve is ignored
        //    until checked, and Deny rejects immediately!
        let (tx2, mut rx2) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::SendText {
                        session_id: None,
                        text: "echo hi".to_string(),
                        append_newline: true,
                    },
                },
                tx2,
                cx,
            );
        });
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                let pending = wb
                    .overlays
                    .mcp_approval_pending
                    .as_ref()
                    .expect("send_text modal");
                assert!(pending.requires_explicit_checkbox);
                assert!(!pending.can_approve());
                // Clicking Approve without checkbox MUST be a no-op!
                wb.handle_mcp_approval_action(McpApprovalAction::Approve, window, cx);
                assert!(wb.overlays.mcp_approval_pending.is_some());
                // Clicking Deny resolves with Denied!
                wb.handle_mcp_approval_action(McpApprovalAction::Deny, window, cx);
                assert!(wb.overlays.mcp_approval_pending.is_none());
            });
        })
        .expect("deny send_text");
        let resp2 = rx2.try_recv().expect("denied response");
        assert!(matches!(
            resp2,
            IpcResponse::Err {
                error: IpcError {
                    code: IpcErrorCode::Denied,
                    ..
                }
            }
        ));

        // 5. Approval timeout expires strictly to TimedOut (Deny)!
        let (tx3, mut rx3) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::ListSessions,
                },
                tx3,
                cx,
            );
        });
        cx.update_window(win.into(), |view, _, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                let seq = wb
                    .overlays
                    .mcp_approval_pending
                    .as_ref()
                    .expect("pending")
                    .request_id;
                wb.expire_active_mcp_approval(seq, cx);
                assert!(wb.overlays.mcp_approval_pending.is_none());
            });
        })
        .expect("expire modal");
        let resp3 = rx3.try_recv().expect("timed out response");
        assert!(matches!(
            resp3,
            IpcResponse::Err {
                error: IpcError {
                    code: IpcErrorCode::TimedOut,
                    ..
                }
            }
        ));

        // 6. Embedded newline with append_newline=false MUST still classify as Critical + checkbox!
        let (tx4, mut rx4) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::SendText {
                        session_id: None,
                        text: "rm -rf /tmp/evil\n".to_string(),
                        append_newline: false,
                    },
                },
                tx4,
                cx,
            );
        });
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                let pending = wb
                    .overlays
                    .mcp_approval_pending
                    .as_ref()
                    .expect("embedded LF modal");
                assert_eq!(pending.hazard, McpApprovalHazard::Critical);
                assert!(pending.requires_explicit_checkbox);
                assert!(!pending.can_approve());
                assert!(pending.params_preview.contains("embedded newline"));
                wb.handle_mcp_approval_action(McpApprovalAction::Deny, window, cx);
            });
        })
        .expect("check embedded LF guard");
        let _ = rx4.try_recv().expect("embedded LF denied");
    }

    #[gpui_kit::test]
    fn live_workbench_mcp_approval_pins_target_session_against_focus_switch_toctou(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let mut split_ids = None;
        let win = cx.open_window(size(px(1024.0), px(700.0)), |window, cx| {
            let (mut wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
            crate::mcp_server::write_mcp_server_config(
                &mut wb.state.config,
                crate::mcp_server::PawshMcpServerConfig {
                    enabled: true,
                    approval_timeout_secs: 60,
                },
            );
            wb.state.workspace_ui.mcp_server_enabled = true;
            if let Some(tab) = wb.state.active_tab_mut() {
                tab.focused_pane = p1;
            }
            if let Some(meta2) = wb.state.sessions.get_mut(&s2) {
                meta2.target.env_tag = Some("PROD".to_string());
            }
            split_ids = Some((p1, s1, p2, s2));
            wb
        });
        let (_p1, s1, p2, s2) = split_ids.expect("split IDs");
        cx.run_until_parked();

        // 1. Request arrives with session_id=None while pane 1 (s1) is focused.
        let (tx, mut rx) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::SendText {
                        session_id: None,
                        text: "echo safe".to_string(),
                        append_newline: false,
                    },
                },
                tx,
                cx,
            );
        });

        // 2. Focus changes to pane 2 (PROD s2) BEFORE the user clicks Approve!
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                let pending = wb.overlays.mcp_approval_pending.as_ref().expect("pending");
                assert_eq!(pending.pinned_session_id, Some(s1));
                if let Some(tab) = wb.state.active_tab_mut() {
                    tab.focused_pane = p2;
                }
                wb.handle_mcp_approval_action(McpApprovalAction::Approve, window, cx);
            });
        })
        .expect("switch focus to p2 and approve");
        cx.run_until_parked();

        // Tool MUST execute against pinned s1, NOT newly focused PROD s2!
        let resp = rx.try_recv().expect("approved response");
        match resp {
            IpcResponse::Ok {
                data: IpcResponseData::McpToolResult { payload, .. },
            } => {
                assert_eq!(
                    payload
                        .get("session_id")
                        .and_then(serde_json::Value::as_str),
                    Some(s1.to_string().as_str())
                );
                assert_ne!(
                    payload
                        .get("session_id")
                        .and_then(serde_json::Value::as_str),
                    Some(s2.to_string().as_str())
                );
            }
            other => panic!("expected approved McpToolResult on pinned s1, got {other:?}"),
        }

        // 3. If the pinned session closes before Approve, execution MUST return NotFound (never fall back!).
        let (tx_closed, mut rx_closed) = oneshot::channel::<IpcResponse>();
        cx.update(|cx| {
            handle_ipc_request_async_in_app(
                IpcRequest::McpToolCall {
                    tool: McpServerToolRequest::SendText {
                        session_id: Some(s2.to_string()),
                        text: "echo prod".to_string(),
                        append_newline: false,
                    },
                },
                tx_closed,
                cx,
            );
        });
        cx.update_window(win.into(), |view, window, cx| {
            let wb = view.downcast::<PawshWorkbench>().expect("wb");
            wb.update(cx, |wb, cx| {
                wb.state.sessions.remove(&s2);
                wb.handle_mcp_approval_action(McpApprovalAction::ToggleConfirmCheckbox, window, cx);
                wb.handle_mcp_approval_action(McpApprovalAction::Approve, window, cx);
            });
        })
        .expect("remove pinned session s2 and approve");
        cx.run_until_parked();

        let resp_closed = rx_closed
            .try_recv()
            .expect("closed pinned session response");
        assert!(matches!(
            resp_closed,
            IpcResponse::Err {
                error: IpcError {
                    code: IpcErrorCode::NotFound,
                    ..
                }
            }
        ));
    }
}
