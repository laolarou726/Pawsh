//! Preferences -> AI Assistant settings tab UI for `pawsh.ai`.
//!
//! Displays provider selection (OpenAI, Anthropic, Gemini, OpenAI-Compatible, Ollama),
//! non-secret model & URL fields, OS Credential Store status (`Key stored in OS Keychain` vs
//! `No API key stored`), **Set Key** / **Test Connection** / **Clear Key** actions, and
//! context/safety preferences.

use crate::PLUGIN_ID;
use crate::config::{AiConfig, AiProviderKind};
use crate::state::{AiFeedback, AiInputFocus, AiInputs, AiMessage, AiOverlayMode, AiUiState};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ComponentTheme, ControlSize, Divider, SecretInput,
    SectionHeader, SegmentedControl, SegmentedItem, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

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
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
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

    let mut root = div().w_full().flex().flex_col().gap(px(14.0)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text)
                            .child(view.t("ai.settings.title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(ct.text_muted)
                            .child(view.t("ai.settings.subtitle").into_owned()),
                    ),
            )
            .child(
                Button::new(
                    "ai-settings-open-assistant",
                    view.t("ai.action.open_assistant").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Sparkles)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    AiMessage::OpenOverlay(AiOverlayMode::GenerateCommand),
                )),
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
    let provider_items: Vec<SegmentedItem> = AiProviderKind::ALL
        .iter()
        .map(|p| SegmentedItem::new(view.t(p.label_key()).into_owned()))
        .collect();
    let sink_prov = Rc::clone(sink);

    let model_input = {
        let f = &snap.inputs.settings_model;
        let sink_sel = Rc::clone(sink);
        TextInput::new("ai-settings-model-input", f.text().to_string(), ct)
            .placeholder(view.t("ai.placeholder.model").into_owned())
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
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::SetSelection {
                            focus: AiInputFocus::SettingsModel,
                            anchor,
                            cursor,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .into_any_element()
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
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::SetSelection {
                            focus: AiInputFocus::SettingsBaseUrl,
                            anchor,
                            cursor,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .into_any_element()
    };

    root = root
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("ai.section.provider").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(10.0)
                .motion(motion)
                .child(
                    SegmentedControl::new("ai-provider-seg", provider_items, provider.index(), ct)
                        .motion(motion)
                        .on_change(move |idx, window, cx| {
                            sink_prov(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    AiMessage::SetProvider(AiProviderKind::from_index(idx)),
                                ),
                                window,
                                cx,
                            );
                        }),
                )
                .child(labeled_field(
                    view.t("ai.field.model").into_owned(),
                    model_input,
                    ct,
                ))
                .child(labeled_field(
                    view.t("ai.field.base_url").into_owned(),
                    base_url_input,
                    ct,
                )),
        );

    // Section 2: OS Keychain Credentials (Set / Test / Clear)
    let (key_badge_label, key_badge_tone) = if !provider.supports_api_key() {
        (
            view.t("ai.keychain.not_required").into_owned(),
            Tone::Success,
        )
    } else if snap.has_stored_key {
        (view.t("ai.keychain.stored").into_owned(), Tone::Success)
    } else {
        (
            view.t("ai.keychain.missing").into_owned(),
            if provider.requires_api_key() {
                Tone::Warning
            } else {
                Tone::Neutral
            },
        )
    };

    let mut cred_card = Card::new(ct)
        .gap(10.0)
        .motion(motion)
        .child(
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
                )
                .child(
                    Badge::new(
                        view.t_args("ai.keychain.backend", &[("backend", &snap.vault_backend)]),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .child(view.t("ai.keychain.security_note").into_owned()),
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
        .placeholder(view.t("ai.placeholder.api_key").into_owned())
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
                HostAction::plugin_message(
                    PLUGIN_ID,
                    AiMessage::SetSelection {
                        focus: AiInputFocus::SettingsApiKey,
                        anchor,
                        cursor,
                    },
                ),
                window,
                cx,
            );
        });

        cred_card = cred_card.child(labeled_field(
            view.t("ai.field.api_key").into_owned(),
            secret_input.into_any_element(),
            ct,
        ));
    }

    let test_label = if snap.testing_connection {
        view.t("ai.status.testing").into_owned()
    } else {
        view.t("ai.action.test_key").into_owned()
    };

    let mut key_actions = div().flex().items_center().flex_wrap().gap(px(6.0));
    if provider.supports_api_key() {
        key_actions = key_actions.child(
            Button::new(
                "ai-btn-set-key",
                view.t("ai.action.set_key").into_owned(),
                ct,
            )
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
            .icon(IconName::Wifi)
            .disabled(snap.testing_connection)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::TestConnection)),
    );
    if provider.supports_api_key() {
        key_actions = key_actions.child(
            Button::new(
                "ai-btn-clear-key",
                view.t("ai.action.clear_key").into_owned(),
                ct,
            )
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
        .child(SectionHeader::new(
            view.t("ai.section.credentials").into_owned(),
            ct,
        ))
        .child(cred_card);

    // Section 3: Context & Safety Preferences
    root = root
        .child(SectionHeader::new(
            view.t("ai.section.context").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct)
                .gap(8.0)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "ai-toggle-cwd",
                        view.t("ai.toggle.include_cwd").into_owned(),
                        cfg.include_cwd_context,
                        ct,
                    )
                    .subtitle(view.t("ai.toggle.include_cwd_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleIncludeCwd)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-failed-badge",
                        view.t("ai.toggle.failed_badge").into_owned(),
                        cfg.show_failed_command_badge,
                        ct,
                    )
                    .subtitle(view.t("ai.toggle.failed_badge_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleFailedCommandBadge)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-os-verify",
                        view.t("ai.toggle.os_verify").into_owned(),
                        cfg.require_os_verification,
                        ct,
                    )
                    .subtitle(view.t("ai.toggle.os_verify_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleRequireOsVerification)),
                )
                .child(
                    ToggleRow::new(
                        "ai-toggle-allow-http",
                        view.t("ai.toggle.allow_http").into_owned(),
                        cfg.allow_insecure_http,
                        ct,
                    )
                    .subtitle(view.t("ai.toggle.allow_http_desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch(sink, AiMessage::ToggleAllowHttp)),
                ),
        )
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "ai-btn-reset",
                    view.t("ai.action.reset_defaults").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ResetDefaults)),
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
