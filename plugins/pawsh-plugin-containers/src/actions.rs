//! Container and Kubernetes pod lifecycle management (`start`, `stop`, `restart`, `rm`,
//! `kubectl delete pod`), off-UI-thread async execution with bounded timeouts, structured
//! user-facing feedback banners, and the fail-safe Remove Confirmation modal.

use crate::OVERLAY_REMOVE_CONFIRM;
use crate::argv::{
    ContainerCommandSpec, remote_binary_name, shell_quote_posix, validate_identifier,
};
use crate::discovery::detect_binary_on_path;
use crate::i18n::{ContainersKey, localize, localize_fmt};
use crate::model::{
    ContainerInfo, ContainerRuntime, ContainerState, ContainersPluginConfig, DiscoverySource,
    KubePodInfo,
};
use crate::ui_plugin::{ACTIONS, ContainersUiMsg};
use gpui_kit::{AnyElement, FontWeight, IntoElement, Keystroke, ParentElement, Styled, div};
use pawsh_core::CoreKey;
use pawsh_plugin_api::RemoteCommandRunner;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Modal, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;
use std::time::Duration;

/// Bounded timeout for local container / Kubernetes lifecycle operations.
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(30);

/// Bounded timeout for remote SSH container / Kubernetes lifecycle operations.
pub const REMOTE_ACTION_TIMEOUT: Duration = Duration::from_secs(30);

const MARKER_ACTION_OK: &str = "===PAWSH_CTR_ACT_OK===";
const MARKER_ACTION_ERR_PREFIX: &str = "===PAWSH_CTR_ACT_ERR===";

/// Footer button index for Cancel (fail-safe default).
pub const REMOVE_BTN_CANCEL: usize = 0;
/// Footer button index for destructive Remove / Delete.
pub const REMOVE_BTN_CONFIRM: usize = 1;
const REMOVE_BTN_COUNT: usize = 2;

/// Unified target descriptor for lifecycle actions, inspect, stats, and port forwarding.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ManagedTarget {
    Oci {
        runtime: ContainerRuntime,
        id: String,
        name: String,
        state: ContainerState,
    },
    KubePod {
        context: Option<String>,
        namespace: String,
        pod: String,
    },
}

impl ManagedTarget {
    pub fn from_container(c: &ContainerInfo) -> Self {
        Self::Oci {
            runtime: c.runtime,
            id: if c.id.trim().is_empty() {
                c.name.clone()
            } else {
                c.id.clone()
            },
            name: c.display_name().to_string(),
            state: c.state,
        }
    }

    pub fn from_pod(p: &KubePodInfo) -> Self {
        Self::KubePod {
            context: (!p.context.trim().is_empty()).then(|| p.context.clone()),
            namespace: if p.namespace.trim().is_empty() {
                "default".to_string()
            } else {
                p.namespace.clone()
            },
            pod: p.pod.clone(),
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Oci { name, id, .. } => {
                if name.trim().is_empty() {
                    id
                } else {
                    name
                }
            }
            Self::KubePod { pod, .. } => pod,
        }
    }

    pub const fn runtime_label(&self) -> &'static str {
        match self {
            Self::Oci { runtime, .. } => runtime.display_name(),
            Self::KubePod { .. } => "Kubernetes",
        }
    }

    pub const fn is_kube_pod(&self) -> bool {
        matches!(self, Self::KubePod { .. })
    }

    pub const fn is_running(&self) -> bool {
        matches!(self, Self::Oci { state, .. } if state.is_running())
    }

    /// Stable key identifying this target for in-flight action de-duplication.
    pub fn unique_key(&self, source: &DiscoverySource) -> String {
        let host = source
            .remote_session_id()
            .map_or_else(|| "local".to_string(), |sid| sid.to_string());
        match self {
            Self::Oci { runtime, id, .. } => format!("{host}:{}:{id}", runtime.scheme()),
            Self::KubePod {
                context,
                namespace,
                pod,
            } => format!(
                "{host}:k8s:{}:{namespace}:{pod}",
                context.as_deref().unwrap_or("")
            ),
        }
    }
}

/// Supported container / pod lifecycle operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Remove { force: bool },
}

