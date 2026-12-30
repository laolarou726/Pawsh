//! Preferences -> Recorder settings tab UI for `pawsh.recorder`.

use crate::ACTIONS;
use crate::config::{AutoLogFormat, ExportScopeConfig, RecorderConfig};
use crate::i18n::RecorderKey;
use crate::state::{
    RecorderFeedback, RecorderInputFocus, RecorderInputs, RecorderMessage, RecorderState,
};
use crate::template::{TemplateContext, render_filename_template};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use jiff::Timestamp;
use pawsh_plugin_api::{SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_term::ExportFormat;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ComponentTheme, ControlSize, Elevation,
    FormField, GroupRowPosition, IconButton, SectionHeader, SegmentedControl, SegmentedItem,
    SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, IconName, MotionPolicy, WorkspaceRenderView, labeled_input, render_icon,
};
use std::rc::Rc;

/// Sub-menu slug for Transcript Export & Filename Templates.
pub const SUB_EXPORT: &str = "export";
/// Sub-menu slug for Auto-Logging & Per-Host Policies.
pub const SUB_AUTO_LOGGING: &str = "auto_logging";
/// Sub-menu slug for Secret Redaction & Asciinema Recording.
pub const SUB_REDACTION: &str = "redaction";

/// Snapshot captured outside the lock before building GPUI settings elements.
pub struct SettingsRenderSnapshot {
    pub config: RecorderConfig,
    pub inputs: RecorderInputs,
    pub feedback: Option<RecorderFeedback>,
    pub active_session_recording: bool,
    pub active_session_paused: bool,
}

