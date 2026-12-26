//! Preferences -> AI Assistant settings tab UI for `pawsh.ai`.
//!
//! Displays shortcut & shell entry guidance, provider selection (OpenAI, Anthropic, Gemini,
//! OpenAI-Compatible, Ollama), non-secret model & URL fields, OS Credential Store status
//! (`Key stored in OS Keychain` vs `No API key stored`), **Set Key** / **Test Connection** /
//! **Clear Key** actions, and context/safety preferences.

use crate::PLUGIN_ID;
use crate::config::{AiConfig, AiProviderKind};
use crate::i18n::AiKey;
use crate::overlay::platform_ai_shortcut;
use crate::state::{AiFeedback, AiInputFocus, AiInputs, AiMessage, AiOverlayMode, AiUiState};
use gpui_kit::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ComponentTheme, ControlSize, Divider,
    IconButton, SecretInput, SectionHeader, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{
    DensityMetrics, FormField, HostActionSink, ICON_SM, IconName, MotionPolicy,
    WorkspaceRenderView, labeled_field, labeled_input, render_icon, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Snapshot captured outside locks before building Preferences GPUI elements.
pub struct AiSettingsSnapshot {
    pub config: AiConfig,
    pub inputs: AiInputs,
    pub has_stored_key: bool,
    pub vault_backend: String,
    pub testing_connection: bool,
    pub feedback: Option<AiFeedback>,
}

impl AiSettingsSnapshot {
    pub fn capture(config: &AiConfig, ui: &AiUiState) -> Self {
        let has_stored_key = ui
            .keychain_has_key
            .get(&config.provider)
            .copied()
            .unwrap_or(false);
        Self {
            config: config.clone(),
            inputs: ui.inputs.clone(),
            has_stored_key,
            vault_backend: ui.vault_backend_name.clone(),
            testing_connection: ui.testing_connection,
            feedback: ui.feedback.clone(),
        }
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

pub fn render_settings_tab(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &snap.config;
    let provider = cfg.provider;
    let shortcut = platform_ai_shortcut();

    let mut root = div().w_full().flex().flex_col().gap(px(14.0)).child(
        Card::new(ct).gap(8.0).motion(motion).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(180.0))
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            Badge::new(shortcut, ct)
                                .tone(Tone::Accent)
                                .size(ControlSize::Xs),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(120.0))
                                .text_size(ui_rem(11.5))
                                .text_color(ct.text_muted)
                                .child(view.fmt(AiKey::settings_quick_tip(shortcut))),
                        ),
                )
                .child(
                    Button::new(
                        "ai-settings-open-assistant",
                        view.msg(AiKey::ActionOpenAssistant),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Sparkles)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand),
                    )),
                ),
        ),
    );

    if let Some(fb) = &snap.feedback {
        let (msg, tone) = match fb {
            AiFeedback::Info(m) => (m.clone(), Tone::Accent),
            AiFeedback::Success(m) => (m.clone(), Tone::Success),
            AiFeedback::Error(m) => (m.clone(), Tone::Danger),
        };
        root = root.child(
            Banner::new("ai-settings-feedback", msg, ct)
                .tone(tone)
                .motion(motion)
                .dismiss(IconName::Close, dispatch(sink, AiMessage::DismissFeedback)),
        );
    }

    // Section 1: Provider Profile
    let mut provider_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));
    for (pidx, &p) in AiProviderKind::ALL.iter().enumerate() {
        provider_chips = provider_chips.child(
            Chip::new(
                SharedString::from(format!("ai-provider-chip-{pidx}")),
                view.msg(p.key()),
                ct,
            )
            .active(provider == p)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SetProvider(p))),
        );
    }

    let model_input = {
        let f = &snap.inputs.settings_model;
        let sink_sel = Rc::clone(sink);
        TextInput::new("ai-settings-model-input", f.text().to_string(), ct)
            .placeholder(view.msg(AiKey::PlaceholderModel))
            .focused(snap.inputs.focused == Some(AiInputFocus::SettingsModel))
            .selection(f.selection_anchor(), f.cursor())
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(dispatch(
                sink,
                AiMessage::FocusInput(Some(AiInputFocus::SettingsModel)),
            ))
            .on_selection_change(move |anchor, cursor, window, cx| {
                sink_sel(
                    ACTIONS.message(AiMessage::SetSelection {
                        focus: AiInputFocus::SettingsModel,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            })
    };

    let base_url_input = {
        let f = &snap.inputs.settings_base_url;
        let sink_sel = Rc::clone(sink);
        TextInput::new("ai-settings-url-input", f.text().to_string(), ct)
            .placeholder(provider.default_base_url().to_string())
            .focused(snap.inputs.focused == Some(AiInputFocus::SettingsBaseUrl))
            .selection(f.selection_anchor(), f.cursor())
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(dispatch(
                sink,
                AiMessage::FocusInput(Some(AiInputFocus::SettingsBaseUrl)),
            ))
            .on_selection_change(move |anchor, cursor, window, cx| {
                sink_sel(
                    ACTIONS.message(AiMessage::SetSelection {
                        focus: AiInputFocus::SettingsBaseUrl,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            })
    };

    let mut provider_card = Card::new(ct)
        .gap(10.0)
        .motion(motion)
        .child(provider_chips)
        .child(labeled_input(view.msg(AiKey::FieldModel), model_input, ct))
        .child(labeled_input(
            view.msg(AiKey::FieldBaseUrl),
            base_url_input,
            ct,
        ));
    if provider == AiProviderKind::OpenAiCompatible {
        provider_card = provider_card.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(AiKey::HintOpenAiCompatUrl)),
        );
    }

    root = root
        .child(SectionHeader::new(view.msg(AiKey::SectionProvider), ct))
        .child(provider_card);

    // Section 2: OS Keychain Credentials (Set / Test / Clear)
    let (key_badge_label, key_badge_tone) = if !provider.supports_api_key() {
        (view.msg(AiKey::KeychainNotRequired), Tone::Success)
    } else if snap.has_stored_key {
        (view.msg(AiKey::KeychainStored), Tone::Success)
    } else {
        (
            view.msg(AiKey::KeychainMissing),
            if provider.requires_api_key() {
                Tone::Warning
            } else {
                Tone::Neutral
            },
        )
    };

    let mut cred_card = Card::new(ct).gap(10.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(6.0))
            .child(
                Badge::new(key_badge_label, ct)
                    .tone(key_badge_tone)
                    .size(ControlSize::Sm),
            ),
    );

    if provider.supports_api_key() {
        let key_field = &snap.inputs.settings_api_key;
        let sink_sel = Rc::clone(sink);
        let secret_input = SecretInput::new(
            "ai-settings-api-key-input",
            key_field.text().to_string(),
            snap.inputs.reveal_api_key,
            IconName::Eye,
            IconName::EyeOff,
            ct,
        )
        .placeholder(view.msg(AiKey::PlaceholderApiKey))
        .focused(snap.inputs.focused == Some(AiInputFocus::SettingsApiKey))
        .selection(key_field.selection_anchor(), key_field.cursor())
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(dispatch(
            sink,
            AiMessage::FocusInput(Some(AiInputFocus::SettingsApiKey)),
        ))
        .on_toggle_reveal(dispatch(sink, AiMessage::ToggleRevealApiKey))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sink_sel(
                ACTIONS.message(AiMessage::SetSelection {
                    focus: AiInputFocus::SettingsApiKey,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });

        cred_card = cred_card.child(labeled_field(
            view.msg(AiKey::FieldApiKey),
            secret_input,
            ct,
        ));
    }

    let test_label = if snap.testing_connection {
        view.msg(AiKey::StatusTesting)
    } else {
        view.msg(AiKey::ActionTestKey)
    };

    let mut key_actions = div().flex().items_center().flex_wrap().gap(px(6.0));
    if provider.supports_api_key() {
        key_actions = key_actions.child(
            Button::new("ai-btn-set-key", view.msg(AiKey::ActionSetKey), ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Key)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::SaveApiKeyToKeychain)),
        );
    }
    key_actions = key_actions.child(
        Button::new("ai-btn-test-conn", test_label, ct)
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Plug)
            .disabled(snap.testing_connection)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::TestConnection)),
    );
    if provider.supports_api_key() {
        key_actions = key_actions.child(
            Button::new("ai-btn-clear-key", view.msg(AiKey::ActionClearKey), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .disabled(!snap.has_stored_key)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ClearApiKeyFromKeychain)),
        );
    }

    cred_card = cred_card.child(key_actions);

    root = root
        .child(SectionHeader::new(view.msg(AiKey::SectionCredentials), ct))
        .child(cred_card);

    // Section 3: Context & Safety Preferences
    root = root
        .child(SectionHeader::new(view.msg(AiKey::SectionContext), ct))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "ai-toggle-cwd",
                        view.msg(AiKey::ToggleIncludeCwd),
                        cfg.include_cwd_context,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleIncludeCwd)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-failed-badge",
                        view.msg(AiKey::ToggleFailedBadge),
                        cfg.show_failed_command_badge,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleFailedCommandBadge)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-os-verify",
                        view.msg(AiKey::ToggleOsVerify),
                        cfg.require_os_verification,
                        ct,
                    )
                    .subtitle(view.msg(AiKey::ToggleOsVerifyDesc))
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleRequireOsVerification)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-allow-http",
                        view.msg(AiKey::ToggleAllowHttp),
                        cfg.allow_insecure_http,
                        ct,
                    )
                    .subtitle(view.msg(AiKey::ToggleAllowHttpDesc))
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleAllowHttp)),
                ),
        )
        .child(SectionHeader::new(view.msg(AiKey::SectionRedaction), ct))
        .child(render_redaction_settings_card(snap, view, ct, motion, sink))
        .child(
            div().w_full().flex().justify_end().child(
                Button::new("ai-btn-reset", view.msg(AiKey::ActionResetDefaults), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::ResetDefaults)),
            ),
        );

    root.into_any_element()
}

