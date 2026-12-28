//! Terminal-top bilingual warning banners for SSH sessions:
//! - Persistent visible warning banner when per-host `legacy_compatibility` weak crypto is enabled
//! - Dismissible warning banner for SSH channel request denials (agent forwarding, X11, env vars,
//!   PTY allocation) and OS keychain credential-save failures.

use crate::PLUGIN_ID;
use crate::i18n::SshKey;
use crate::state::SshUiMessage;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    div,
};
use pawsh_core::{I18nSnapshot, SessionId};
use pawsh_plugin_api::PluginActions;
use pawsh_ssh::{SshSessionWarning, SshSessionWarningKind};
use pawsh_ui::components::{Badge, Banner, ControlSize, Tone};
use pawsh_ui::i18n::I18nUiExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, ResolvedTheme, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Renders a visible, high-contrast-safe warning badge (`LEGACY` / `弱加密兼容`) used across
/// the SSH sidebar, tab strip, status bar, and host editor whenever legacy weak crypto is enabled.
pub fn render_legacy_compat_badge(view: &WorkspaceRenderView<'_>) -> AnyElement {
    render_legacy_compat_badge_with_i18n(view.theme.as_ref(), view.i18n.as_ref())
}

/// Renders the legacy weak-crypto badge using owned theme/i18n handles (for `'static` virtual list closures).
pub(crate) fn render_legacy_compat_badge_with_i18n(
    theme: &ResolvedTheme,
    i18n: &I18nSnapshot,
) -> AnyElement {
    let ct = &theme.components;
    Badge::new(I18nUiExt::msg(i18n, SshKey::BadgeLegacy), ct)
        .tone(Tone::Warning)
        .icon(IconName::AlertTriangle)
        .bordered(true)
        .size(ControlSize::Xs)
        .max_width(92.0)
        .into_any_element()
}

/// Renders a persistent terminal-top warning banner docked above an active SSH session running
/// with `legacy_compatibility == true` (weak SHA-1 / DH-group1 / AES-CBC algorithms permitted).
pub fn render_legacy_crypto_banner(
    session_id: SessionId,
    host: &str,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let ct = &view.theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let pad_x = density.row_pad_x;
    let pad_y = density.form_field_gap.clamp(2.0, 6.0);

    let banner = Banner::new(
        ("ssh-legacy-crypto-banner", session_id.as_u64()),
        view.fmt(SshKey::banner_legacy_crypto(host)),
        ct,
    )
    .title(view.msg(SshKey::BadgeLegacy))
    .tone(Tone::Warning)
    .icon(IconName::AlertTriangle)
    .motion(motion);

    div()
        .id(("ssh-legacy-crypto-banner-wrap", session_id.as_u64()))
        .w_full()
        .px(ui_rem(pad_x))
        .py(ui_rem(pad_y))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(banner)
        .into_any_element()
}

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