impl SettingsRenderSnapshot {
    pub fn capture(state: &RecorderState, view: &WorkspaceRenderView<'_>) -> Self {
        let (rec, paused) = view
            .active_session
            .and_then(|s| state.recording_badge(s.id))
            .map_or((false, false), |b| {
                (
                    true,
                    b.phase == crate::session_recorder::RecordingPhase::Paused,
                )
            });
        Self {
            config: state.config.clone(),
            inputs: state.inputs.clone(),
            feedback: state.feedback.clone(),
            active_session_recording: rec,
            active_session_paused: paused,
        }
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: RecorderMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

fn build_text_field(
    id: &'static str,
    focus: RecorderInputFocus,
    inputs: &RecorderInputs,
    placeholder: impl Into<SharedString>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> TextInput {
    let field = inputs.field(focus);
    let sink_sel = Rc::clone(sink);
    TextInput::new(id, field.text().to_string(), ct)
        .placeholder(placeholder)
        .focused(inputs.focused == Some(focus))
        .selection(field.selection_anchor(), field.cursor())
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(dispatch(sink, RecorderMessage::FocusInput(Some(focus))))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sink_sel(
                ACTIONS.message(RecorderMessage::SetSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        })
}

/// Builds macOS-style secondary sub-menu topics for the `Recorder` tab.
#[must_use]
pub fn build_sub_sections(
    cfg: &RecorderConfig,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let scope_badge = match cfg.default_export_scope {
        ExportScopeConfig::All => view.msg(RecorderKey::ScopeAll).to_string(),
        ExportScopeConfig::Viewport => view.msg(RecorderKey::ScopeViewport).to_string(),
    };

    let enabled_policies = cfg.per_host_policies.iter().filter(|p| p.enabled).count();
    let (autolog_badge, autolog_tone) = if cfg.auto_log_all {
        (
            view.msg(RecorderKey::OverviewAutologAll).to_string(),
            SettingsBadgeTone::Success,
        )
    } else if enabled_policies > 0 {
        (
            view.fmt(RecorderKey::overview_autolog_hosts(enabled_policies))
                .to_string(),
            SettingsBadgeTone::Accent,
        )
    } else {
        (
            view.msg(RecorderKey::OverviewAutologOff).to_string(),
            SettingsBadgeTone::Neutral,
        )
    };

    let (redact_badge, redact_tone) = if cfg.redact_secrets {
        (
            view.msg(RecorderKey::OverviewRedactionOn).to_string(),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.msg(RecorderKey::OverviewRedactionOff).to_string(),
            SettingsBadgeTone::Warning,
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_EXPORT,
            RecorderKey::SubExportTitle.key(),
            RecorderKey::SubExportDesc.key(),
        )
        .with_icon_path(IconName::FileOutput.asset_path())
        .with_badge(scope_badge, SettingsBadgeTone::Neutral)
        .with_keywords([
            RecorderKey::FieldExportDir.key(),
            RecorderKey::FieldExportTemplate.key(),
            RecorderKey::FieldCastTemplate.key(),
            RecorderKey::FieldLogTemplate.key(),
            RecorderKey::FieldDefaultScope.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_AUTO_LOGGING,
            RecorderKey::SubAutoLoggingTitle.key(),
            RecorderKey::SubAutoLoggingDesc.key(),
        )
        .with_icon_path(IconName::FileText.asset_path())
        .with_badge(autolog_badge, autolog_tone)
        .with_keywords([
            RecorderKey::ToggleAutoLogAll.key(),
            RecorderKey::ToggleTimestamps.key(),
            RecorderKey::FieldLogFormat.key(),
            RecorderKey::SectionHostPolicies.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_REDACTION,
            RecorderKey::SubRedactionTitle.key(),
            RecorderKey::SubRedactionDesc.key(),
        )
        .with_icon_path(IconName::ShieldCheck.asset_path())
        .with_badge(redact_badge, redact_tone)
        .with_keywords([
            RecorderKey::ToggleRedactSecrets.key(),
            RecorderKey::FieldIdleLimit.key(),
            RecorderKey::ToggleRecordInput.key(),
            "asciinema",
            ".cast",
            "redact",
        ]),
    ]
}

/// Renders the compact Level-1 status summary card + quick Record/Replay buttons above
/// `Recorder` sub-menu rows.
pub fn render_overview_header(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;

    let (state_label, state_tone) = if snap.active_session_recording {
        if snap.active_session_paused {
            (view.msg(RecorderKey::OverviewStatePaused), Tone::Warning)
        } else {
            (view.msg(RecorderKey::OverviewStateRecording), Tone::Danger)
        }
    } else {
        (view.msg(RecorderKey::OverviewStateIdle), Tone::Neutral)
    };

    let enabled_policies = cfg.per_host_policies.iter().filter(|p| p.enabled).count();
    let (autolog_label, autolog_tone) = if cfg.auto_log_all {
        (view.msg(RecorderKey::OverviewAutologAll), Tone::Success)
    } else if enabled_policies > 0 {
        (
            view.fmt(RecorderKey::overview_autolog_hosts(enabled_policies)),
            Tone::Accent,
        )
    } else {
        (view.msg(RecorderKey::OverviewAutologOff), Tone::Neutral)
    };

    let (redact_label, redact_tone) = if cfg.redact_secrets {
        (view.msg(RecorderKey::OverviewRedactionOn), Tone::Success)
    } else {
        (view.msg(RecorderKey::OverviewRedactionOff), Tone::Warning)
    };

    let rec_btn_label = if snap.active_session_recording {
        view.msg(RecorderKey::ActionStopRec)
    } else {
        view.msg(RecorderKey::ActionStartRec)
    };
    let mut quick_actions = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            Button::new("recorder-overview-btn-toggle-rec", rec_btn_label, ct)
                .variant(if snap.active_session_recording {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Primary
                })
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::ToggleRecordingActive)),
        );
    if snap.active_session_recording {
        let pause_label = if snap.active_session_paused {
            view.msg(RecorderKey::ActionResumeRec)
        } else {
            view.msg(RecorderKey::ActionPauseRec)
        };
        quick_actions = quick_actions.child(
            Button::new("recorder-overview-btn-pause-rec", pause_label, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::TogglePauseRecordingActive)),
        );
    }
    quick_actions = quick_actions.child(
        Button::new(
            "recorder-overview-btn-open-replay",
            view.msg(RecorderKey::ActionOpenReplay),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::Play)
        .motion(motion)
        .on_click(dispatch(sink, RecorderMessage::OpenReplayOverlay)),
    );

    let card = Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(12.0)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(render_icon(
                            IconName::CircleDot,
                            15.0,
                            if snap.active_session_recording {
                                ct.danger
                            } else {
                                ct.accent
                            },
                        ))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(view.msg(RecorderKey::SettingsTitle)),
                        ),
                )
                .child(
                    Badge::new(state_label, ct)
                        .tone(state_tone)
                        .size(ControlSize::Sm),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(autolog_label, ct)
                        .tone(autolog_tone)
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(redact_label, ct)
                        .tone(redact_tone)
                        .size(ControlSize::Xs),
                ),
        )
        .child(quick_actions);

    let mut root = div().w_full().flex().flex_col().gap(ui_rem(8.0));
    if let Some(banner) = render_feedback_banner(snap, view, sink) {
        root = root.child(banner);
    }
    root.child(card).into_any_element()
}

