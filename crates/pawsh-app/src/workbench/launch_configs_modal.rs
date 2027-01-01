//! Bilingual Z5 modal views and popover/sidebar launch-config UI for **P5.1: Launch Configs
//! and Project Workspaces**:
//! - **Save Current Layout as Launch Config** modal (`render_save_launch_config_modal`)
//! - **VS Code–style Project Workspace Trust** modal (`render_workspace_trust_modal`) with P1.5
//!   secret redaction on `env` previews and SHA-256 tamper alert banner
//! - **Manage Launch Configs & Trusted Workspaces** modal (`render_manage_launch_configs_modal`)
//! - Compact **Launch Configs** section for the Core `+ ▾` popover (`render_popover_launch_configs_section`)

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_MANAGE_LAUNCH_CLOSE, A11Y_NODE_MANAGE_LAUNCH_SAVE, A11Y_NODE_SAVE_LAUNCH_CANCEL,
    A11Y_NODE_SAVE_LAUNCH_SUBMIT, A11Y_NODE_WORKSPACE_TRUST_APPROVE,
    A11Y_NODE_WORKSPACE_TRUST_CANCEL, A11Y_NODE_WORKSPACE_TRUST_RESTRICTED,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, EmptyState, IconButton,
    Modal, TextEditState, TextInput, Tone, TooltipView, VirtualList,
};
use pawsh_config::{LaunchConfig, RepoWorkspaceConfig, WorkspaceTrustEntry, WorkspaceTrustStatus};
use pawsh_core::redaction::SecretRedactor;
use pawsh_core::{I18nSnapshot, truncate_chars};
use pawsh_motion::{MotionPolicy, PresencePhase};
use pawsh_plugin_api::{
    CORE_CMD_MANAGE_LAUNCH_CONFIGS, CORE_CMD_SAVE_LAUNCH_CONFIG, CommandId, HostAction,
    LaunchConfigSource, LaunchConfigSummary,
};
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, I18nUiExt, ResolvedTheme, WorkspaceRenderView};
use std::path::PathBuf;
use std::rc::Rc;

/// Interactive state for the "Save Current Layout as Launch Config…" Z5 modal.
#[derive(Clone, Debug)]
pub struct SaveLaunchConfigModalState {
    pub name_input: TextEditState,
    pub desc_input: TextEditState,
    /// `0` = name input, `1` = description input.
    pub focus_field: u8,
    pub captured_layout: LaunchConfig,
    pub existing_names: Vec<String>,
    pub error: Option<String>,
}

impl SaveLaunchConfigModalState {
    #[must_use]
    pub fn new(captured_layout: LaunchConfig, existing_names: Vec<String>) -> Self {
        let suggested = captured_layout.name.clone();
        let desc = captured_layout.description.clone();
        Self {
            name_input: TextEditState::new(suggested),
            desc_input: TextEditState::new(desc),
            focus_field: 0,
            captured_layout,
            existing_names,
            error: None,
        }
    }

    #[must_use]
    pub fn will_overwrite(&self) -> bool {
        let trimmed = self.name_input.text().trim();
        !trimmed.is_empty()
            && self
                .existing_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(trimmed))
    }

    #[must_use]
    pub fn active_edit(&self) -> &TextEditState {
        if self.focus_field == 0 {
            &self.name_input
        } else {
            &self.desc_input
        }
    }

    pub fn active_edit_mut(&mut self) -> &mut TextEditState {
        if self.focus_field == 0 {
            &mut self.name_input
        } else {
            &mut self.desc_input
        }
    }
}

/// Actions emitted by the Save Launch Config modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveLaunchConfigAction {
    FocusField(u8),
    SetSelection {
        field: u8,
        anchor: Option<usize>,
        cursor: usize,
    },
    Cancel,
    Save,
}

pub type SaveLaunchConfigCallback =
    Rc<dyn Fn(SaveLaunchConfigAction, &mut Window, &mut gpui_kit::App)>;

