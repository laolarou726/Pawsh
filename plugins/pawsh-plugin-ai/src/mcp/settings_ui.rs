//! Preferences -> AI Assistant -> Agent Mode & MCP Servers settings UI (`pawsh.ai`).
//!
//! Renders:
//! - Agent Mode `max_agent_steps` stepper (`1..=30`, default `10`) and `max_agent_timeout_secs`
//!   stepper + presets (`5..=600s`, default `60s`)
//! - MCP Server add/edit form (stdio & Streamable HTTP, OS Keychain-only auth token)
//! - Configured MCP server cards with Enable/Disable, Edit, Remove, "Test / Refresh Tools",
//!   error banners, and discovered tools list with per-tool `Ask` / `Deny` policy controls.

use crate::PLUGIN_ID;
use crate::agent::AiAgentKey;
use crate::config::{
    MAX_AGENT_STEPS, MAX_AGENT_TIMEOUT_SECS, MIN_AGENT_STEPS, MIN_AGENT_TIMEOUT_SECS,
};
use crate::mcp::{MIN_MCP_TIMEOUT_SECS, McpServerConfig, McpToolPolicy, McpTransportKind};
use crate::settings_tab::AiSettingsSnapshot;
use crate::state::{AiInputFocus, AiMessage};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ComponentTheme, ControlSize,
    Divider, IconButton, NumericStepper, SecretInput, SegmentedControl, SegmentedItem, TextInput,
    Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    DensityMetrics, FormField, HostActionSink, ICON_SM, IconName, MotionPolicy,
    WorkspaceRenderView, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Quick-select presets (in seconds) for the AI Agent max timeout control.
const AGENT_TIMEOUT_PRESETS_SECS: [u64; 6] = [15, 30, 60, 120, 300, 600];

/// Renders the **Agent Mode** card (`max_agent_steps` stepper `1..=30` and
/// `max_agent_timeout_secs` stepper + quick presets `5..=600s`).
pub fn render_agent_settings_card(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let max_steps = snap.config.max_agent_steps;
    let max_timeout = snap.config.effective_max_agent_timeout_secs();

    let mut timeout_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(
            NumericStepper::new(
                "ai-agent-max-timeout-stepper",
                format!("{max_timeout}s"),
                IconName::Minus,
                IconName::Plus,
                ct,
            )
            .size(ControlSize::Sm)
            .min_value_width(48.0)
            .can_decrement(max_timeout > MIN_AGENT_TIMEOUT_SECS)
            .can_increment(max_timeout < MAX_AGENT_TIMEOUT_SECS)
            .tooltips(
                view.msg(AiAgentKey::TooltipMaxAgentTimeoutDec),
                view.msg(AiAgentKey::TooltipMaxAgentTimeoutInc),
            )
            .motion(motion)
            .on_decrement(dispatch(sink, AiMessage::StepMaxAgentTimeout(-5)))
            .on_increment(dispatch(sink, AiMessage::StepMaxAgentTimeout(5))),
        );

    for preset in AGENT_TIMEOUT_PRESETS_SECS {
        timeout_row = timeout_row.child(
            Chip::new(
                SharedString::from(format!("ai-agent-timeout-preset-{preset}")),
                format!("{preset}s"),
                ct,
            )
            .active(max_timeout == preset)
            .bordered(true)
            .size(ControlSize::Xs)
            .tooltip(view.fmt(AiAgentKey::tooltip_max_agent_timeout_preset(preset)))
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SetMaxAgentTimeout(preset))),
        );
    }

    Card::new(ct)
        .gap(m.card_pad.min(12.0))
        .motion(motion)
        .child(
            FormField::new(view.msg(AiAgentKey::FieldMaxAgentSteps), ct)
                .description(view.msg(AiAgentKey::DescMaxAgentSteps))
                .child(
                    div().w_full().flex().items_center().child(
                        NumericStepper::new(
                            "ai-agent-max-steps-stepper",
                            max_steps.to_string(),
                            IconName::Minus,
                            IconName::Plus,
                            ct,
                        )
                        .size(ControlSize::Sm)
                        .min_value_width(36.0)
                        .can_decrement(max_steps > MIN_AGENT_STEPS)
                        .can_increment(max_steps < MAX_AGENT_STEPS)
                        .motion(motion)
                        .on_decrement(dispatch(sink, AiMessage::StepMaxAgentSteps(-1)))
                        .on_increment(dispatch(sink, AiMessage::StepMaxAgentSteps(1))),
                    ),
                ),
        )
        .child(Divider::horizontal(ct))
        .child(
            FormField::new(view.msg(AiAgentKey::FieldMaxAgentTimeout), ct)
                .description(view.msg(AiAgentKey::DescMaxAgentTimeout))
                .child(timeout_row),
        )
        .into_any_element()
}