/// Renders a single drilled-in `Recorder` sub-section in Sub-Menu mode.
pub fn render_settings_sub_section(
    sub_section_id: &str,
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0));
    if let Some(banner) = render_feedback_banner(snap, view, sink) {
        root = root.child(banner);
    }

    match sub_section_id {
        SUB_EXPORT => root
            .child(render_export_quick_bar(view, sink))
            .child(render_export_section(snap, view, sink))
            .into_any_element(),
        SUB_AUTO_LOGGING => root
            .child(render_autolog_section(snap, view, sink))
            .into_any_element(),
        SUB_REDACTION => root
            .child(render_redaction_section(snap, view, sink))
            .child(render_recording_section(snap, view, sink))
            .child(render_reset_footer(view, sink))
            .into_any_element(),
        _ => render_settings_tab(snap, view, sink),
    }
}

fn render_feedback_banner(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let fb = snap.feedback.as_ref()?;
    let (msg, tone) = match fb {
        RecorderFeedback::Success(m) => (m.clone(), Tone::Success),
        RecorderFeedback::Error(m) => (m.clone(), Tone::Danger),
    };
    Some(
        Banner::new("recorder-settings-feedback", msg, ct)
            .tone(tone)
            .motion(motion)
            .dismiss(
                IconName::Close,
                dispatch(sink, RecorderMessage::DismissFeedback),
            )
            .into_any_element(),
    )
}

fn render_export_quick_bar(view: &WorkspaceRenderView<'_>, sink: &HostActionSink) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "recorder-btn-export-txt",
                view.msg(RecorderKey::ActionExportText),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileText)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::PlainText),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-ans",
                view.msg(RecorderKey::ActionExportAnsi),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Terminal)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::RawAnsi),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-html",
                view.msg(RecorderKey::ActionExportHtml),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileCode)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::StyledHtml),
            )),
        )
        .into_any_element()
}

pub fn render_settings_tab(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0));

    if let Some(banner) = render_feedback_banner(snap, view, sink) {
        root = root.child(banner);
    }

    root.child(render_action_bar(snap, view, sink))
        .child(render_export_section(snap, view, sink))
        .child(render_autolog_section(snap, view, sink))
        .child(render_redaction_section(snap, view, sink))
        .child(render_recording_section(snap, view, sink))
        .child(render_reset_footer(view, sink))
        .into_any_element()
}

fn render_action_bar(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let rec_btn_label = if snap.active_session_recording {
        view.msg(RecorderKey::ActionStopRec)
    } else {
        view.msg(RecorderKey::ActionStartRec)
    };
    let mut action_bar = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new("recorder-btn-toggle-rec", rec_btn_label, ct)
                .variant(if snap.active_session_recording {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Primary
                })
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::ToggleRecordingActive)),
        );

    if snap.active_session_recording {
        let pause_label = if snap.active_session_paused {
            view.msg(RecorderKey::ActionResumeRec)
        } else {
            view.msg(RecorderKey::ActionPauseRec)
        };
        action_bar = action_bar.child(
            Button::new("recorder-btn-pause-rec", pause_label, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::TogglePauseRecordingActive)),
        );
    }

    action_bar
        .child(
            Button::new(
                "recorder-btn-open-replay",
                view.msg(RecorderKey::ActionOpenReplay),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Play)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::OpenReplayOverlay)),
        )
        .child(
            Button::new(
                "recorder-btn-export-txt",
                view.msg(RecorderKey::ActionExportText),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::FileText)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::PlainText),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-ans",
                view.msg(RecorderKey::ActionExportAnsi),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Terminal)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::RawAnsi),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-html",
                view.msg(RecorderKey::ActionExportHtml),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::FileCode)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::StyledHtml),
            )),
        )
        .into_any_element()
}

