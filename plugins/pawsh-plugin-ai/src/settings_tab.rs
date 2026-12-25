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
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ComponentTheme, ControlSize, SecretInput,
    SectionHeader, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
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

    let mut provider_card = Card::new(ct)
        .gap(10.0)
        .motion(motion)
        .child(provider_chips)
        .child(labeled_field(view.msg(AiKey::FieldModel), model_input, ct))
        .child(labeled_field(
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
            view.msg(AiKey::FieldApiKey),
            secret_input.into_any_element(),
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

fn labeled_field(
    label: impl Into<SharedString>,
    input: AnyElement,
    ct: &ComponentTheme,
) -> AnyElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text_muted)
                .child(label.into()),
        )
        .child(input)
        .into_any_element()
}