fn render_redaction_settings_card(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let cfg = &snap.config;
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let denylist_field = build_regex_list_field(
        RegexListFieldSpec {
            input_id: "ai-settings-denylist-input",
            add_btn_id: "ai-btn-add-denylist",
            row_id_prefix: "ai-denylist-del",
            focus: AiInputFocus::SettingsRedactionDenylist,
            label: view.msg(AiKey::FieldRedactionDenylist),
            description: view.msg(AiKey::DescRedactionDenylist),
            placeholder: view.msg(AiKey::PlaceholderRedactionDenylist),
            empty_label: view.msg(AiKey::EmptyRedactionDenylist),
            add_label: view.msg(AiKey::ActionAddPattern),
            remove_tooltip: view.msg(AiKey::ActionRemovePattern),
            patterns: &cfg.redaction_denylist,
            error: snap.inputs.denylist_error.as_deref(),
            add_msg: AiMessage::AddDenylistPattern,
            remove_msg: AiMessage::RemoveDenylistPattern,
        },
        &snap.inputs,
        m,
        ct,
        motion,
        sink,
    );

    let allowlist_field = build_regex_list_field(
        RegexListFieldSpec {
            input_id: "ai-settings-allowlist-input",
            add_btn_id: "ai-btn-add-allowlist",
            row_id_prefix: "ai-allowlist-del",
            focus: AiInputFocus::SettingsRedactionAllowlist,
            label: view.msg(AiKey::FieldRedactionAllowlist),
            description: view.msg(AiKey::DescRedactionAllowlist),
            placeholder: view.msg(AiKey::PlaceholderRedactionAllowlist),
            empty_label: view.msg(AiKey::EmptyRedactionAllowlist),
            add_label: view.msg(AiKey::ActionAddPattern),
            remove_tooltip: view.msg(AiKey::ActionRemovePattern),
            patterns: &cfg.redaction_allowlist,
            error: snap.inputs.allowlist_error.as_deref(),
            add_msg: AiMessage::AddAllowlistPattern,
            remove_msg: AiMessage::RemoveAllowlistPattern,
        },
        &snap.inputs,
        m,
        ct,
        motion,
        sink,
    );

    Card::new(ct)
        .gap(m.card_pad)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(ui_rem(m.input_gap))
                .child(render_icon(IconName::ShieldCheck, ICON_SM, ct.success))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .text_color(muted_color)
                        .child(view.msg(AiKey::RedactionOverview)),
                ),
        )
        .child(denylist_field)
        .child(Divider::horizontal(ct))
        .child(allowlist_field)
        .into_any_element()
}