fn render_export_section(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;
    let sample_ctx = TemplateContext::new("prod-web-01", "deploy", "SSH Web", Timestamp::now());
    let export_preview =
        render_filename_template(&cfg.export_filename_template, &sample_ctx, Some("html"));

    let scope_idx = match cfg.default_export_scope {
        ExportScopeConfig::All => 0,
        ExportScopeConfig::Viewport => 1,
    };
    let sink_scope = Rc::clone(sink);

    let sink_export_browse = Rc::clone(sink);
    let export_dir_row = pawsh_ui::browse_dir_input_row(
        "recorder-input-export-dir",
        build_text_field(
            "recorder-input-export-dir",
            RecorderInputFocus::ExportDir,
            &snap.inputs,
            view.msg(RecorderKey::PlaceholderExportDir),
            ct,
            motion,
            sink,
        ),
        None,
        view.i18n.as_ref(),
        ct,
        move |chosen, window, cx| {
            sink_export_browse(
                ACTIONS.message(RecorderMessage::SetInputText {
                    focus: RecorderInputFocus::ExportDir,
                    text: chosen,
                }),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let export_card = Card::new(ct)
        .gap(10.0)
        .motion(motion)
        .child(FormField::new(view.msg(RecorderKey::FieldExportDir), ct).child(export_dir_row))
        .child(labeled_input(
            view.msg(RecorderKey::FieldExportTemplate),
            build_text_field(
                "recorder-input-export-tpl",
                RecorderInputFocus::ExportTemplate,
                &snap.inputs,
                SharedString::new_static("{host}_{date}_{time}"),
                ct,
                motion,
                sink,
            ),
            ct,
        ))
        .child(labeled_input(
            view.msg(RecorderKey::FieldCastTemplate),
            build_text_field(
                "recorder-input-cast-tpl",
                RecorderInputFocus::CastTemplate,
                &snap.inputs,
                SharedString::new_static("{host}_{timestamp}.cast"),
                ct,
                motion,
                sink,
            ),
            ct,
        ))
        .child(labeled_input(
            view.msg(RecorderKey::FieldLogTemplate),
            build_text_field(
                "recorder-input-log-tpl",
                RecorderInputFocus::LogTemplate,
                &snap.inputs,
                SharedString::new_static("{host}_{date}.log"),
                ct,
                motion,
                sink,
            ),
            ct,
        ))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .child(view.fmt(RecorderKey::hint_template_vars(
                            "{host}, {user}, {session}, {date}, {time}, {timestamp}",
                        ))),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(ct.accent)
                        .child(view.fmt(RecorderKey::hint_template_preview(&export_preview))),
                ),
        )
        .child(
            FormField::new(view.msg(RecorderKey::FieldDefaultScope), ct).child(
                SegmentedControl::new(
                    "recorder-scope-seg",
                    vec![
                        SegmentedItem::new(view.msg(RecorderKey::ScopeAll)),
                        SegmentedItem::new(view.msg(RecorderKey::ScopeViewport)),
                    ],
                    scope_idx,
                    ct,
                )
                .size(ControlSize::Sm)
                .motion(motion)
                .on_change(move |idx, window, cx| {
                    let scope = if idx == 0 {
                        ExportScopeConfig::All
                    } else {
                        ExportScopeConfig::Viewport
                    };
                    sink_scope(
                        ACTIONS.message(RecorderMessage::SetDefaultScope(scope)),
                        window,
                        cx,
                    );
                }),
            ),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(view.msg(RecorderKey::SectionExport), ct))
        .child(export_card)
        .into_any_element()
}

fn render_autolog_section(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;
    let fmt_idx = match cfg.auto_log_format {
        AutoLogFormat::PlainText => 0,
        AutoLogFormat::RawAnsi => 1,
    };
    let sink_fmt = Rc::clone(sink);

    let mut policies_list = div().w_full().flex().flex_col().gap(ui_rem(6.0));
    if cfg.per_host_policies.is_empty() {
        policies_list = policies_list.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(RecorderKey::PolicyEmpty)),
        );
    } else {
        for (idx, pol) in cfg.per_host_policies.iter().enumerate() {
            let status_label = if pol.enabled {
                view.msg(RecorderKey::PolicyEnabled)
            } else {
                view.msg(RecorderKey::PolicyDisabled)
            };
            policies_list = policies_list.child(
                div()
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(ct.control_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
                            .font_family("monospace")
                            .text_color(ct.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(pol.host_pattern.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                Chip::new(
                                    SharedString::from(format!("recorder-pol-toggle-{idx}")),
                                    status_label,
                                    ct,
                                )
                                .active(pol.enabled)
                                .bordered(true)
                                .motion(motion)
                                .on_click(dispatch(sink, RecorderMessage::ToggleHostPolicy(idx))),
                            )
                            .child(
                                IconButton::new(
                                    SharedString::from(format!("recorder-pol-del-{idx}")),
                                    IconName::Trash,
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .icon_size(13.0)
                                .box_size(24.0)
                                .motion(motion)
                                .on_click(dispatch(sink, RecorderMessage::RemoveHostPolicy(idx))),
                            ),
                    ),
            );
        }
    }

    let autolog_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "recorder-toggle-autolog",
                view.msg(RecorderKey::ToggleAutoLogAll),
                cfg.auto_log_all,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch(sink, RecorderMessage::ToggleAutoLogAll)),
        )
        .child(
            ToggleRow::new(
                "recorder-toggle-timestamps",
                view.msg(RecorderKey::ToggleTimestamps),
                cfg.auto_log_timestamps,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .subtitle(view.msg(RecorderKey::ToggleTimestampsDesc))
            .motion(motion)
            .on_toggle(dispatch(sink, RecorderMessage::ToggleAutoLogTimestamps)),
        )
        .child(
            SettingRow::new(
                "recorder-log-format-row",
                view.msg(RecorderKey::FieldLogFormat),
                ct,
            )
            .control(
                SegmentedControl::new(
                    "recorder-log-format-seg",
                    vec![
                        SegmentedItem::new(view.msg(RecorderKey::FormatPlain)),
                        SegmentedItem::new(view.msg(RecorderKey::FormatAnsi)),
                    ],
                    fmt_idx,
                    ct,
                )
                .size(ControlSize::Sm)
                .compact()
                .motion(motion)
                .on_change(move |idx, window, cx| {
                    let fmt = if idx == 0 {
                        AutoLogFormat::PlainText
                    } else {
                        AutoLogFormat::RawAnsi
                    };
                    sink_fmt(
                        ACTIONS.message(RecorderMessage::SetAutoLogFormat(fmt)),
                        window,
                        cx,
                    );
                }),
            )
            .motion(motion),
        );

    let policies_card = Card::new(ct)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .child(view.msg(RecorderKey::SectionHostPolicies)),
        )
        .child(policies_list)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(build_text_field(
                    "recorder-input-new-host",
                    RecorderInputFocus::NewHostPattern,
                    &snap.inputs,
                    view.msg(RecorderKey::PlaceholderHostPattern),
                    ct,
                    motion,
                    sink,
                )))
                .child(
                    Button::new(
                        "recorder-btn-add-policy",
                        view.msg(RecorderKey::ActionAddPolicy),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Plus)
                    .motion(motion)
                    .on_click(dispatch(sink, RecorderMessage::AddHostPolicy)),
                ),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(RecorderKey::SectionAutolog),
            ct,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(autolog_group)
                .child(policies_card),
        )
        .into_any_element()
}

