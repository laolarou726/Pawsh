//! Inline rule-editor controls for Triggers 2.0 actions:
//! - `RunScript` (executable path, static args, timeout stepper, security hint)
//! - `SendWebhook` (URL, auth mode, custom header, OS Keychain-only `SecretInput`, P1.5 redaction, debounce)
//! - `HighlightInline` (color preset swatches, Bold / Italic / Underline toggles)
//! - `CaptureOutput` (tag label template + badge color swatches)

use crate::PLUGIN_ID;
use crate::engine::TriggerAction;
use crate::i18n::TriggersKey;
use crate::inline_highlight::InlineHighlightPreset;
use crate::state::{TriggerEditField, TriggerRuleEditor, TriggersMessage, TriggersRuntime};
use crate::webhook::WebhookAuthMode;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::RgbColor;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ControlSize, FormField, NumericStepper, SecretInput,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, SwatchPill, TextInput, ToggleRow,
    Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, rgb_to_hsla};
use std::rc::Rc;

const CAPTURE_SWATCHES: &[(&str, RgbColor)] = &[
    ("#3B82F6", RgbColor::new(59, 130, 246)),
    ("#EF4444", RgbColor::new(239, 68, 68)),
    ("#F59E0B", RgbColor::new(245, 158, 11)),
    ("#10B981", RgbColor::new(16, 185, 129)),
    ("#8B5CF6", RgbColor::new(139, 92, 246)),
];

fn dispatch(
    sink: &HostActionSink,
    msg: TriggersMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

fn dispatch_selection(
    sink: &HostActionSink,
    field: TriggerEditField,
) -> impl Fn(Option<usize>, usize, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |anchor, cursor, window, cx| {
        sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                TriggersMessage::SetFieldSelection {
                    field,
                    anchor,
                    cursor,
                },
            ),
            window,
            cx,
        );
    }
}