/// Render properties for [`render_save_launch_config_modal`].
pub struct SaveLaunchConfigRenderProps<'a> {
    pub state: &'a SaveLaunchConfigModalState,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the bilingual Z5 "Save Current Layout as Launch Config…" modal.
pub fn render_save_launch_config_modal(
    props: &SaveLaunchConfigRenderProps<'_>,
    on_action: &SaveLaunchConfigCallback,
) -> AnyElement {
    let (phase, progress) = props.presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let state = props.state;
    let i18n = props.i18n;
    let theme = props.theme;
    let ct = &theme.components;
    let motion = props.motion;
    let exiting = phase.is_exiting();
    let muted = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let tab_count = state.captured_layout.tab_count();
    let pane_count = state.captured_layout.pane_count();
    let ssh_targets = state.captured_layout.ssh_targets();
    let name_trimmed = state.name_input.text().trim().to_string();
    let can_save = !exiting && !name_trimmed.is_empty();

    let name_focus_cb = Rc::clone(on_action);
    let name_sel_cb = Rc::clone(on_action);
    let name_input = TextInput::from_state("save-launch-name-input", &state.name_input, ct)
        .placeholder(i18n.msg_shared(WorkbenchKey::LaunchSaveNamePlaceholder))
        .focused(state.focus_field == 0)
        .on_focus(move |window, cx| {
            name_focus_cb(SaveLaunchConfigAction::FocusField(0), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            name_sel_cb(
                SaveLaunchConfigAction::SetSelection {
                    field: 0,
                    anchor,
                    cursor,
                },
                window,
                cx,
            );
        });

    let desc_focus_cb = Rc::clone(on_action);
    let desc_sel_cb = Rc::clone(on_action);
    let desc_input = TextInput::from_state("save-launch-desc-input", &state.desc_input, ct)
        .placeholder(i18n.msg_shared(WorkbenchKey::LaunchSaveDescPlaceholder))
        .focused(state.focus_field == 1)
        .on_focus(move |window, cx| {
            desc_focus_cb(SaveLaunchConfigAction::FocusField(1), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            desc_sel_cb(
                SaveLaunchConfigAction::SetSelection {
                    field: 1,
                    anchor,
                    cursor,
                },
                window,
                cx,
            );
        });

    let mut preview_card = Card::new(ct).padding(10.0).gap(6.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(i18n.msg_shared(WorkbenchKey::LaunchSavePreviewLabel)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .text_color(muted)
                    .whitespace_nowrap()
                    .child(i18n.fmt_shared(WorkbenchKey::launch_tabs_panes_summary(
                        tab_count, pane_count,
                    ))),
            ),
    );

    let mut tabs_list = div().w_full().flex().flex_col().gap(ui_rem(3.0));
    for (idx, tab) in state.captured_layout.tabs.iter().take(6).enumerate() {
        let title = tab
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || i18n.fmt(WorkbenchKey::launch_save_tab_fallback(idx + 1)),
                ToString::to_string,
            );
        let panes = tab.layout.pane_count();
        tabs_list = tabs_list.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.5))
                        .text_color(ct.text)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.5))
                        .text_color(muted)
                        .child(i18n.fmt_shared(WorkbenchKey::launch_save_panes_short(panes))),
                ),
        );
    }
    preview_card = preview_card.child(tabs_list);
    if !ssh_targets.is_empty() {
        let joined = truncate_chars(&ssh_targets.join(", "), 120);
        preview_card = preview_card.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(muted)
                .truncate()
                .child(i18n.fmt_shared(WorkbenchKey::workspace_trust_ssh_targets(&joined))),
        );
    }

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.msg_shared(WorkbenchKey::LaunchSaveNameLabel)),
                )
                .child(name_input),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.msg_shared(WorkbenchKey::LaunchSaveDescLabel)),
                )
                .child(desc_input),
        )
        .child(preview_card);

    if state.will_overwrite() {
        body = body.child(
            Banner::new(
                "save-launch-overwrite-banner",
                i18n.fmt_shared(WorkbenchKey::launch_save_overwrite_warn(&name_trimmed)),
                ct,
            )
            .tone(Tone::Warning)
            .icon(IconName::AlertTriangle)
            .motion(motion),
        );
    }

    if let Some(ref err) = state.error {
        body = body.child(
            Banner::new("save-launch-error-banner", err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertTriangle)
                .motion(motion),
        );
    }

    let dismiss_cb = Rc::clone(on_action);
    let cancel_cb = Rc::clone(on_action);
    let save_cb = Rc::clone(on_action);
    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                "save-launch-cancel-btn",
                i18n.msg_shared(WorkbenchKey::LaunchSaveCancel),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_SAVE_LAUNCH_CANCEL))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                cancel_cb(SaveLaunchConfigAction::Cancel, window, cx);
            }),
        )
        .child(
            Button::new(
                "save-launch-submit-btn",
                i18n.msg_shared(WorkbenchKey::LaunchSaveSubmit),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_SAVE_LAUNCH_SUBMIT))
            .disabled(!can_save)
            .motion(motion)
            .on_click(move |window, cx| {
                save_cb(SaveLaunchConfigAction::Save, window, cx);
            }),
        );

    Modal::new("pawsh-save-launch-config-modal", ct)
        .width(500.0)
        .max_height(560.0)
        .scrollable(true)
        .title(i18n.msg_shared(WorkbenchKey::LaunchSaveTitle))
        .subtitle(i18n.msg_shared(WorkbenchKey::LaunchSaveSubtitle))
        .icon(IconName::Layers)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(SaveLaunchConfigAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body)
        .into_any_element()
}