fn render_redaction_section(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;

    let mut custom_list = div().w_full().flex().flex_col().gap(ui_rem(4.0));
    if cfg.custom_redaction_patterns.is_empty() {
        custom_list = custom_list.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(RecorderKey::RedactionCustomEmpty)),
        );
    } else {
        for (idx, pat) in cfg.custom_redaction_patterns.iter().enumerate() {
            custom_list = custom_list.child(
                div()
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(5.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(ct.control_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.5))
                            .font_family("monospace")
                            .text_color(ct.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(pat.clone()),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            IconButton::new(
                                SharedString::from(format!("recorder-regex-del-{idx}")),
                                IconName::Trash,
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .icon_size(13.0)
                            .box_size(22.0)
                            .motion(motion)
                            .on_click(dispatch(sink, RecorderMessage::RemoveCustomRegex(idx))),
                        ),
                    ),
            );
        }
    }

    let dm = ct.metrics;
    let redaction_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "recorder-toggle-redact",
                view.msg(RecorderKey::ToggleRedactSecrets),
                cfg.redact_secrets,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .subtitle(view.msg(RecorderKey::ToggleRedactSecretsDesc))
            .motion(motion)
            .on_toggle(dispatch(sink, RecorderMessage::ToggleRedactSecrets)),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(dm.row_pad_x))
                .py(ui_rem(dm.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(custom_list)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(div().flex_1().min_w(ui_rem(0.0)).child(build_text_field(
                            "recorder-input-new-regex",
                            RecorderInputFocus::NewCustomRegex,
                            &snap.inputs,
                            view.msg(RecorderKey::PlaceholderCustomRegex),
                            ct,
                            motion,
                            sink,
                        )))
                        .child(
                            Button::new(
                                "recorder-btn-add-regex",
                                view.msg(RecorderKey::ActionAddPattern),
                                ct,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Plus)
                            .motion(motion)
                            .on_click(dispatch(sink, RecorderMessage::AddCustomRegex)),
                        ),
                ),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(RecorderKey::SectionRedaction),
            ct,
        ))
        .child(redaction_group)
        .into_any_element()
}

