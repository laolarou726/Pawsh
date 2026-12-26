//! Dismissible bilingual terminal-top warning banner surfacing SSH channel request denials
//! (agent forwarding, X11, env vars, PTY allocation) and OS keychain credential-save failures.

use crate::PLUGIN_ID;
use crate::i18n::SshKey;
use crate::state::SshUiMessage;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    div,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::PluginActions;
use pawsh_ssh::{SshSessionWarning, SshSessionWarningKind};
use pawsh_ui::components::{Banner, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Formats a single [`SshSessionWarning`] using the active GPUI view's bilingual translation catalog.
pub fn format_warning_for_view(
    warning: &SshSessionWarning,
    view: &WorkspaceRenderView<'_>,
) -> SharedString {
    match &warning.kind {
        SshSessionWarningKind::AgentForwardingDenied => {
            view.fmt(SshKey::warning_agent_forward_denied(&warning.host))
        }
        SshSessionWarningKind::X11ForwardingDenied => {
            view.fmt(SshKey::warning_x11_forward_denied(&warning.host))
        }
        SshSessionWarningKind::EnvVarsRejected { vars } => {
            let joined = vars.join(", ");
            view.fmt(SshKey::warning_env_rejected(&warning.host, &joined))
        }
        SshSessionWarningKind::PtyAllocationDenied => {
            view.fmt(SshKey::warning_pty_denied(&warning.host))
        }
        SshSessionWarningKind::CredentialSaveFailed { backend, detail } => {
            view.fmt(SshKey::warning_cred_save_failed(backend, detail))
        }
        SshSessionWarningKind::RemoteShellIntegrationFailed { detail } => view.fmt(
            SshKey::warning_remote_shell_integ_failed(&warning.host, detail),
        ),
    }
}

/// Renders a compact, dismissible warning banner docked above the active SSH terminal pane.
pub fn render_session_warning_bar(
    session_id: SessionId,
    warnings: &[SshSessionWarning],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if warnings.is_empty() {
        return None;
    }

    let ct = &view.theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let combined = warnings
        .iter()
        .map(|w| format_warning_for_view(w, view).to_string())
        .collect::<Vec<_>>()
        .join(" · ");

    let dismiss_sink = Rc::clone(sink);
    let pad_x = density.row_pad_x;
    let pad_y = density.form_field_gap.clamp(2.0, 6.0);

    let banner = Banner::new(
        ("ssh-session-warning-banner", session_id.as_u64()),
        combined,
        ct,
    )
    .tone(Tone::Warning)
    .icon(IconName::AlertTriangle)
    .motion(motion)
    .dismiss(IconName::Close, move |window, cx| {
        dismiss_sink(
            ACTIONS.message(SshUiMessage::DismissSessionWarnings(session_id)),
            window,
            cx,
        );
    });

    Some(
        div()
            .w_full()
            .px(ui_rem(pad_x))
            .py(ui_rem(pad_y))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(banner)
            .into_any_element(),
    )
}