/// Checks whether an environment variable name looks sensitive (tokens, keys, passwords, secrets).
#[must_use]
pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.trim().to_ascii_uppercase();
    upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
        || upper.contains("PASSWD")
        || upper.contains("API_KEY")
        || upper.contains("APIKEY")
        || upper.contains("PRIVATE_KEY")
        || upper.contains("ACCESS_KEY")
        || upper.contains("AUTH")
        || upper.contains("CREDENTIAL")
}

/// Redacts an environment variable value for display inside the Workspace Trust preview modal
/// using P1.5 [`SecretRedactor::builtin_only`] plus sensitive key-name masking.
///
/// Returns `(display_value, was_redacted)`.
#[must_use]
pub fn redact_env_value_for_trust_preview(key: &str, value: &str) -> (String, bool) {
    let redactor = SecretRedactor::builtin_only();
    let res = redactor.redact_detailed(value);
    if res.has_redactions() {
        return (res.text, true);
    }
    if is_sensitive_env_key(key) && !value.trim().is_empty() {
        return ("[REDACTED]".to_string(), true);
    }
    (value.to_string(), false)
}

/// Pending project workspace trust prompt opened whenever `.pawsh/workspace.toml` is untrusted
/// or modified after a prior trust grant.
#[derive(Clone, Debug)]
pub struct WorkspaceTrustModalState {
    pub repo_workspace: RepoWorkspaceConfig,
    /// Optional specific config name requested (falls back to `repo_workspace.default_config()`).
    pub requested_config_name: Option<String>,
    pub trust_status: WorkspaceTrustStatus,
}

impl WorkspaceTrustModalState {
    #[must_use]
    pub fn target_config(&self) -> Option<&LaunchConfig> {
        self.requested_config_name
            .as_deref()
            .and_then(|name| self.repo_workspace.find_config(name))
            .or_else(|| self.repo_workspace.default_config())
    }
}

/// Actions emitted by the Workspace Trust modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceTrustAction {
    Cancel,
    OpenRestricted,
    TrustAndOpen,
}