struct RegexListFieldSpec<'a> {
    input_id: &'static str,
    add_btn_id: &'static str,
    row_id_prefix: &'static str,
    focus: AiInputFocus,
    label: SharedString,
    description: SharedString,
    placeholder: SharedString,
    empty_label: SharedString,
    add_label: SharedString,
    remove_tooltip: SharedString,
    patterns: &'a [String],
    error: Option<&'a str>,
    add_msg: AiMessage,
    remove_msg: fn(usize) -> AiMessage,
}

fn build_regex_list_field(
    spec: RegexListFieldSpec<'_>,
    inputs: &AiInputs,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let field = inputs.field(spec.focus);
    let sink_sel = Rc::clone(sink);
    let focus = spec.focus;
    let row_border = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let text_input = TextInput::new(spec.input_id, field.text().to_string(), ct)
        .placeholder(spec.placeholder)
        .focused(inputs.focused == Some(focus))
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
        });

    let input_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .gap(ui_rem(m.input_gap))
        .child(div().flex_1().min_w(ui_rem(0.0)).child(text_input))
        .child(
            Button::new(spec.add_btn_id, spec.add_label, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Plus)
                .motion(motion)
                .on_click(dispatch(sink, spec.add_msg)),
        );

    let mut form = FormField::new(spec.label, ct)
        .description(spec.description)
        .child(input_row);
    if let Some(err) = spec.error {
        form = form.error(err.to_string());
    }

    let mut list_col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap));
    if spec.patterns.is_empty() {
        list_col = list_col.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(muted_color)
                .child(spec.empty_label),
        );
    } else {
        for (idx, pat) in spec.patterns.iter().enumerate() {
            list_col = list_col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(m.list_row_px))
                    .py(ui_rem(m.list_row_py))
                    .rounded(ui_rem(m.radius_sm))
                    .bg(ct.control_bg)
                    .border_1()
                    .border_color(row_border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(m.input_gap))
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
                                SharedString::from(format!("{}-{idx}", spec.row_id_prefix)),
                                IconName::Trash,
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .icon_size(ICON_SM)
                            .box_size(22.0)
                            .tooltip(spec.remove_tooltip.clone())
                            .motion(motion)
                            .on_click(dispatch(sink, (spec.remove_msg)(idx))),
                        ),
                    ),
            );
        }
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap + 2.0))
        .child(form)
        .child(list_col)
        .into_any_element()
}