/// Renders the **MCP Servers** configuration card in Preferences -> AI Assistant.
pub fn render_mcp_settings_card(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let mut card = Card::new(ct)
        .gap(m.card_pad.min(12.0))
        .motion(motion)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.5))
                .text_color(muted_color)
                .child(view.msg(AiAgentKey::McpOverview)),
        )
        .child(render_mcp_editor_form(snap, view, m, ct, motion, sink))
        .child(Divider::horizontal(ct));

    if snap.config.mcp_servers.is_empty() {
        card = card.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(muted_color)
                .child(view.msg(AiAgentKey::McpEmptyServers)),
        );
    } else {
        let mut servers_col = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(8.0));
        for (idx, server) in snap.config.mcp_servers.iter().enumerate() {
            servers_col = servers_col.child(render_mcp_server_item(
                idx,
                server,
                snap,
                &McpRenderCtx {
                    view,
                    density: m,
                    ct,
                    motion,
                    sink,
                },
            ));
        }
        card = card.child(servers_col);
    }

    card.into_any_element()
}

fn build_mcp_text_input(
    id: &'static str,
    focus: AiInputFocus,
    placeholder: SharedString,
    snap: &AiSettingsSnapshot,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> TextInput {
    let field = snap.inputs.field(focus);
    let sink_sel = Rc::clone(sink);
    TextInput::new(id, field.text().to_string(), ct)
        .placeholder(placeholder)
        .focused(snap.inputs.focused == Some(focus))
        .selection(field.selection_anchor(), field.cursor())
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(dispatch(sink, AiMessage::FocusInput(Some(focus))))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sink_sel(
                ACTIONS.message(AiMessage::SetSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        })
}

fn render_mcp_editor_form(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let transport = snap.mcp_ui.editor_transport;
    let is_editing = snap.mcp_ui.editing_server_id.is_some();
    let sink_tr = Rc::clone(sink);

    let transport_seg = SegmentedControl::new(
        "ai-mcp-transport-seg",
        vec![
            SegmentedItem::new(view.msg(AiAgentKey::McpTransportStdio)),
            SegmentedItem::new(view.msg(AiAgentKey::McpTransportHttp)),
        ],
        usize::from(transport == McpTransportKind::StreamableHttp),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let next = if idx == 1 {
            McpTransportKind::StreamableHttp
        } else {
            McpTransportKind::Stdio
        };
        sink_tr(
            ACTIONS.message(AiMessage::McpSetEditorTransport(next)),
            window,
            cx,
        );
    });

    let mut form = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap + 2.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(transport_seg)
                .child(
                    NumericStepper::new(
                        "ai-mcp-timeout-stepper",
                        format!("{}s", snap.mcp_ui.editor_timeout_secs),
                        IconName::Minus,
                        IconName::Plus,
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .min_value_width(42.0)
                    .can_decrement(snap.mcp_ui.editor_timeout_secs > MIN_MCP_TIMEOUT_SECS)
                    .can_increment(snap.mcp_ui.editor_timeout_secs < 180)
                    .motion(motion)
                    .on_decrement(dispatch(sink, AiMessage::McpStepEditorTimeout(-5)))
                    .on_increment(dispatch(sink, AiMessage::McpStepEditorTimeout(5))),
                ),
        )
        .child(
            FormField::new(view.msg(AiAgentKey::McpFieldName), ct).child(build_mcp_text_input(
                "ai-mcp-name-input",
                AiInputFocus::McpServerName,
                view.msg(AiAgentKey::McpPlaceholderName),
                snap,
                ct,
                motion,
                sink,
            )),
        );

    match transport {
        McpTransportKind::Stdio => {
            let cmd_browse_sink = Rc::clone(sink);
            let cmd_row = pawsh_ui::browse_file_input_row(
                "ai-mcp-cmd",
                build_mcp_text_input(
                    "ai-mcp-cmd-input",
                    AiInputFocus::McpServerCommand,
                    view.msg(AiAgentKey::McpPlaceholderCommand),
                    snap,
                    ct,
                    motion,
                    sink,
                ),
                None,
                view.i18n.as_ref(),
                ct,
                move |chosen, window, cx| {
                    cmd_browse_sink(
                        ACTIONS.message(AiMessage::SetInputText {
                            focus: AiInputFocus::McpServerCommand,
                            text: chosen,
                        }),
                        window,
                        cx,
                    );
                },
            )
            .size(ControlSize::Sm)
            .motion(motion);

            form = form
                .child(FormField::new(view.msg(AiAgentKey::McpFieldCommand), ct).child(cmd_row))
                .child(
                    FormField::new(view.msg(AiAgentKey::McpFieldArgs), ct).child(
                        build_mcp_text_input(
                            "ai-mcp-args-input",
                            AiInputFocus::McpServerArgs,
                            view.msg(AiAgentKey::McpPlaceholderArgs),
                            snap,
                            ct,
                            motion,
                            sink,
                        ),
                    ),
                )
                .child(FormField::new(view.msg(AiAgentKey::McpFieldEnv), ct).child(
                    build_mcp_text_input(
                        "ai-mcp-env-input",
                        AiInputFocus::McpServerEnv,
                        view.msg(AiAgentKey::McpPlaceholderEnv),
                        snap,
                        ct,
                        motion,
                        sink,
                    ),
                ));
        }
        McpTransportKind::StreamableHttp => {
            let tok_field = &snap.inputs.mcp_auth_token;
            let sink_tok = Rc::clone(sink);
            let secret_input = SecretInput::new(
                "ai-mcp-auth-token-input",
                tok_field.text().to_string(),
                snap.inputs.mcp_reveal_auth_token,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .placeholder(view.msg(AiAgentKey::McpPlaceholderAuthToken))
            .focused(snap.inputs.focused == Some(AiInputFocus::McpServerAuthToken))
            .selection(tok_field.selection_anchor(), tok_field.cursor())
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(dispatch(
                sink,
                AiMessage::FocusInput(Some(AiInputFocus::McpServerAuthToken)),
            ))
            .on_toggle_reveal(dispatch(sink, AiMessage::McpToggleRevealAuthToken))
            .on_selection_change(move |anchor, cursor, window, cx| {
                sink_tok(
                    ACTIONS.message(AiMessage::SetSelection {
                        focus: AiInputFocus::McpServerAuthToken,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            });

            form = form
                .child(FormField::new(view.msg(AiAgentKey::McpFieldUrl), ct).child(
                    build_mcp_text_input(
                        "ai-mcp-url-input",
                        AiInputFocus::McpServerUrl,
                        view.msg(AiAgentKey::McpPlaceholderUrl),
                        snap,
                        ct,
                        motion,
                        sink,
                    ),
                ))
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_end()
                        .flex_wrap()
                        .gap(ui_rem(8.0))
                        .child(div().flex_1().min_w(ui_rem(140.0)).child(
                            FormField::new(view.msg(AiAgentKey::McpFieldAuthHeader), ct).child(
                                build_mcp_text_input(
                                    "ai-mcp-auth-header-input",
                                    AiInputFocus::McpServerAuthHeader,
                                    SharedString::from("Authorization"),
                                    snap,
                                    ct,
                                    motion,
                                    sink,
                                ),
                            ),
                        ))
                        .child(
                            div().pb(ui_rem(4.0)).child(
                                Checkbox::new(
                                    "ai-mcp-bearer-chk",
                                    snap.mcp_ui.editor_use_bearer,
                                    IconName::Check,
                                    ct,
                                )
                                .label("Bearer")
                                .motion(motion)
                                .on_toggle(dispatch(sink, AiMessage::McpToggleEditorBearer)),
                            ),
                        ),
                )
                .child(
                    FormField::new(view.msg(AiAgentKey::McpFieldAuthToken), ct).child(secret_input),
                );
        }
    }

    if let Some(err) = &snap.inputs.mcp_error {
        form = form.child(
            Banner::new("ai-mcp-editor-error", err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let save_label = if is_editing {
        view.msg(AiAgentKey::McpActionSaveServer)
    } else {
        view.msg(AiAgentKey::McpActionAddServer)
    };
    let mut action_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new("ai-mcp-btn-save", save_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Plus)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::McpSaveServer)),
        );
    if is_editing {
        action_row = action_row.child(
            Button::new(
                "ai-mcp-btn-cancel-edit",
                view.msg(AiAgentKey::McpActionCancelEdit),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::McpCancelEditServer)),
        );
    }

    form.child(action_row).into_any_element()
}

struct McpRenderCtx<'a> {
    view: &'a WorkspaceRenderView<'a>,
    density: &'a DensityMetrics,
    ct: &'a ComponentTheme,
    motion: MotionPolicy,
    sink: &'a HostActionSink,
}

fn render_mcp_server_item(
    idx: usize,
    server: &McpServerConfig,
    snap: &AiSettingsSnapshot,
    rcx: &McpRenderCtx<'_>,
) -> AnyElement {
    let view = rcx.view;
    let m = rcx.density;
    let ct = rcx.ct;
    let motion = rcx.motion;
    let sink = rcx.sink;
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };
    let is_testing = snap.mcp_ui.testing_servers.contains(&server.id);
    let has_secret = snap
        .mcp_ui
        .server_has_auth_secret
        .get(&server.id)
        .copied()
        .unwrap_or(false);
    let server_err = snap.mcp_ui.server_errors.get(&server.id);
    let discovered = snap.mcp_ui.discovered_tools.get(&server.id);

    let transport_label = match server.transport {
        McpTransportKind::Stdio => view.msg(AiAgentKey::McpTransportStdio),
        McpTransportKind::StreamableHttp => view.msg(AiAgentKey::McpTransportHttp),
    };
    let status_badge = if server.enabled {
        Badge::new(view.msg(AiAgentKey::McpBadgeEnabled), ct)
            .tone(Tone::Success)
            .size(ControlSize::Xs)
    } else {
        Badge::new(view.msg(AiAgentKey::McpBadgeDisabled), ct)
            .tone(Tone::Neutral)
            .size(ControlSize::Xs)
    };

    let mut header_left = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            div()
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(server.name.clone()),
        )
        .child(
            Badge::new(transport_label, ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        )
        .child(status_badge);

    if server.transport == McpTransportKind::StreamableHttp && has_secret {
        header_left = header_left.child(
            Badge::new(view.msg(AiAgentKey::McpBadgeAuthStored), ct)
                .tone(Tone::Success)
                .size(ControlSize::Xs),
        );
    }

    let header_actions = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(ui_rem(3.0))
        .child(
            Checkbox::new(
                SharedString::from(format!("ai-mcp-en-{idx}")),
                server.enabled,
                IconName::Check,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                AiMessage::McpToggleServerEnabled(server.id.clone()),
            )),
        )
        .child(
            IconButton::new(
                SharedString::from(format!("ai-mcp-edit-{idx}")),
                IconName::Edit,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .icon_size(ICON_SM)
            .box_size(22.0)
            .tooltip(view.msg(AiAgentKey::McpActionEdit))
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::McpEditServer(server.id.clone()))),
        )
        .child(
            IconButton::new(
                SharedString::from(format!("ai-mcp-del-{idx}")),
                IconName::Trash,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .icon_size(ICON_SM)
            .box_size(22.0)
            .tooltip(view.msg(AiAgentKey::McpActionDelete))
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::McpDeleteServer(server.id.clone()),
            )),
        );

    let test_label = if is_testing {
        view.msg(AiAgentKey::McpStatusTesting)
    } else {
        view.msg(AiAgentKey::McpActionTestRefresh)
    };
    let mut controls_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                SharedString::from(format!("ai-mcp-test-{idx}")),
                test_label,
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .disabled(is_testing)
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::McpRefreshServerTools(server.id.clone()),
            )),
        );

    if server.transport == McpTransportKind::StreamableHttp && has_secret {
        controls_row = controls_row.child(
            Button::new(
                SharedString::from(format!("ai-mcp-clear-sec-{idx}")),
                view.msg(AiAgentKey::McpActionClearSecret),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Key)
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::McpClearServerAuthSecret(server.id.clone()),
            )),
        );
    }

    let mut box_el = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .p(ui_rem(m.card_pad.min(10.0)))
        .rounded(ui_rem(m.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(border_col)
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(header_left)
                .child(header_actions),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.5))
                .font_family("monospace")
                .text_color(muted_color)
                .truncate()
                .child(server.target_summary()),
        )
        .child(controls_row);

    if let Some(err) = server_err {
        box_el = box_el.child(
            Banner::new(
                SharedString::from(format!("ai-mcp-srv-err-{idx}")),
                err.clone(),
                ct,
            )
            .tone(Tone::Danger)
            .motion(motion),
        );
    }

    if let Some(tools) = discovered
        && !tools.is_empty()
    {
        let mut tool_rows = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0));
        for (tidx, tool) in tools.iter().enumerate() {
            let policy = server.policy_for_tool(&tool.name);
            let sink_pol = Rc::clone(sink);
            let sid_pol = server.id.clone();
            let tname_pol = tool.name.clone();
            let policy_seg = SegmentedControl::new(
                SharedString::from(format!("ai-mcp-pol-{idx}-{tidx}")),
                vec![
                    SegmentedItem::new(view.msg(AiAgentKey::McpPolicyAsk)),
                    SegmentedItem::new(view.msg(AiAgentKey::McpPolicyDeny)),
                ],
                usize::from(policy == McpToolPolicy::Deny),
                ct,
            )
            .size(ControlSize::Xs)
            .compact()
            .motion(motion)
            .on_change(move |sel, window, cx| {
                let next = if sel == 1 {
                    McpToolPolicy::Deny
                } else {
                    McpToolPolicy::Ask
                };
                sink_pol(
                    ACTIONS.message(AiMessage::McpSetToolPolicy {
                        server_id: sid_pol.clone(),
                        tool_name: tname_pol.clone(),
                        policy: next,
                    }),
                    window,
                    cx,
                );
            });

            tool_rows = tool_rows.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(6.0))
                    .py(ui_rem(4.0))
                    .rounded(ui_rem(m.radius_sm))
                    .bg(ct.surface)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(1.0))
                            .child(
                                div()
                                    .text_size(ui_rem(11.0))
                                    .font_family("monospace")
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .truncate()
                                    .child(tool.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(ui_rem(10.0))
                                    .text_color(muted_color)
                                    .truncate()
                                    .child(tool.description.clone()),
                            ),
                    )
                    .child(div().flex_shrink_0().child(policy_seg)),
            );
        }

        box_el = box_el
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(muted_color)
                    .child(view.fmt(AiAgentKey::mcp_tools_discovered(tools.len()))),
            )
            .child(
                div()
                    .id(SharedString::from(format!("ai-mcp-tools-scroll-{idx}")))
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .max_h(ui_rem(160.0))
                    .overflow_y_scroll()
                    .child(tool_rows)
                    .smooth_scroll(),
            );
    }

    box_el.into_any_element()
}