pub type WorkspaceTrustCallback = Rc<dyn Fn(WorkspaceTrustAction, &mut Window, &mut gpui_kit::App)>;

/// Render properties for [`render_workspace_trust_modal`].
pub struct WorkspaceTrustRenderProps<'a> {
    pub state: &'a WorkspaceTrustModalState,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the VS Code–style bilingual Z5 Project Workspace Trust modal listing the repo path,
/// SHA-256 digest (and tamper alert when modified), tabs/SSH targets, P1.5-redacted `env` vars,
/// and exact `startup_commands` before running anything.
pub fn render_workspace_trust_modal(
    props: &WorkspaceTrustRenderProps<'_>,
    on_action: &WorkspaceTrustCallback,
) -> AnyElement {
    let (phase, progress) = props.presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let state = props.state;
    let i18n = props.i18n;
    let theme = props.theme;
    let ct = &theme.components;
    let motion = props.motion;
    let exiting = phase.is_exiting();
    let muted = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let ws = &state.repo_workspace;
    let short_sha = truncate_chars(&ws.sha256_hex, 16);
    let digest_changed = matches!(
        state.trust_status,
        WorkspaceTrustStatus::DigestChanged { .. }
    );

    let mut body = div().w_full().flex().flex_col().gap(ui_rem(10.0));

    if digest_changed {
        body = body.child(
            Banner::new(
                "workspace-trust-tamper-banner",
                i18n.msg_shared(WorkbenchKey::WorkspaceTrustDigestChanged),
                ct,
            )
            .tone(Tone::Danger)
            .icon(IconName::ShieldAlert)
            .motion(motion),
        );
    }

    // Repo root + SHA-256 card
    let repo_card = Card::new(ct)
        .padding(10.0)
        .gap(4.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted)
                        .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustRepoLabel)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family("monospace")
                        .text_size(ui_rem(10.0))
                        .text_color(if digest_changed { ct.danger } else { muted })
                        .whitespace_nowrap()
                        .child(
                            i18n.fmt_shared(WorkbenchKey::workspace_trust_sha_label(&short_sha)),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .font_family("monospace")
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .truncate()
                .child(ws.repo_root.display().to_string()),
        );
    body = body.child(repo_card);

    // Tabs & SSH targets preview
    let ssh_targets = ws.all_ssh_targets();
    let mut tabs_card = Card::new(ct).padding(10.0).gap(5.0).motion(motion).child(
        div()
            .text_size(ui_rem(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(muted)
            .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustTabsSection)),
    );
    for cfg in ws.configs.iter().take(6) {
        tabs_card = tabs_card.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .truncate()
                        .child(cfg.name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(10.5))
                        .text_color(muted)
                        .whitespace_nowrap()
                        .child(i18n.fmt_shared(WorkbenchKey::launch_tabs_panes_summary(
                            cfg.tab_count(),
                            cfg.pane_count(),
                        ))),
                ),
        );
    }
    if !ssh_targets.is_empty() {
        let joined = truncate_chars(&ssh_targets.join(", "), 120);
        tabs_card = tabs_card.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(muted)
                .truncate()
                .child(i18n.fmt_shared(WorkbenchKey::workspace_trust_ssh_targets(&joined))),
        );
    }
    body = body.child(tabs_card);

    // Environment overrides (P1.5 redacted)
    let env_entries = ws.all_env_entries();
    if !env_entries.is_empty() {
        let mut any_redacted = false;
        let mut env_rows = div().w_full().flex().flex_col().gap(ui_rem(3.0));
        for (k, v) in env_entries.iter().take(16) {
            let (display_v, redacted) = redact_env_value_for_trust_preview(k, v);
            if redacted {
                any_redacted = true;
            }
            env_rows = env_rows.child(
                div()
                    .w_full()
                    .font_family("monospace")
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text)
                    .truncate()
                    .child(format!("{k}={display_v}")),
            );
        }
        let mut env_header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustEnvSection)),
            );
        if any_redacted {
            env_header = env_header.child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .text_color(muted)
                    .whitespace_nowrap()
                    .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustEnvRedactedNote)),
            );
        }
        body = body.child(
            Card::new(ct)
                .padding(10.0)
                .gap(5.0)
                .motion(motion)
                .child(env_header)
                .child(env_rows),
        );
    }

    // Startup commands preview
    let startup_cmds = ws.all_startup_commands();
    if !startup_cmds.is_empty() {
        let mut cmd_rows = div().w_full().flex().flex_col().gap(ui_rem(4.0));
        for cmd in startup_cmds.iter().take(16) {
            cmd_rows = cmd_rows.child(
                div()
                    .w_full()
                    .px(ui_rem(6.0))
                    .py(ui_rem(3.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(ct.control_bg)
                    .font_family("monospace")
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text)
                    .truncate()
                    .child(format!("$ {cmd}")),
            );
        }
        body = body.child(
            Card::new(ct)
                .padding(10.0)
                .gap(5.0)
                .motion(motion)
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.warning)
                        .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustCommandsSection)),
                )
                .child(cmd_rows),
        );
    } else if env_entries.is_empty() {
        body = body.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(muted)
                .child(i18n.msg_shared(WorkbenchKey::WorkspaceTrustNoCommands)),
        );
    }

    let dismiss_cb = Rc::clone(on_action);
    let cancel_cb = Rc::clone(on_action);
    let restricted_cb = Rc::clone(on_action);
    let approve_cb = Rc::clone(on_action);

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                "workspace-trust-cancel-btn",
                i18n.msg_shared(WorkbenchKey::WorkspaceTrustCancelBtn),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_WORKSPACE_TRUST_CANCEL))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                cancel_cb(WorkspaceTrustAction::Cancel, window, cx);
            }),
        )
        .child(
            Button::new(
                "workspace-trust-restricted-btn",
                i18n.msg_shared(WorkbenchKey::WorkspaceTrustRestrictedBtn),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_WORKSPACE_TRUST_RESTRICTED))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                restricted_cb(WorkspaceTrustAction::OpenRestricted, window, cx);
            }),
        )
        .child(
            Button::new(
                "workspace-trust-approve-btn",
                i18n.msg_shared(WorkbenchKey::WorkspaceTrustApproveBtn),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_WORKSPACE_TRUST_APPROVE))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                approve_cb(WorkspaceTrustAction::TrustAndOpen, window, cx);
            }),
        );

    Modal::new("pawsh-workspace-trust-modal", ct)
        .width(560.0)
        .max_height(620.0)
        .scrollable(true)
        .title(i18n.msg_shared(WorkbenchKey::WorkspaceTrustTitle))
        .subtitle(i18n.msg_shared(WorkbenchKey::WorkspaceTrustSubtitle))
        .icon(IconName::ShieldAlert)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(WorkspaceTrustAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body)
        .into_any_element()
}