impl ContainerAction {
    #[inline]
    pub const fn is_destructive(self) -> bool {
        matches!(self, Self::Remove { .. })
    }

    #[inline]
    pub const fn verb_label(self, is_kube_pod: bool) -> &'static str {
        match (self, is_kube_pod) {
            (Self::Start, _) => "Start",
            (Self::Stop, _) => "Stop",
            (Self::Restart, _) => "Restart",
            (Self::Remove { .. }, true) => "Delete pod",
            (Self::Remove { .. }, false) => "Remove",
        }
    }

    #[inline]
    pub const fn action_key(self, is_kube_pod: bool) -> ContainersKey {
        match (self, is_kube_pod) {
            (Self::Start, _) => ContainersKey::ActionStart,
            (Self::Stop, _) => ContainersKey::ActionStop,
            (Self::Restart, _) => ContainersKey::ActionRestart,
            (Self::Remove { .. }, true) => ContainersKey::ActionDeletePod,
            (Self::Remove { .. }, false) => ContainersKey::ActionRemove,
        }
    }
}

/// Semantic tone for sidebar action feedback banners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackTone {
    Success,
    Error,
    Info,
}

impl FeedbackTone {
    #[inline]
    pub const fn into_ui_tone(self) -> Tone {
        match self {
            Self::Success => Tone::Success,
            Self::Error => Tone::Danger,
            Self::Info => Tone::Accent,
        }
    }
}

/// Structured user-facing feedback surfaced in the Containers sidebar banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionFeedback {
    pub tone: FeedbackTone,
    pub message: String,
}

impl ActionFeedback {
    pub fn success(message: impl Into<String>) -> Self {
        Self {
            tone: FeedbackTone::Success,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            tone: FeedbackTone::Error,
            message: message.into(),
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            tone: FeedbackTone::Info,
            message: message.into(),
        }
    }
}

/// Structured outcome of an executed lifecycle action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionResult {
    pub action: ContainerAction,
    pub target: ManagedTarget,
    pub source: DiscoverySource,
    pub ok: bool,
    pub message: String,
}

impl ActionResult {
    pub fn into_feedback(self) -> ActionFeedback {
        if self.ok {
            ActionFeedback::success(self.message)
        } else {
            ActionFeedback::error(self.message)
        }
    }
}

