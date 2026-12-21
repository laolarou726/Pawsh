//! Preferences -> Recorder settings tab UI for `pawsh.recorder`.

use crate::PLUGIN_ID;
use crate::config::{AutoLogFormat, ExportScopeConfig, RecorderConfig};
use crate::state::{
    RecorderFeedback, RecorderInputFocus, RecorderInputs, RecorderMessage, RecorderState,
};
use crate::template::{TemplateContext, render_filename_template};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use jiff::Timestamp;
use pawsh_plugin_api::HostAction;
use pawsh_term::ExportFormat;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ComponentTheme, ControlSize, Divider,
    IconButton, SectionHeader, SegmentedControl, SegmentedItem, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, WorkspaceRenderView};
use std::rc::Rc;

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
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

fn build_text_field(
    id: &'static str,
    focus: RecorderInputFocus,
    inputs: &RecorderInputs,
    placeholder: String,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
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
                HostAction::plugin_message(
                    PLUGIN_ID,
                    RecorderMessage::SetSelection {
                        focus,
                        anchor,
                        cursor,
                    },
                ),
                window,
                cx,
            );
        })
        .into_any_element()
}

pub fn render_settings_tab(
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

    let mut root = div().w_full().flex().flex_col().gap(px(14.0)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.text)
                    .child(view.t("recorder.settings.title").into_owned()),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(ct.text_muted)
                    .child(view.t("recorder.settings.subtitle").into_owned()),
            ),
    );

    if let Some(fb) = &snap.feedback {
        let (msg, tone) = match fb {
            RecorderFeedback::Success(m) => (m.clone(), Tone::Success),
            RecorderFeedback::Error(m) => (m.clone(), Tone::Danger),
        };
        root = root.child(
            Banner::new("recorder-settings-feedback", msg, ct)
                .tone(tone)
                .motion(motion)
                .dismiss(
                    IconName::Close,
                    dispatch(sink, RecorderMessage::DismissFeedback),
                ),
        );
    }

    // Quick Action Bar: Start/Stop Recording, Pause/Resume, Export TXT/ANSI/HTML, Open Replay Viewer
    let rec_btn_label = if snap.active_session_recording {
        view.t("recorder.action.stop_rec").into_owned()
    } else {
        view.t("recorder.action.start_rec").into_owned()
    };
    let mut action_bar = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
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
            view.t("recorder.action.resume_rec").into_owned()
        } else {
            view.t("recorder.action.pause_rec").into_owned()
        };
        action_bar = action_bar.child(
            Button::new("recorder-btn-pause-rec", pause_label, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::TogglePauseRecordingActive)),
        );
    }

    action_bar = action_bar
        .child(
            Button::new(
                "recorder-btn-open-replay",
                view.t("recorder.action.open_replay").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Terminal)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::OpenReplayOverlay)),
        )
        .child(
            Button::new(
                "recorder-btn-export-txt",
                view.t("recorder.action.export_text").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::PlainText),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-ans",
                view.t("recorder.action.export_ansi").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::RawAnsi),
            )),
        )
        .child(
            Button::new(
                "recorder-btn-export-html",
                view.t("recorder.action.export_html").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch(
                sink,
                RecorderMessage::ExportActive(ExportFormat::StyledHtml),
            )),
        );

    root = root.child(action_bar);

    // Section 1: Transcript Export & Templates
    let scope_idx = match cfg.default_export_scope {
        ExportScopeConfig::All => 0,
        ExportScopeConfig::Viewport => 1,
    };
    let sink_scope = Rc::clone(sink);

    root = root
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("recorder.section.export").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(10.0)
                .motion(motion)
                .child(labeled_field(
                    view.t("recorder.field.export_dir").into_owned(),
                    build_text_field(
                        "recorder-input-export-dir",
                        RecorderInputFocus::ExportDir,
                        &snap.inputs,
                        view.t("recorder.placeholder.export_dir").into_owned(),
                        ct,
                        motion,
                        sink,
                    ),
                    ct,
                ))
                .child(labeled_field(
                    view.t("recorder.field.export_template").into_owned(),
                    build_text_field(
                        "recorder-input-export-tpl",
                        RecorderInputFocus::ExportTemplate,
                        &snap.inputs,
                        "{host}_{date}_{time}".to_string(),
                        ct,
                        motion,
                        sink,
                    ),
                    ct,
                ))
                .child(labeled_field(
                    view.t("recorder.field.cast_template").into_owned(),
                    build_text_field(
                        "recorder-input-cast-tpl",
                        RecorderInputFocus::CastTemplate,
                        &snap.inputs,
                        "{host}_{timestamp}.cast".to_string(),
                        ct,
                        motion,
                        sink,
                    ),
                    ct,
                ))
                .child(labeled_field(
                    view.t("recorder.field.log_template").into_owned(),
                    build_text_field(
                        "recorder-input-log-tpl",
                        RecorderInputFocus::LogTemplate,
                        &snap.inputs,
                        "{host}_{date}.log".to_string(),
                        ct,
                        motion,
                        sink,
                    ),
                    ct,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(ct.text_muted)
                                .child(view.t("recorder.hint.template_vars").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(ct.accent)
                                .child(view.t_args(
                                    "recorder.hint.template_preview",
                                    &[("preview", &export_preview)],
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(ct.text)
                                .child(view.t("recorder.field.default_scope").into_owned()),
                        )
                        .child(
                            SegmentedControl::new(
                                "recorder-scope-seg",
                                vec![
                                    SegmentedItem::new(view.t("recorder.scope.all").into_owned()),
                                    SegmentedItem::new(
                                        view.t("recorder.scope.viewport").into_owned(),
                                    ),
                                ],
                                scope_idx,
                                ct,
                            )
                            .motion(motion)
                            .on_change(move |idx, window, cx| {
                                let scope = if idx == 0 {
                                    ExportScopeConfig::All
                                } else {
                                    ExportScopeConfig::Viewport
                                };
                                sink_scope(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        RecorderMessage::SetDefaultScope(scope),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                ),
        );

    // Section 2: Real-Time Auto-Logging & Per-Host Policies
    let fmt_idx = match cfg.auto_log_format {
        AutoLogFormat::PlainText => 0,
        AutoLogFormat::RawAnsi => 1,
    };
    let sink_fmt = Rc::clone(sink);

    let mut policies_list = div().w_full().flex().flex_col().gap(px(6.0));
    if cfg.per_host_policies.is_empty() {
        policies_list = policies_list.child(
            div()
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .child(view.t("recorder.policy.empty").into_owned()),
        );
    } else {
        for (idx, pol) in cfg.per_host_policies.iter().enumerate() {
            let status_label = if pol.enabled {
                view.t("recorder.policy.enabled").into_owned()
            } else {
                view.t("recorder.policy.disabled").into_owned()
            };
            policies_list = policies_list.child(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(ct.radius_sm))
                    .bg(ct.control_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_family("monospace")
                            .text_color(ct.text)
                            .child(pol.host_pattern.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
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

    root = root
        .child(SectionHeader::new(
            view.t("recorder.section.autolog").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(8.0)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "recorder-toggle-autolog",
                        view.t("recorder.toggle.auto_log_all").into_owned(),
                        cfg.auto_log_all,
                        ct,
                    )
                    .subtitle(view.t("recorder.toggle.auto_log_all_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, RecorderMessage::ToggleAutoLogAll)),
                )
                .child(
                    ToggleRow::new(
                        "recorder-toggle-timestamps",
                        view.t("recorder.toggle.timestamps").into_owned(),
                        cfg.auto_log_timestamps,
                        ct,
                    )
                    .subtitle(view.t("recorder.toggle.timestamps_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, RecorderMessage::ToggleAutoLogTimestamps)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(ct.text)
                                .child(view.t("recorder.field.log_format").into_owned()),
                        )
                        .child(
                            SegmentedControl::new(
                                "recorder-log-format-seg",
                                vec![
                                    SegmentedItem::new(
                                        view.t("recorder.format.plain").into_owned(),
                                    ),
                                    SegmentedItem::new(view.t("recorder.format.ansi").into_owned()),
                                ],
                                fmt_idx,
                                ct,
                            )
                            .motion(motion)
                            .on_change(move |idx, window, cx| {
                                let fmt = if idx == 0 {
                                    AutoLogFormat::PlainText
                                } else {
                                    AutoLogFormat::RawAnsi
                                };
                                sink_fmt(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        RecorderMessage::SetAutoLogFormat(fmt),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(Divider::horizontal(ct))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(view.t("recorder.section.host_policies").into_owned()),
                )
                .child(policies_list)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().flex_1().min_w(px(0.0)).child(build_text_field(
                            "recorder-input-new-host",
                            RecorderInputFocus::NewHostPattern,
                            &snap.inputs,
                            view.t("recorder.placeholder.host_pattern").into_owned(),
                            ct,
                            motion,
                            sink,
                        )))
                        .child(
                            Button::new(
                                "recorder-btn-add-policy",
                                view.t("recorder.action.add_policy").into_owned(),
                                ct,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Plus)
                            .motion(motion)
                            .on_click(dispatch(sink, RecorderMessage::AddHostPolicy)),
                        ),
                ),
        );

    // Section 3: Secret Redaction
    let mut custom_list = div().w_full().flex().flex_col().gap(px(4.0));
    if cfg.custom_redaction_patterns.is_empty() {
        custom_list = custom_list.child(
            div()
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .child(view.t("recorder.redaction.custom_empty").into_owned()),
        );
    } else {
        for (idx, pat) in cfg.custom_redaction_patterns.iter().enumerate() {
            custom_list = custom_list.child(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(ct.radius_sm))
                    .bg(ct.control_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_family("monospace")
                            .text_color(ct.text)
                            .truncate()
                            .child(pat.clone()),
                    )
                    .child(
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
            );
        }
    }

    root = root
        .child(SectionHeader::new(
            view.t("recorder.section.redaction").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(8.0)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "recorder-toggle-redact",
                        view.t("recorder.toggle.redact_secrets").into_owned(),
                        cfg.redact_secrets,
                        ct,
                    )
                    .subtitle(view.t("recorder.toggle.redact_secrets_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, RecorderMessage::ToggleRedactSecrets)),
                )
                .child(
                    Badge::new(view.t("recorder.badge.builtin_rules").into_owned(), ct)
                        .tone(if cfg.redact_secrets {
                            Tone::Success
                        } else {
                            Tone::Warning
                        })
                        .size(ControlSize::Xs),
                )
                .child(custom_list)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().flex_1().min_w(px(0.0)).child(build_text_field(
                            "recorder-input-new-regex",
                            RecorderInputFocus::NewCustomRegex,
                            &snap.inputs,
                            view.t("recorder.placeholder.custom_regex").into_owned(),
                            ct,
                            motion,
                            sink,
                        )))
                        .child(
                            Button::new(
                                "recorder-btn-add-regex",
                                view.t("recorder.action.add_pattern").into_owned(),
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

    // Section 4: Asciinema v2 Recording options
    let idle_presets: &[(Option<f64>, &str)] = &[
        (None, "recorder.idle.off"),
        (Some(1.0), "recorder.idle.1s"),
        (Some(2.0), "recorder.idle.2s"),
        (Some(5.0), "recorder.idle.5s"),
    ];
    let mut idle_chips = div().flex().items_center().gap(px(4.0));
    for (idx, &(val, key)) in idle_presets.iter().enumerate() {
        let active = match (cfg.idle_time_limit_secs, val) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 0.05,
            _ => false,
        };
        idle_chips = idle_chips.child(
            Chip::new(
                SharedString::from(format!("recorder-idle-{idx}")),
                view.t(key).into_owned(),
                ct,
            )
            .active(active)
            .bordered(true)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::SetIdleTimeLimit(val))),
        );
    }

    root = root
        .child(SectionHeader::new(
            view.t("recorder.section.recording").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(8.0)
                .motion(motion)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(ct.text)
                                .child(view.t("recorder.field.idle_limit").into_owned()),
                        )
                        .child(idle_chips),
                )
                .child(
                    ToggleRow::new(
                        "recorder-toggle-record-input",
                        view.t("recorder.toggle.record_input").into_owned(),
                        cfg.record_input,
                        ct,
                    )
                    .subtitle(view.t("recorder.toggle.record_input_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, RecorderMessage::ToggleRecordInput)),
                ),
        )
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "recorder-btn-reset",
                    view.t("recorder.action.reset_defaults").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::ResetDefaults)),
            ),
        );

    root.into_any_element()
}

fn labeled_field(label: String, input: AnyElement, ct: &ComponentTheme) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text_muted)
                .child(label),
        )
        .child(input)
        .into_any_element()
}