/// Renders action-specific settings controls for the 4 Triggers 2.0 actions.
pub fn render_extended_action_controls(
    idx: usize,
    rule_id: &str,
    action: &TriggerAction,
    ed: &TriggerRuleEditor,
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let focused_field = guard.focused_field;

    let labeled_input = |id: String,
                         label_key: TriggersKey,
                         placeholder_key: TriggersKey,
                         field: TriggerEditField| {
        let Some(edit) = ed.edit_for(field) else {
            return div().into_any_element();
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(view.msg(label_key)),
            )
            .child(
                TextInput::new(SharedString::from(id), edit.text().to_string(), ct)
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(view.msg(placeholder_key))
                    .focused(focused_field == Some(field))
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch(sink, TriggersMessage::FocusField(Some(field))))
                    .on_selection_change(dispatch_selection(sink, field)),
            )
            .into_any_element()
    };

    match action {
        TriggerAction::RunScript { timeout_ms, .. } => {
            let rid = rule_id.to_string();
            let script_prog_field = if let Some(edit) = ed.edit_for(TriggerEditField::ScriptProgram)
            {
                let browse_sink = Rc::clone(sink);
                let input = TextInput::new(
                    SharedString::from(format!("trig-ed-script-prog-{idx}")),
                    edit.text().to_string(),
                    ct,
                )
                .selection(edit.selection_anchor(), edit.cursor())
                .placeholder(view.msg(TriggersKey::PlaceholderScriptProgram))
                .focused(focused_field == Some(TriggerEditField::ScriptProgram))
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(
                    sink,
                    TriggersMessage::FocusField(Some(TriggerEditField::ScriptProgram)),
                ))
                .on_selection_change(dispatch_selection(sink, TriggerEditField::ScriptProgram));

                let input_row = pawsh_ui::browse_file_input_row(
                    format!("trig-ed-script-prog-{idx}"),
                    input,
                    None,
                    view.i18n.as_ref(),
                    ct,
                    move |chosen, window, cx| {
                        browse_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TriggersMessage::SetFieldText {
                                    field: TriggerEditField::ScriptProgram,
                                    text: chosen,
                                },
                            ),
                            window,
                            cx,
                        );
                    },
                )
                .size(ControlSize::Sm)
                .motion(motion);

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .child(view.msg(TriggersKey::FieldScriptProgram)),
                    )
                    .child(input_row)
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(script_prog_field)
                    .child(labeled_input(
                        format!("trig-ed-script-args-{idx}"),
                        TriggersKey::FieldScriptArgs,
                        TriggersKey::PlaceholderScriptArgs,
                        TriggerEditField::ScriptArgs,
                    ))
                    .child(
                        div()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .child(view.msg(TriggersKey::HintScriptSecurity)),
                    )
                    .child(
                        SettingsGroup::new(ct).motion(motion).child(
                            SettingRow::new(
                                SharedString::from(format!("trig-script-to-row-{idx}")),
                                view.msg(TriggersKey::FieldScriptTimeout),
                                ct,
                            )
                            .control(
                                NumericStepper::new(
                                    SharedString::from(format!("trig-script-to-{idx}")),
                                    format!("{timeout_ms}ms"),
                                    IconName::Minus,
                                    IconName::Plus,
                                    ct,
                                )
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_decrement(dispatch(
                                    sink,
                                    TriggersMessage::AdjustScriptTimeout {
                                        rule_id: rid.clone(),
                                        delta_ms: -2_000,
                                    },
                                ))
                                .on_increment(dispatch(
                                    sink,
                                    TriggersMessage::AdjustScriptTimeout {
                                        rule_id: rid,
                                        delta_ms: 2_000,
                                    },
                                )),
                            )
                            .motion(motion),
                        ),
                    )
                    .into_any_element(),
            )
        }
        TriggerAction::SendWebhook {
            auth_mode,
            redact_secrets,
            debounce_ms,
            ..
        } => {
            let rid = rule_id.to_string();
            let auth_sink = Rc::clone(sink);
            let auth_rid = rid.clone();
            let has_secret = guard
                .webhook_secret_hints
                .get(rule_id)
                .copied()
                .unwrap_or(false);

            let mut container = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(labeled_input(
                    format!("trig-ed-wh-url-{idx}"),
                    TriggersKey::FieldWebhookUrl,
                    TriggersKey::PlaceholderWebhookUrl,
                    TriggerEditField::WebhookUrl,
                ))
                .child(
                    FormField::new(view.msg(TriggersKey::FieldWebhookAuth), ct).child(
                        SegmentedControl::new(
                            SharedString::from(format!("trig-wh-auth-{idx}")),
                            vec![
                                SegmentedItem::new(view.msg(TriggersKey::WebhookAuthNone)),
                                SegmentedItem::new(view.msg(TriggersKey::WebhookAuthBearer)),
                                SegmentedItem::new(view.msg(TriggersKey::WebhookAuthHeader)),
                            ],
                            auth_mode.kind_index(),
                            ct,
                        )
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_change(move |sel, window, cx| {
                            auth_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TriggersMessage::SetWebhookAuthMode {
                                        rule_id: auth_rid.clone(),
                                        kind_index: sel,
                                    },
                                ),
                                window,
                                cx,
                            );
                        }),
                    ),
                );

            if matches!(auth_mode, WebhookAuthMode::CustomHeader { .. }) {
                container = container.child(labeled_input(
                    format!("trig-ed-wh-hdr-{idx}"),
                    TriggersKey::FieldWebhookHeader,
                    TriggersKey::PlaceholderWebhookHeader,
                    TriggerEditField::WebhookHeader,
                ));
            }

            if auth_mode.requires_secret() {
                let secret_text = ed.webhook_secret_draft.text().to_string();
                let mut secret_header = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .child(view.msg(TriggersKey::FieldWebhookSecret)),
                    );
                if has_secret {
                    secret_header = secret_header.child(
                        Badge::new(view.msg(TriggersKey::WebhookSecretSaved), ct)
                            .icon(IconName::Key)
                            .tone(Tone::Success)
                            .size(ControlSize::Xs),
                    );
                }

                container = container.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(secret_header)
                        .child(
                            SecretInput::new(
                                SharedString::from(format!("trig-ed-wh-sec-{idx}")),
                                secret_text.clone(),
                                ed.webhook_secret_revealed,
                                IconName::Eye,
                                IconName::EyeOff,
                                ct,
                            )
                            .selection(
                                ed.webhook_secret_draft.selection_anchor(),
                                ed.webhook_secret_draft.cursor(),
                            )
                            .placeholder(view.msg(TriggersKey::PlaceholderWebhookSecret))
                            .focused(focused_field == Some(TriggerEditField::WebhookSecret))
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_toggle_reveal(dispatch(
                                sink,
                                TriggersMessage::ToggleWebhookSecretReveal,
                            ))
                            .on_focus(dispatch(
                                sink,
                                TriggersMessage::FocusField(Some(TriggerEditField::WebhookSecret)),
                            ))
                            .on_selection_change(dispatch_selection(
                                sink,
                                TriggerEditField::WebhookSecret,
                            )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Button::new(
                                        SharedString::from(format!("trig-wh-sec-save-{idx}")),
                                        view.msg(TriggersKey::WebhookSecretSave),
                                        ct,
                                    )
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Xs)
                                    .icon(IconName::Key)
                                    .disabled(secret_text.trim().is_empty())
                                    .motion(motion)
                                    .on_click(dispatch(
                                        sink,
                                        TriggersMessage::SaveWebhookSecretToKeychain(rid.clone()),
                                    )),
                                )
                                .child(
                                    Button::new(
                                        SharedString::from(format!("trig-wh-sec-del-{idx}")),
                                        view.msg(TriggersKey::WebhookSecretClear),
                                        ct,
                                    )
                                    .variant(ButtonVariant::Ghost)
                                    .size(ControlSize::Xs)
                                    .icon(IconName::Trash)
                                    .disabled(!has_secret)
                                    .motion(motion)
                                    .on_click(dispatch(
                                        sink,
                                        TriggersMessage::DeleteWebhookSecretFromKeychain(
                                            rid.clone(),
                                        ),
                                    )),
                                ),
                        ),
                );
            }

            container = container.child(
                SettingsGroup::new(ct)
                    .motion(motion)
                    .child(
                        ToggleRow::new(
                            SharedString::from(format!("trig-wh-redact-{idx}")),
                            view.msg(TriggersKey::FieldWebhookRedact),
                            *redact_secrets,
                            ct,
                        )
                        .motion(motion)
                        .on_toggle(dispatch(
                            sink,
                            TriggersMessage::ToggleWebhookRedact(rid.clone()),
                        )),
                    )
                    .child(
                        SettingRow::new(
                            SharedString::from(format!("trig-wh-deb-row-{idx}")),
                            view.msg(TriggersKey::FieldWebhookDebounce),
                            ct,
                        )
                        .control(
                            NumericStepper::new(
                                SharedString::from(format!("trig-wh-deb-{idx}")),
                                format!("{debounce_ms}ms"),
                                IconName::Minus,
                                IconName::Plus,
                                ct,
                            )
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_decrement(dispatch(
                                sink,
                                TriggersMessage::AdjustWebhookDebounce {
                                    rule_id: rid.clone(),
                                    delta_ms: -1_000,
                                },
                            ))
                            .on_increment(dispatch(
                                sink,
                                TriggersMessage::AdjustWebhookDebounce {
                                    rule_id: rid,
                                    delta_ms: 1_000,
                                },
                            )),
                        )
                        .motion(motion),
                    ),
            );

            Some(container.into_any_element())
        }
        TriggerAction::HighlightInline {
            preset,
            bold,
            italic,
            underline,
            ..
        } => {
            let rid = rule_id.to_string();
            let mut swatches = div().flex().items_center().flex_wrap().gap(px(6.0));
            for (pidx, &item) in InlineHighlightPreset::ALL.iter().enumerate() {
                swatches = swatches.child(
                    SwatchPill::new(
                        SharedString::from(format!("trig-hl-preset-{idx}-{pidx}")),
                        rgb_to_hsla(item.swatch_rgb(), 1.0),
                        *preset == item,
                        ct,
                    )
                    .check_icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::SetInlinePreset {
                            rule_id: rid.clone(),
                            preset: item,
                        },
                    )),
                );
            }
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .child(view.msg(TriggersKey::FieldInlinePreset)),
                    )
                    .child(swatches)
                    .child(
                        SettingsGroup::new(ct)
                            .motion(motion)
                            .child(
                                ToggleRow::new(
                                    SharedString::from(format!("trig-hl-bold-{idx}")),
                                    view.msg(TriggersKey::FieldInlineBold),
                                    *bold,
                                    ct,
                                )
                                .motion(motion)
                                .on_toggle(dispatch(
                                    sink,
                                    TriggersMessage::ToggleInlineBold(rid.clone()),
                                )),
                            )
                            .child(
                                ToggleRow::new(
                                    SharedString::from(format!("trig-hl-italic-{idx}")),
                                    view.msg(TriggersKey::FieldInlineItalic),
                                    *italic,
                                    ct,
                                )
                                .motion(motion)
                                .on_toggle(dispatch(
                                    sink,
                                    TriggersMessage::ToggleInlineItalic(rid.clone()),
                                )),
                            )
                            .child(
                                ToggleRow::new(
                                    SharedString::from(format!("trig-hl-ul-{idx}")),
                                    view.msg(TriggersKey::FieldInlineUnderline),
                                    *underline,
                                    ct,
                                )
                                .motion(motion)
                                .on_toggle(dispatch(
                                    sink,
                                    TriggersMessage::ToggleInlineUnderline(rid),
                                )),
                            ),
                    )
                    .into_any_element(),
            )
        }
        TriggerAction::CaptureOutput { color_hex, .. } => {
            let rid = rule_id.to_string();
            let mut swatches = div().flex().items_center().flex_wrap().gap(px(6.0));
            for (cidx, &(hex, rgb)) in CAPTURE_SWATCHES.iter().enumerate() {
                let selected = color_hex
                    .as_deref()
                    .is_some_and(|cur| cur.eq_ignore_ascii_case(hex));
                swatches = swatches.child(
                    SwatchPill::new(
                        SharedString::from(format!("trig-cap-swatch-{idx}-{cidx}")),
                        rgb_to_hsla(rgb, 1.0),
                        selected,
                        ct,
                    )
                    .check_icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::SetCaptureColor {
                            rule_id: rid.clone(),
                            color_hex: hex.to_string(),
                        },
                    )),
                );
            }
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(labeled_input(
                        format!("trig-ed-cap-lbl-{idx}"),
                        TriggersKey::FieldCaptureLabel,
                        TriggersKey::PlaceholderCaptureLabel,
                        TriggerEditField::CaptureLabel,
                    ))
                    .child(swatches)
                    .into_any_element(),
            )
        }
        _ => None,
    }
}