/// Builds a validated, injection-free direct-argv command for a container or pod lifecycle action.
pub fn build_lifecycle_command(
    target: &ManagedTarget,
    action: ContainerAction,
    config: &ContainersPluginConfig,
) -> Result<ContainerCommandSpec, String> {
    match target {
        ManagedTarget::Oci {
            runtime, id, name, ..
        } => {
            let program = config.binary_for_runtime(*runtime).to_string();
            if program.is_empty() {
                return Err(format!("{} binary path is empty", runtime.display_name()));
            }
            let raw_id = if id.trim().is_empty() {
                name.as_str()
            } else {
                id.as_str()
            };
            let valid_id = validate_identifier("container", raw_id).map_err(|e| e.to_string())?;
            let args = match action {
                ContainerAction::Start => vec!["start".to_string(), valid_id],
                ContainerAction::Stop => vec!["stop".to_string(), valid_id],
                ContainerAction::Restart => vec!["restart".to_string(), valid_id],
                ContainerAction::Remove { force: false } => vec!["rm".to_string(), valid_id],
                ContainerAction::Remove { force: true } => {
                    vec!["rm".to_string(), "-f".to_string(), valid_id]
                }
            };
            let display_command = format!("{program} {}", args.join(" "));
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
        ManagedTarget::KubePod {
            context,
            namespace,
            pod,
        } => {
            let ContainerAction::Remove { force } = action else {
                let action_label = localize(action.action_key(true));
                return Err(localize_fmt(ContainersKey::err_pod_lifecycle_unsupported(
                    action_label.as_str(),
                )));
            };
            let program = config.kubectl_binary.trim().to_string();
            if program.is_empty() {
                return Err("kubectl binary path is empty".to_string());
            }
            let valid_ns =
                validate_identifier("namespace", namespace).map_err(|e| e.to_string())?;
            let valid_pod = validate_identifier("pod", pod).map_err(|e| e.to_string())?;
            let mut args = Vec::new();
            if let Some(ctx) = context.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let valid_ctx = validate_identifier("context", ctx).map_err(|e| e.to_string())?;
                args.push("--context".to_string());
                args.push(valid_ctx);
            }
            args.push("-n".to_string());
            args.push(valid_ns);
            args.push("delete".to_string());
            args.push("pod".to_string());
            args.push(valid_pod);
            if force {
                args.push("--grace-period=0".to_string());
                args.push("--force".to_string());
            }
            let display_command = format!("{program} {}", args.join(" "));
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
    }
}

/// Builds a validated, single-line POSIX remote shell command for SSH `exec` execution.
///
/// Executes the mutating lifecycle command strictly **once** using positional `"$@"` arguments
/// (zero interpolation) and emits structured `OK` / `ERR` sentinel lines preserving stderr.
pub fn build_remote_lifecycle_command(
    target: &ManagedTarget,
    action: ContainerAction,
    config: &ContainersPluginConfig,
) -> Result<String, String> {
    let mut remote_cfg = config.clone();
    remote_cfg.docker_binary = remote_binary_name(&config.docker_binary, "docker");
    remote_cfg.podman_binary = remote_binary_name(&config.podman_binary, "podman");
    remote_cfg.nerdctl_binary = remote_binary_name(&config.nerdctl_binary, "nerdctl");
    remote_cfg.kubectl_binary = remote_binary_name(&config.kubectl_binary, "kubectl");

    let spec = build_lifecycle_command(target, action, &remote_cfg)?;
    let mut quoted = Vec::with_capacity(spec.args.len() + 1);
    quoted.push(shell_quote_posix(&spec.program));
    for arg in &spec.args {
        quoted.push(shell_quote_posix(arg));
    }

    Ok(format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
if out=$(\"$@\" 2>&1); then \
printf \"{MARKER_ACTION_OK}\\n%s\\n\" \"$out\"; \
else \
rc=$?; printf \"{MARKER_ACTION_ERR_PREFIX}%d\\n%s\\n\" \"$rc\" \"$out\"; \
fi' _ {}",
        quoted.join(" ")
    ))
}

/// Parses structured output emitted by [`build_remote_lifecycle_command`].
pub fn parse_remote_action_output(raw: &str) -> Result<String, String> {
    let mut lines = raw.lines();
    for line in &mut lines {
        let trimmed = line.trim_end_matches('\r');
        if trimmed == MARKER_ACTION_OK {
            let body: Vec<&str> = lines.collect();
            return Ok(body.join("\n").trim().to_string());
        }
        if let Some(rc_str) = trimmed.strip_prefix(MARKER_ACTION_ERR_PREFIX) {
            let body: Vec<&str> = lines.collect();
            let detail = body
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .unwrap_or("");
            return Err(if detail.is_empty() {
                format!("remote command exited with status {}", rc_str.trim())
            } else {
                detail.to_string()
            });
        }
    }
    Err("remote host did not return POSIX lifecycle status output".to_string())
}

/// Executes a container or Kubernetes pod lifecycle action off the UI thread with bounded timeouts.
pub async fn execute_lifecycle_action(
    target: &ManagedTarget,
    action: ContainerAction,
    source: &DiscoverySource,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> ActionResult {
    let outcome: Result<(), String> = match source {
        DiscoverySource::Local => execute_local_action(target, action, config).await,
        DiscoverySource::Remote(remote) => {
            execute_remote_action(remote.session_id, target, action, config, remote_runner).await
        }
    };

    let target_name = target.display_name();
    match outcome {
        Ok(()) => {
            let msg = format_success_message(action, target);
            tracing::info!(
                action = action.verb_label(target.is_kube_pod()),
                target = target_name,
                remote = source.is_remote(),
                "container lifecycle action succeeded"
            );
            ActionResult {
                action,
                target: target.clone(),
                source: source.clone(),
                ok: true,
                message: msg,
            }
        }
        Err(err) => {
            let verb = action.verb_label(target.is_kube_pod());
            let action_label = localize(action.action_key(target.is_kube_pod()));
            tracing::warn!(
                action = verb,
                target = target_name,
                remote = source.is_remote(),
                error = %err,
                "container lifecycle action failed"
            );
            ActionResult {
                action,
                target: target.clone(),
                source: source.clone(),
                ok: false,
                message: localize_fmt(ContainersKey::feedback_action_failed(
                    action_label.as_str(),
                    target_name,
                    err.as_str(),
                )),
            }
        }
    }
}

fn format_success_message(action: ContainerAction, target: &ManagedTarget) -> String {
    let name = target.display_name();
    match (action, target.is_kube_pod()) {
        (ContainerAction::Start, _) => localize_fmt(ContainersKey::feedback_started(name)),
        (ContainerAction::Stop, _) => localize_fmt(ContainersKey::feedback_stopped(name)),
        (ContainerAction::Restart, _) => localize_fmt(ContainersKey::feedback_restarted(name)),
        (ContainerAction::Remove { .. }, true) => {
            localize_fmt(ContainersKey::feedback_deleted_pod(name))
        }
        (ContainerAction::Remove { .. }, false) => {
            localize_fmt(ContainersKey::feedback_removed(name))
        }
    }
}

async fn execute_local_action(
    target: &ManagedTarget,
    action: ContainerAction,
    config: &ContainersPluginConfig,
) -> Result<(), String> {
    crate::cli_env::ensure_local_env_hydrated().await;
    let spec = build_lifecycle_command(target, action, config)?;
    let resolved = detect_binary_on_path(&spec.program)
        .ok_or_else(|| localize_fmt(ContainersKey::err_binary_missing(spec.program.as_str())))?;

    let mut cmd = tokio::process::Command::new(&resolved);
    crate::cli_env::apply_command_env(&mut cmd);
    cmd.args(&spec.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(ACTION_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            localize_fmt(ContainersKey::err_command_timeout(
                spec.display_command.as_str(),
                ACTION_TIMEOUT.as_secs(),
            ))
        })?
        .map_err(|err| format!("failed to spawn '{}': {err}", spec.program))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = stderr
            .lines()
            .chain(stdout.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        return Err(if detail.is_empty() {
            format!("exited with status {}", output.status)
        } else {
            detail.to_string()
        });
    }
    Ok(())
}

async fn execute_remote_action(
    session_id: pawsh_core::SessionId,
    target: &ManagedTarget,
    action: ContainerAction,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> Result<(), String> {
    let runner =
        remote_runner.ok_or_else(|| localize(ContainersKey::ErrRemoteRunnerUnavailable))?;
    if !runner.supports_session(session_id) {
        return Err(localize(ContainersKey::ErrRemoteSessionDisconnected));
    }
    let cmd = build_remote_lifecycle_command(target, action, config)?;
    let raw = runner
        .exec(session_id, &cmd, REMOTE_ACTION_TIMEOUT)
        .await
        .map_err(|err| err.to_string())?;
    parse_remote_action_output(&raw).map(|_| ())
}

/// Foreground UI state for the fail-safe Remove / Delete confirmation modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveConfirmState {
    pub target: ManagedTarget,
    pub source: DiscoverySource,
    pub force: bool,
    /// Active keyboard focus button index (`0` = Cancel fail-safe default, `1` = Remove).
    pub focused_button: usize,
}

impl RemoveConfirmState {
    pub fn new(target: ManagedTarget, source: DiscoverySource) -> Self {
        let force = target.is_running();
        Self {
            target,
            source,
            force,
            focused_button: REMOVE_BTN_CANCEL,
        }
    }
}

/// Keyboard handler for [`OVERLAY_REMOVE_CONFIRM`].
///
/// Defaults focus to Cancel (`0`) so accidental `Enter`/`Space` never removes a container/pod.
pub fn handle_remove_confirm_key_down(
    keystroke: &Keystroke,
    state: &mut RemoveConfirmState,
) -> Option<ContainersUiMsg> {
    let mods = keystroke.modifiers;
    let has_shortcut_mod = mods.control || mods.alt || mods.platform || mods.function;
    match keystroke.key.as_str() {
        "escape" => Some(ContainersUiMsg::CloseRemoveConfirm),
        "tab" if !has_shortcut_mod => {
            state.focused_button = (state.focused_button + 1) % REMOVE_BTN_COUNT;
            None
        }
        "left" | "right" if !has_shortcut_mod && !mods.shift => {
            state.focused_button = (state.focused_button + 1) % REMOVE_BTN_COUNT;
            None
        }
        "enter" | "space" if !has_shortcut_mod && !mods.shift => {
            if state.focused_button == REMOVE_BTN_CONFIRM {
                Some(ContainersUiMsg::ConfirmRemove)
            } else {
                Some(ContainersUiMsg::CloseRemoveConfirm)
            }
        }
        _ => None,
    }
}

/// Renders the bilingual fail-safe Remove Container / Delete Pod confirmation modal.
pub fn render_remove_confirm_modal(
    state: &RemoveConfirmState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let muted_ink = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let is_pod = state.target.is_kube_pod();
    let title = view.msg(if is_pod {
        ContainersKey::RemoveModalTitlePod
    } else {
        ContainersKey::RemoveModalTitleContainer
    });
    let warning_msg = match &state.target {
        ManagedTarget::Oci { .. } => view.fmt(ContainersKey::remove_modal_warn_container(
            state.target.display_name(),
        )),
        ManagedTarget::KubePod { namespace, pod, .. } => {
            view.fmt(ContainersKey::remove_modal_warn_pod(pod, namespace))
        }
    };
    let force_label = view.msg(if is_pod {
        ContainersKey::RemoveModalForcePodLabel
    } else {
        ContainersKey::RemoveModalForceLabel
    });
    let confirm_label = view.msg(if is_pod {
        ContainersKey::ActionDeletePod
    } else {
        ContainersKey::ActionRemove
    });
    let cancel_label = view.msg(CoreKey::CommonCancel);

    let scope_label = match &state.source {
        DiscoverySource::Local => view.msg(ContainersKey::SidebarSourceLocal).to_string(),
        DiscoverySource::Remote(r) => r.label.clone(),
    };

    let mut details = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(dm.row_gap_stacked))
        .child(detail_row(
            view.msg(ContainersKey::RemoveModalTargetLabel).to_string(),
            state.target.display_name().to_string(),
            muted_ink,
            ct.text,
            dm.input_gap,
        ))
        .child(detail_row(
            view.msg(ContainersKey::RemoveModalRuntimeLabel).to_string(),
            state.target.runtime_label().to_string(),
            muted_ink,
            ct.text,
            dm.input_gap,
        ))
        .child(detail_row(
            view.msg(ContainersKey::RemoveModalScopeLabel).to_string(),
            scope_label,
            muted_ink,
            ct.text,
            dm.input_gap,
        ));

    if let ManagedTarget::Oci {
        state: ctr_state, ..
    } = &state.target
    {
        let tone = if ctr_state.is_running() {
            Tone::Warning
        } else {
            Tone::Neutral
        };
        details = details.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(dm.input_gap))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_ink)
                        .child(view.msg(ContainersKey::RemoveModalStateLabel)),
                )
                .child(
                    Badge::new(view.msg(ctr_state.message_key()), ct)
                        .tone(tone)
                        .size(ControlSize::Xs),
                ),
        );
    }

    let toggle_sink = Rc::clone(sink);
    let force_toggle = ToggleRow::new(
        "containers-remove-force-toggle",
        force_label,
        state.force,
        ct,
    )
    .motion(motion)
    .on_toggle(move |w, cx| {
        toggle_sink(ACTIONS.message(ContainersUiMsg::ToggleRemoveForce), w, cx);
    });

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let confirm_sink = Rc::clone(sink);

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(dm.input_gap))
        .child(
            Button::new("containers-remove-cancel", cancel_label.clone(), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .focus_ring(state.focused_button == REMOVE_BTN_CANCEL)
                .a11y_label(cancel_label)
                .motion(motion)
                .on_click(move |w, cx| {
                    cancel_sink(ACTIONS.message(ContainersUiMsg::CloseRemoveConfirm), w, cx);
                }),
        )
        .child(
            Button::new("containers-remove-confirm", confirm_label.clone(), ct)
                .variant(ButtonVariant::Danger)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .focus_ring(state.focused_button == REMOVE_BTN_CONFIRM)
                .a11y_label(confirm_label)
                .motion(motion)
                .on_click(move |w, cx| {
                    confirm_sink(ACTIONS.message(ContainersUiMsg::ConfirmRemove), w, cx);
                }),
        );

    Modal::new(OVERLAY_REMOVE_CONFIRM, ct)
        .width(480.0)
        .max_height(460.0)
        .scrollable(true)
        .icon(IconName::Trash)
        .title(title.clone())
        .a11y_label(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(ACTIONS.message(ContainersUiMsg::CloseRemoveConfirm), w, cx);
        })
        .footer(footer)
        .child(
            Banner::new("containers-remove-warning", warning_msg, ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertTriangle)
                .motion(motion),
        )
        .child(
            Card::new(ct)
                .padding(dm.card_pad)
                .motion(motion)
                .child(details),
        )
        .child(
            Card::new(ct)
                .padding(4.0)
                .motion(motion)
                .child(force_toggle),
        )
        .into_any_element()
}