fn render_recording_section(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;

    let idle_presets: &[(Option<f64>, RecorderKey)] = &[
        (None, RecorderKey::IdleOff),
        (Some(1.0), RecorderKey::Idle1s),
        (Some(2.0), RecorderKey::Idle2s),
        (Some(5.0), RecorderKey::Idle5s),
    ];
    let mut idle_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for (idx, &(val, key)) in idle_presets.iter().enumerate() {
        let active = match (cfg.idle_time_limit_secs, val) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 0.05,
            _ => false,
        };
        idle_chips = idle_chips.child(
            Chip::new(
                SharedString::from(format!("recorder-idle-{idx}")),
                view.msg(key),
                ct,
            )
            .active(active)
            .bordered(true)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::SetIdleTimeLimit(val))),
        );
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(RecorderKey::SectionRecording),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "recorder-idle-limit-row",
                        view.msg(RecorderKey::FieldIdleLimit),
                        ct,
                    )
                    .stacked(true)
                    .control(idle_chips)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "recorder-toggle-record-input",
                        view.msg(RecorderKey::ToggleRecordInput),
                        cfg.record_input,
                        ct,
                    )
                    .group_position(GroupRowPosition::Last)
                    .subtitle(view.msg(RecorderKey::ToggleRecordInputDesc))
                    .motion(motion)
                    .on_toggle(dispatch(sink, RecorderMessage::ToggleRecordInput)),
                ),
        )
        .into_any_element()
}

fn render_reset_footer(view: &WorkspaceRenderView<'_>, sink: &HostActionSink) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    div()
        .w_full()
        .flex()
        .justify_end()
        .child(
            Button::new(
                "recorder-btn-reset",
                view.msg(RecorderKey::ActionResetDefaults),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::ResetDefaults)),
        )
        .into_any_element()
}