/// Actions emitted by the Manage Launch Configs & Trusted Workspaces modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManageLaunchConfigsAction {
    LaunchConfig {
        name: String,
        repo_root: Option<PathBuf>,
    },
    DeleteUserConfig(String),
    RevokeWorkspaceTrust(PathBuf),
    OpenSaveCurrent,
    Close,
}

pub type ManageLaunchConfigsCallback =
    Rc<dyn Fn(ManageLaunchConfigsAction, &mut Window, &mut gpui_kit::App)>;

/// Render properties for [`render_manage_launch_configs_modal`].
pub struct ManageLaunchConfigsRenderProps<'a> {
    pub configs: &'a [LaunchConfigSummary],
    pub trusted_workspaces: &'a [WorkspaceTrustEntry],
    pub focused_a11y_node: Option<A11yNodeId>,
    pub presence: (PresencePhase, f32),
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the bilingual Z5 "Manage Launch Configs & Project Workspaces" modal (accessible in
/// both full plugin builds and `--no-default-features` Core-only builds).
pub fn render_manage_launch_configs_modal(
    props: &ManageLaunchConfigsRenderProps<'_>,
    on_action: &ManageLaunchConfigsCallback,
) -> AnyElement {
    let (phase, progress) = props.presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let i18n = props.i18n;
    let theme = props.theme;
    let ct = &theme.components;
    let motion = props.motion;
    let exiting = phase.is_exiting();
    let muted = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let configs_section: AnyElement = if props.configs.is_empty() {
        Card::new(ct)
            .padding(10.0)
            .motion(motion)
            .child(
                EmptyState::new(i18n.msg_shared(WorkbenchKey::LaunchManageEmpty), ct)
                    .icon(IconName::Layers)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let configs_rc: Rc<[LaunchConfigSummary]> = Rc::from(props.configs);
        let row_heights: Rc<[f32]> = configs_rc
            .iter()
            .map(|cfg| {
                if cfg.description.trim().is_empty() {
                    34.0
                } else {
                    48.0
                }
            })
            .collect::<Vec<_>>()
            .into();
        let ct_copy = *ct;
        let i18n_clone = i18n.clone();
        let cb_for_rows = Rc::clone(on_action);

        let list = VirtualList::variable_item(
            "manage-launch-configs-scroll",
            row_heights,
            move |idx, _, _| {
                let Some(cfg) = configs_rc.get(idx) else {
                    return div().into_any_element();
                };
                let ct = &ct_copy;
                let i18n = &i18n_clone;
                let is_repo = matches!(cfg.source, LaunchConfigSource::RepoWorkspace);
                let run_cb = Rc::clone(&cb_for_rows);
                let run_name = cfg.name.clone();
                let run_repo = cfg.repo_root.clone();
                let mut row_actions = div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .child(
                        Button::new(
                            ("manage-lc-run", idx),
                            i18n.msg_shared(WorkbenchKey::LaunchManageOpenBtn),
                            ct,
                        )
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Xs)
                        .icon(IconName::Play)
                        .disabled(exiting)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            run_cb(
                                ManageLaunchConfigsAction::LaunchConfig {
                                    name: run_name.clone(),
                                    repo_root: run_repo.clone(),
                                },
                                window,
                                cx,
                            );
                        }),
                    );
                if !is_repo {
                    let del_cb = Rc::clone(&cb_for_rows);
                    let del_name = cfg.name.clone();
                    row_actions = row_actions.child(
                        IconButton::new(("manage-lc-del", idx), IconName::Trash, ct)
                            .variant(ButtonVariant::Ghost)
                            .danger_hover(true)
                            .size(ControlSize::Xs)
                            .disabled(exiting)
                            .tooltip(i18n.msg_shared(WorkbenchKey::LaunchManageDeleteBtn))
                            .motion(motion)
                            .on_click(move |window, cx| {
                                del_cb(
                                    ManageLaunchConfigsAction::DeleteUserConfig(del_name.clone()),
                                    window,
                                    cx,
                                );
                            }),
                    );
                }

                let mut badges = div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(
                        Badge::new(
                            i18n.msg_shared(if is_repo {
                                WorkbenchKey::LaunchSourceRepo
                            } else {
                                WorkbenchKey::LaunchSourceUser
                            }),
                            ct,
                        )
                        .tone(if is_repo { Tone::Accent } else { Tone::Neutral })
                        .size(ControlSize::Xs),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(ui_rem(10.5))
                            .text_color(muted)
                            .whitespace_nowrap()
                            .child(i18n.fmt_shared(WorkbenchKey::launch_tabs_panes_summary(
                                cfg.tab_count,
                                cfg.pane_count,
                            ))),
                    );
                if is_repo {
                    badges = badges.child(
                        Badge::new(
                            i18n.msg_shared(if cfg.trusted {
                                WorkbenchKey::LaunchBadgeTrusted
                            } else {
                                WorkbenchKey::LaunchBadgeUntrusted
                            }),
                            ct,
                        )
                        .tone(if cfg.trusted {
                            Tone::Success
                        } else {
                            Tone::Warning
                        })
                        .size(ControlSize::Xs),
                    );
                }

                let mut info_col = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(2.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(ui_rem(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .truncate()
                                    .child(cfg.name.clone()),
                            )
                            .child(badges),
                    );
                if !cfg.description.trim().is_empty() {
                    info_col = info_col.child(
                        div()
                            .text_size(ui_rem(10.5))
                            .text_color(muted)
                            .truncate()
                            .child(cfg.description.clone()),
                    );
                }

                div()
                    .w_full()
                    .h_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(ct.control_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(info_col)
                    .child(row_actions)
                    .into_any_element()
            },
        )
        .row_gap(ui_rem(4.0))
        .sizing_behavior(ListSizingBehavior::Infer)
        .motion(motion)
        .w_full()
        .max_h(ui_rem(240.0));

        Card::new(ct)
            .padding(8.0)
            .motion(motion)
            // Wrap the `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy
            // inside the outer scrollable modal never inflates blank height below the cap.
            .child(div().w_full().min_w(ui_rem(0.0)).child(list))
            .into_any_element()
    };

    let mut trusted_card = Card::new(ct).padding(10.0).gap(6.0).motion(motion).child(
        div()
            .text_size(ui_rem(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(muted)
            .child(i18n.msg_shared(WorkbenchKey::LaunchManageTrustedTitle)),
    );
    if props.trusted_workspaces.is_empty() {
        trusted_card = trusted_card.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(muted)
                .child(i18n.msg_shared(WorkbenchKey::LaunchManageNoTrusted)),
        );
    } else {
        for (idx, entry) in props.trusted_workspaces.iter().take(12).enumerate() {
            let revoke_cb = Rc::clone(on_action);
            let repo_path = PathBuf::from(&entry.repo_root);
            let short_sha = truncate_chars(&entry.workspace_toml_sha256, 12);
            trusted_card = trusted_card.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(1.0))
                            .child(
                                div()
                                    .font_family("monospace")
                                    .text_size(ui_rem(11.0))
                                    .text_color(ct.text)
                                    .truncate()
                                    .child(entry.repo_root.clone()),
                            )
                            .child(
                                div()
                                    .font_family("monospace")
                                    .text_size(ui_rem(9.5))
                                    .text_color(muted)
                                    .child(format!("SHA-256: {short_sha}…")),
                            ),
                    )
                    .child(
                        Button::new(
                            ("manage-lc-revoke", idx),
                            i18n.msg_shared(WorkbenchKey::LaunchManageRevokeBtn),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .disabled(exiting)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            revoke_cb(
                                ManageLaunchConfigsAction::RevokeWorkspaceTrust(repo_path.clone()),
                                window,
                                cx,
                            );
                        }),
                    ),
            );
        }
    }

    let dismiss_cb = Rc::clone(on_action);
    let save_cb = Rc::clone(on_action);
    let close_cb = Rc::clone(on_action);
    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                "manage-lc-save-current-btn",
                i18n.msg_shared(WorkbenchKey::LaunchSaveCurrentBtn),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_MANAGE_LAUNCH_SAVE))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                save_cb(ManageLaunchConfigsAction::OpenSaveCurrent, window, cx);
            }),
        )
        .child(
            Button::new(
                "manage-lc-close-btn",
                i18n.msg_shared(WorkbenchKey::LaunchManageCloseBtn),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_MANAGE_LAUNCH_CLOSE))
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                close_cb(ManageLaunchConfigsAction::Close, window, cx);
            }),
        );

    Modal::new("pawsh-manage-launch-configs-modal", ct)
        .width(560.0)
        .max_height(600.0)
        .scrollable(true)
        .title(i18n.msg_shared(WorkbenchKey::LaunchManageTitle))
        .subtitle(i18n.msg_shared(WorkbenchKey::LaunchManageSubtitle))
        .icon(IconName::Layers)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(ManageLaunchConfigsAction::Close, window, cx);
        })
        .footer(footer)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(10.0))
                .child(configs_section)
                .child(Divider::horizontal(ct))
                .child(trusted_card),
        )
        .into_any_element()
}