fn detail_row(
    label: String,
    value: String,
    muted_ink: gpui_kit::Hsla,
    text_ink: gpui_kit::Hsla,
    gap: f32,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(gap))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_ink)
                .child(label),
        )
        .child(
            div()
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_ink)
                .child(value),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RemoteSessionRef;
    use pawsh_core::{SessionId, TransportError};

    fn oci_target(runtime: ContainerRuntime, id: &str, state: ContainerState) -> ManagedTarget {
        ManagedTarget::Oci {
            runtime,
            id: id.to_string(),
            name: id.to_string(),
            state,
        }
    }

    #[test]
    fn builds_lifecycle_commands_for_docker_podman_nerdctl_and_kubectl() {
        let cfg = ContainersPluginConfig::default();

        let docker = oci_target(ContainerRuntime::Docker, "web-1", ContainerState::Exited);
        let start = build_lifecycle_command(&docker, ContainerAction::Start, &cfg).unwrap();
        assert_eq!(start.program, "docker");
        assert_eq!(start.args, vec!["start", "web-1"]);

        let podman = oci_target(ContainerRuntime::Podman, "db-2", ContainerState::Running);
        let stop = build_lifecycle_command(&podman, ContainerAction::Stop, &cfg).unwrap();
        assert_eq!(stop.program, "podman");
        assert_eq!(stop.args, vec!["stop", "db-2"]);

        let nerdctl = oci_target(
            ContainerRuntime::Nerdctl,
            "cache-3",
            ContainerState::Running,
        );
        let restart = build_lifecycle_command(&nerdctl, ContainerAction::Restart, &cfg).unwrap();
        assert_eq!(restart.program, "nerdctl");
        assert_eq!(restart.args, vec!["restart", "cache-3"]);

        let rm_soft =
            build_lifecycle_command(&docker, ContainerAction::Remove { force: false }, &cfg)
                .unwrap();
        assert_eq!(rm_soft.args, vec!["rm", "web-1"]);

        let rm_force =
            build_lifecycle_command(&nerdctl, ContainerAction::Remove { force: true }, &cfg)
                .unwrap();
        assert_eq!(rm_force.program, "nerdctl");
        assert_eq!(rm_force.args, vec!["rm", "-f", "cache-3"]);

        let pod = ManagedTarget::KubePod {
            context: Some("prod-eks".to_string()),
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
        };
        let del =
            build_lifecycle_command(&pod, ContainerAction::Remove { force: false }, &cfg).unwrap();
        assert_eq!(del.program, "kubectl");
        assert_eq!(
            del.args,
            vec![
                "--context",
                "prod-eks",
                "-n",
                "payments",
                "delete",
                "pod",
                "api-0"
            ]
        );

        let del_force =
            build_lifecycle_command(&pod, ContainerAction::Remove { force: true }, &cfg).unwrap();
        assert_eq!(
            del_force.args,
            vec![
                "--context",
                "prod-eks",
                "-n",
                "payments",
                "delete",
                "pod",
                "api-0",
                "--grace-period=0",
                "--force"
            ]
        );

        // Start/Stop/Restart are cleanly rejected on Kubernetes pods
        let _ = build_lifecycle_command(&pod, ContainerAction::Start, &cfg).unwrap_err();
        let _ = build_lifecycle_command(&pod, ContainerAction::Stop, &cfg).unwrap_err();
        let _ = build_lifecycle_command(&pod, ContainerAction::Restart, &cfg).unwrap_err();
    }

    #[test]
    fn rejects_injection_and_invalid_identifiers_in_lifecycle_commands() {
        let cfg = ContainersPluginConfig::default();

        for bad_id in ["", "--all", "web;rm -rf /", "$(id)", "a b", "bad`cmd`"] {
            let t = oci_target(ContainerRuntime::Docker, bad_id, ContainerState::Exited);
            let _ = build_lifecycle_command(&t, ContainerAction::Start, &cfg)
                .expect_err("expected local rejection");
            let _ = build_remote_lifecycle_command(&t, ContainerAction::Start, &cfg)
                .expect_err("expected remote rejection");
        }

        let bad_pod = ManagedTarget::KubePod {
            context: Some("ctx;whoami".to_string()),
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
        };
        let _ = build_lifecycle_command(&bad_pod, ContainerAction::Remove { force: false }, &cfg)
            .unwrap_err();
    }

    #[test]
    fn builds_safe_remote_lifecycle_command_and_parses_sentinel_results() {
        let cfg = ContainersPluginConfig {
            docker_binary: r"C:\Program Files\Docker\docker.exe".to_string(),
            nerdctl_binary: "/usr/local/bin/nerdctl".to_string(),
            kubectl_binary: "kubectl.exe".to_string(),
            ..ContainersPluginConfig::default()
        };
        let target = oci_target(ContainerRuntime::Docker, "api-1", ContainerState::Running);
        let cmd = build_remote_lifecycle_command(&target, ContainerAction::Restart, &cfg).unwrap();
        assert!(cmd.starts_with("sh -c 'PATH="));
        assert!(!cmd.contains('\n'));
        assert!(cmd.ends_with(" _ docker restart api-1"));

        let nerdctl_target =
            oci_target(ContainerRuntime::Nerdctl, "job-9", ContainerState::Running);
        let nerd_cmd = build_remote_lifecycle_command(
            &nerdctl_target,
            ContainerAction::Remove { force: true },
            &cfg,
        )
        .unwrap();
        assert!(nerd_cmd.ends_with(" _ nerdctl rm -f job-9"));

        assert_eq!(
            parse_remote_action_output("===PAWSH_CTR_ACT_OK===\napi-1\n").unwrap(),
            "api-1"
        );
        let err = parse_remote_action_output(
            "===PAWSH_CTR_ACT_ERR===1\nError response from daemon: container is running\n",
        )
        .unwrap_err();
        assert!(err.contains("container is running"));

        let err_empty = parse_remote_action_output("===PAWSH_CTR_ACT_ERR===127\n").unwrap_err();
        assert!(err_empty.contains("127"));

        let _ = parse_remote_action_output("unexpected output").unwrap_err();
    }

    struct MockActionRunner {
        supported: SessionId,
        response: Result<String, String>,
    }

    impl RemoteCommandRunner for MockActionRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            session_id == self.supported
        }

        fn exec<'a>(
            &'a self,
            _session_id: SessionId,
            _command: &'a str,
            _timeout: Duration,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>
        {
            let res = self
                .response
                .clone()
                .map_err(TransportError::ConnectionFailed);
            Box::pin(async move { res })
        }
    }

    #[tokio::test]
    async fn execute_lifecycle_action_surfaces_remote_success_and_clear_errors() {
        let _loc = crate::i18n::test_locale::set_async(pawsh_core::Locale::En).await;
        let sid = SessionId::new();
        let src = DiscoverySource::Remote(RemoteSessionRef {
            session_id: sid,
            label: "prod".to_string(),
            subtitle: None,
        });
        let cfg = ContainersPluginConfig::default();
        let target = oci_target(ContainerRuntime::Docker, "web-1", ContainerState::Running);

        let ok_runner = MockActionRunner {
            supported: sid,
            response: Ok("===PAWSH_CTR_ACT_OK===\nweb-1\n".to_string()),
        };
        let res = execute_lifecycle_action(
            &target,
            ContainerAction::Restart,
            &src,
            &cfg,
            Some(&ok_runner),
        )
        .await;
        assert!(res.ok);
        assert_eq!(res.message, "Restarted web-1");

        let err_runner = MockActionRunner {
            supported: sid,
            response: Ok("===PAWSH_CTR_ACT_ERR===1\npermission denied\n".to_string()),
        };
        let fail = execute_lifecycle_action(
            &target,
            ContainerAction::Stop,
            &src,
            &cfg,
            Some(&err_runner),
        )
        .await;
        assert!(!fail.ok);
        assert!(fail.message.contains("permission denied"));

        // Missing local binary surfaces a clear, actionable error (never silent).
        let missing_cfg = ContainersPluginConfig {
            docker_binary: "pawsh-missing-docker-action-9999".to_string(),
            ..ContainersPluginConfig::default()
        };
        let local_fail = execute_lifecycle_action(
            &target,
            ContainerAction::Start,
            &DiscoverySource::Local,
            &missing_cfg,
            None,
        )
        .await;
        assert!(!local_fail.ok);
        assert!(
            local_fail
                .message
                .contains("pawsh-missing-docker-action-9999")
        );
    }

    #[test]
    fn remove_confirm_defaults_to_cancel_and_handles_keyboard_navigation() {
        let target = oci_target(ContainerRuntime::Docker, "api-0", ContainerState::Running);
        let mut st = RemoveConfirmState::new(target, DiscoverySource::Local);
        assert_eq!(st.focused_button, REMOVE_BTN_CANCEL);
        assert!(st.force);

        let enter = Keystroke::parse("enter").unwrap();
        assert_eq!(
            handle_remove_confirm_key_down(&enter, &mut st),
            Some(ContainersUiMsg::CloseRemoveConfirm)
        );

        let tab = Keystroke::parse("tab").unwrap();
        assert_eq!(handle_remove_confirm_key_down(&tab, &mut st), None);
        assert_eq!(st.focused_button, REMOVE_BTN_CONFIRM);
        assert_eq!(
            handle_remove_confirm_key_down(&enter, &mut st),
            Some(ContainersUiMsg::ConfirmRemove)
        );

        let esc = Keystroke::parse("escape").unwrap();
        assert_eq!(
            handle_remove_confirm_key_down(&esc, &mut st),
            Some(ContainersUiMsg::CloseRemoveConfirm)
        );
    }

    #[tokio::test]
    async fn zh_cn_lifecycle_action_feedback_is_localized() {
        let _loc = crate::i18n::test_locale::set_async(pawsh_core::Locale::ZhCn).await;
        let sid = SessionId::new();
        let src = DiscoverySource::Remote(RemoteSessionRef {
            session_id: sid,
            label: "prod".to_string(),
            subtitle: None,
        });
        let cfg = ContainersPluginConfig::default();
        let target = oci_target(ContainerRuntime::Docker, "web-1", ContainerState::Running);

        let ok_runner = MockActionRunner {
            supported: sid,
            response: Ok("===PAWSH_CTR_ACT_OK===\nweb-1\n".to_string()),
        };
        let res = execute_lifecycle_action(
            &target,
            ContainerAction::Restart,
            &src,
            &cfg,
            Some(&ok_runner),
        )
        .await;
        assert!(res.ok);
        assert_eq!(res.message, "已重启 web-1");

        let pod = ManagedTarget::KubePod {
            context: None,
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
        };
        let pod_del = execute_lifecycle_action(
            &pod,
            ContainerAction::Remove { force: false },
            &src,
            &cfg,
            Some(&ok_runner),
        )
        .await;
        assert!(pod_del.ok);
        assert_eq!(pod_del.message, "已删除 Pod api-0");

        let err_runner = MockActionRunner {
            supported: sid,
            response: Ok("===PAWSH_CTR_ACT_ERR===1\npermission denied\n".to_string()),
        };
        let fail = execute_lifecycle_action(
            &target,
            ContainerAction::Stop,
            &src,
            &cfg,
            Some(&err_runner),
        )
        .await;
        assert!(!fail.ok);
        assert_eq!(fail.message, "停止 web-1 失败：permission denied");
    }
}