/// Renders the compact **Launch Configs** section inside Core's `+ ▾` popover (works identically
/// with all plugins enabled AND under `--no-default-features`).
pub fn render_popover_launch_configs_section(
    configs: &[LaunchConfigSummary],
    exiting: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = *view.motion;
    let save_sink = Rc::clone(sink);
    let manage_sink = Rc::clone(sink);

    let header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(IconName::Layers, 12.0, theme.text_muted))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(WorkbenchKey::LaunchSectionHeader)),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(ui_rem(3.0))
                .child(
                    IconButton::new("popover-lc-save", IconName::Plus, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(12.0)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::LaunchSaveCurrentBtn))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            save_sink(HostAction::ClosePopover, window, cx);
                            save_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    CORE_CMD_SAVE_LAUNCH_CONFIG,
                                )),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("popover-lc-manage", IconName::Settings, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(12.0)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::LaunchManageBtn))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            manage_sink(HostAction::ClosePopover, window, cx);
                            manage_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    CORE_CMD_MANAGE_LAUNCH_CONFIGS,
                                )),
                                window,
                                cx,
                            );
                        }),
                ),
        );

    let mut section = div()
        .id("local-profiles-launch-configs-section")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(header);

    if configs.is_empty() {
        return section.into_any_element();
    }

    let mut list = div().w_full().flex().flex_col().gap(ui_rem(2.0));
    for (idx, cfg) in configs.iter().take(4).enumerate() {
        let open_sink = Rc::clone(sink);
        let cmd = cfg.launch_command_id();
        let is_repo = matches!(cfg.source, LaunchConfigSource::RepoWorkspace);
        let cli_hint = if let Some(ref root) = cfg.repo_root {
            format!("pawsh cli launch --repo {} -- {}", root.display(), cfg.name)
        } else {
            format!("pawsh cli launch {}", cfg.name)
        };
        let mut row = div()
            .id(("popover-launch-config-item", idx))
            .w_full()
            .px(ui_rem(8.0))
            .py(ui_rem(4.5))
            .rounded(ui_rem(6.0))
            .hover(|s| s.bg(theme.control_hover_bg))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(
                        render_icon(
                            if is_repo {
                                IconName::FolderOpen
                            } else {
                                IconName::Play
                            },
                            ICON_INLINE,
                            theme.accent,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(cfg.name.clone()),
                    ),
            )
            .child(if is_repo {
                Badge::new(
                    if cfg.trusted {
                        view.msg(WorkbenchKey::LaunchBadgeTrusted)
                    } else {
                        view.msg(WorkbenchKey::LaunchBadgeUntrusted)
                    },
                    comp,
                )
                .tone(if cfg.trusted {
                    Tone::Success
                } else {
                    Tone::Warning
                })
                .size(ControlSize::Xs)
                .into_any_element()
            } else {
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .child(view.fmt(WorkbenchKey::launch_tabs_panes_summary(
                        cfg.tab_count,
                        cfg.pane_count,
                    )))
                    .into_any_element()
            });
        if !exiting {
            row = row
                .cursor_pointer()
                .tooltip(TooltipView::for_text(cli_hint, comp, motion))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    open_sink(HostAction::ClosePopover, window, cx);
                    open_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                });
        }
        list = list.child(row);
    }

    section = section.child(list);
    section.into_any_element()
}
