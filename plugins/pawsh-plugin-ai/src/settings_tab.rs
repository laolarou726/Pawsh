//! Preferences -> AI Assistant settings tab UI for `pawsh.ai`.
//!
//! Displays shortcut & shell entry guidance, provider selection (OpenAI, Anthropic, Gemini,
//! OpenAI-Compatible, Ollama), non-secret model & URL fields, OS Credential Store status
//! (`Key stored in OS Keychain` vs `No API key stored`), **Set Key** / **Test Connection** /
//! **Clear Key** actions, and context/safety preferences.

use crate::PLUGIN_ID;
use crate::agent::AiAgentKey;
use crate::config::{AiConfig, AiProviderKind, MAX_RETRIES_CAP, MIN_TEMPERATURE};
use crate::i18n::AiKey;
use crate::mcp::ops::McpSettingsUiState;
use crate::mcp::settings_ui::{render_agent_settings_card, render_mcp_settings_card};
use crate::models::ModelInfo;
use crate::overlay::platform_ai_shortcut;
use crate::pricing::{effective_pricing_entries, format_rate_pair};
use crate::providers::model_omits_temperature;
use crate::state::{AiFeedback, AiInputFocus, AiInputs, AiMessage, AiOverlayMode, AiUiState};
use gpui_kit::{
    AnyElement, FontWeight, IntoElement, ListSizingBehavior, ParentElement, SharedString, Styled,
    div,
};
use pawsh_plugin_api::{
    HostAction, PluginActions, SettingsBadgeTone, SettingsSubSectionDescriptor,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ComponentTheme, ControlSize, Divider,
    GroupRowPosition, IconButton, NumericStepper, SecretInput, SectionHeader, SettingsGroup,
    Slider, SliderPickHandler, TextInput, ToggleRow, Tone, VirtualList,
};
use pawsh_ui::{
    DensityMetrics, FormField, HostActionSink, ICON_SM, IconName, MotionPolicy,
    WorkspaceRenderView, labeled_field, labeled_input, render_icon, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Stable sub-section slugs for Preferences -> AI Assistant in Sub-Menu mode.
pub const SUB_PROVIDER: &str = "provider";
pub const SUB_LIMITS_PRICING: &str = "limits_pricing";
pub const SUB_SAFETY: &str = "safety";
pub const SUB_AGENT_MCP: &str = "agent_mcp";

/// Snapshot captured outside locks before building Preferences GPUI elements.
pub struct AiSettingsSnapshot {
    pub config: AiConfig,
    pub inputs: AiInputs,
    pub has_stored_key: bool,
    pub vault_backend: String,
    pub testing_connection: bool,
    pub fetching_models: bool,
    pub fetched_models: Vec<ModelInfo>,
    pub model_fetch_error: Option<String>,
    pub feedback: Option<AiFeedback>,
    pub mcp_ui: McpSettingsUiState,
}

impl AiSettingsSnapshot {
    pub fn capture(config: &AiConfig, ui: &AiUiState) -> Self {
        let has_stored_key = ui
            .keychain_has_key
            .get(&config.provider)
            .copied()
            .unwrap_or(false);
        let fetched_models = ui
            .fetched_models
            .get(&config.provider)
            .cloned()
            .unwrap_or_default();
        Self {
            config: config.clone(),
            inputs: ui.inputs.clone(),
            has_stored_key,
            vault_backend: ui.vault_backend_name.clone(),
            testing_connection: ui.testing_connection,
            fetching_models: ui.fetching_models,
            fetched_models,
            model_fetch_error: ui.model_fetch_error.clone(),
            feedback: ui.feedback.clone(),
            mcp_ui: ui.mcp_ui.clone(),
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

fn settings_section(header: impl IntoElement, body: impl IntoElement) -> AnyElement {
    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(header)
        .child(body)
        .into_any_element()
}

fn key_status_badge_spec(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
) -> (SharedString, Tone, SettingsBadgeTone) {
    let provider = snap.config.provider;
    if !provider.supports_api_key() {
        (
            view.msg(AiKey::KeychainNotRequired),
            Tone::Success,
            SettingsBadgeTone::Success,
        )
    } else if snap.has_stored_key {
        (
            view.msg(AiKey::KeychainStored),
            Tone::Success,
            SettingsBadgeTone::Success,
        )
    } else if provider.requires_api_key() {
        (
            view.msg(AiKey::KeychainMissing),
            Tone::Warning,
            SettingsBadgeTone::Warning,
        )
    } else {
        (
            view.msg(AiKey::KeychainMissing),
            Tone::Neutral,
            SettingsBadgeTone::Neutral,
        )
    }
}

/// Builds the 4 macOS-style sub-menu descriptors for Preferences -> AI Assistant.
pub fn build_settings_sub_sections(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let cfg = &snap.config;
    let provider = cfg.provider;
    let profile = cfg.active_profile();
    let (_, _, key_badge_tone) = key_status_badge_spec(snap, view);
    let provider_badge = format!(
        "{} · {}",
        view.msg(provider.key()),
        if profile.model.trim().is_empty() {
            provider.default_model()
        } else {
            profile.model.trim()
        }
    );

    let limits_badge = view
        .fmt(AiKey::overview_limits_badge(profile.max_tokens))
        .to_string();

    let custom_rules = cfg.redaction_denylist.len() + cfg.redaction_allowlist.len();
    let safety_badge = view
        .fmt(AiKey::overview_safety_badge(custom_rules))
        .to_string();
    let safety_tone = if custom_rules > 0 {
        SettingsBadgeTone::Accent
    } else {
        SettingsBadgeTone::Neutral
    };

    let enabled_mcp = cfg.mcp_servers.iter().filter(|s| s.enabled).count();
    let total_mcp = cfg.mcp_servers.len();
    let (agent_badge, agent_tone) = if view.mcp_server_enabled {
        (
            view.msg(AiKey::OverviewPawshMcpOn).to_string(),
            SettingsBadgeTone::Success,
        )
    } else if enabled_mcp > 0 {
        (
            view.fmt(AiKey::overview_mcp_clients(enabled_mcp, total_mcp))
                .to_string(),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.fmt(AiKey::overview_agent_limits(
                cfg.max_agent_steps,
                cfg.effective_max_agent_timeout_secs(),
            ))
            .to_string(),
            SettingsBadgeTone::Neutral,
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_PROVIDER,
            AiKey::SubProviderTitle.key(),
            AiKey::SubProviderDesc.key(),
        )
        .with_icon_path(IconName::Key.asset_path())
        .with_badge(provider_badge, key_badge_tone)
        .with_keywords([
            AiKey::SectionProvider.key(),
            AiKey::SectionCredentials.key(),
            "openai",
            "anthropic",
            "gemini",
            "ollama",
            "api key",
            "model",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_LIMITS_PRICING,
            AiKey::SubLimitsPricingTitle.key(),
            AiKey::SubLimitsPricingDesc.key(),
        )
        .with_icon_path(IconName::Sliders.asset_path())
        .with_badge(limits_badge, SettingsBadgeTone::Neutral)
        .with_keywords([
            AiKey::SectionLimits.key(),
            AiKey::SectionPricing.key(),
            "tokens",
            "temperature",
            "pricing",
            "retries",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SAFETY,
            AiKey::SubSafetyTitle.key(),
            AiKey::SubSafetyDesc.key(),
        )
        .with_icon_path(IconName::ShieldCheck.asset_path())
        .with_badge(safety_badge, safety_tone)
        .with_keywords([
            AiKey::SectionContext.key(),
            AiKey::SectionRedaction.key(),
            "redaction",
            "denylist",
            "allowlist",
            "biometric",
            "http",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_AGENT_MCP,
            AiKey::SubAgentMcpTitle.key(),
            AiKey::SubAgentMcpDesc.key(),
        )
        .with_icon_path(IconName::Plug.asset_path())
        .with_badge(agent_badge, agent_tone)
        .with_keywords([
            AiAgentKey::SectionAgent.key(),
            AiAgentKey::SectionPawshMcpServer.key(),
            AiAgentKey::SectionMcp.key(),
            "pawsh mcp",
            "mcp server",
            "claude",
            "cursor",
            "agent",
        ]),
    ]
}

/// Renders the compact Level-1 status overview card above the AI Assistant sub-menu rows.
pub fn render_settings_overview_header(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let cfg = &snap.config;
    let provider = cfg.provider;
    let profile = cfg.active_profile();
    let shortcut = platform_ai_shortcut();
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let model_display = if profile.model.trim().is_empty() {
        provider.default_model()
    } else {
        profile.model.trim()
    };
    let base_url_display = if profile.base_url.trim().is_empty() {
        provider.default_base_url()
    } else {
        profile.base_url.trim()
    };

    let (key_badge_label, key_badge_tone, _) = key_status_badge_spec(snap, view);
    let enabled_mcp = cfg.mcp_servers.iter().filter(|s| s.enabled).count();
    let total_mcp = cfg.mcp_servers.len();

    let open_assistant_btn = Button::new(
        "ai-overview-open-assistant",
        view.msg(AiKey::ActionOpenAssistant),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Xs)
    .icon(IconName::SquareTerminal)
    .tooltip_with_shortcut(view.msg(AiKey::TooltipToggleAssistant), shortcut)
    .motion(motion)
    .on_click(dispatch(
        sink,
        AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand),
    ));

    let header_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Sparkles, ICON_SM, ct.accent))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(format!("{} · {}", view.msg(provider.key()), model_display)),
                )
                .child(
                    Badge::new(key_badge_label, ct)
                        .tone(key_badge_tone)
                        .size(ControlSize::Xs),
                ),
        )
        .child(open_assistant_btn);

    let badges_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(
                view.fmt(AiKey::overview_agent_limits(
                    cfg.max_agent_steps,
                    cfg.effective_max_agent_timeout_secs(),
                )),
                ct,
            )
            .tone(Tone::Neutral)
            .icon(IconName::ShieldCheck)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(AiKey::overview_mcp_clients(enabled_mcp, total_mcp)),
                ct,
            )
            .tone(if enabled_mcp > 0 {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .icon(IconName::Plug)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.msg(if view.mcp_server_enabled {
                    AiKey::OverviewPawshMcpOn
                } else {
                    AiKey::OverviewPawshMcpOff
                }),
                ct,
            )
            .tone(if view.mcp_server_enabled {
                Tone::Success
            } else {
                Tone::Neutral
            })
            .icon(IconName::Terminal)
            .size(ControlSize::Xs),
        );

    let summary_card = Card::new(ct)
        .gap(m.card_pad.min(8.0))
        .motion(motion)
        .child(header_row)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .font_family("monospace")
                .text_color(muted_color)
                .truncate()
                .child(base_url_display.to_string()),
        )
        .child(badges_row);

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(8.0));
    if let Some(banner) = render_feedback_banner(snap, ct, motion, sink) {
        root = root.child(banner);
    }
    root.child(summary_card).into_any_element()
}

fn render_feedback_banner(
    snap: &AiSettingsSnapshot,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let fb = snap.feedback.as_ref()?;
    let (msg, tone) = match fb {
        AiFeedback::Info(m) => (m.clone(), Tone::Accent),
        AiFeedback::Success(m) => (m.clone(), Tone::Success),
        AiFeedback::Error(m) => (m.clone(), Tone::Danger),
    };
    Some(
        Banner::new("ai-settings-feedback", msg, ct)
            .tone(tone)
            .motion(motion)
            .dismiss(IconName::Close, dispatch(sink, AiMessage::DismissFeedback))
            .into_any_element(),
    )
}

fn render_provider_section(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cfg = &snap.config;
    let provider = cfg.provider;
    let shortcut = platform_ai_shortcut();
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let mut provider_chips = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0));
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

    let fetch_label = if snap.fetching_models {
        view.msg(AiKey::StatusFetchingModels)
    } else {
        view.msg(AiKey::ActionFetchModels)
    };
    let model_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(div().flex_1().min_w(ui_rem(160.0)).child(model_input))
        .child(
            Button::new("ai-btn-fetch-models", fetch_label, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::RefreshCw)
                .disabled(snap.fetching_models)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::FetchModels)),
        );

    let mut provider_card = Card::new(ct)
        .gap(m.card_pad.min(12.0))
        .motion(motion)
        .child(provider_chips)
        .child(FormField::new(view.msg(AiKey::FieldModel), ct).child(model_row));

    if let Some(err) = &snap.model_fetch_error {
        provider_card = provider_card.child(
            Banner::new("ai-model-fetch-error", err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion)
                .dismiss(
                    IconName::Close,
                    dispatch(sink, AiMessage::DismissModelFetchError),
                ),
        );
    }

    if !snap.fetched_models.is_empty() {
        provider_card = provider_card.child(render_fetched_models_picker(
            snap, view, m, ct, motion, sink,
        ));
    }

    provider_card = provider_card.child(labeled_input(
        view.msg(AiKey::FieldBaseUrl),
        base_url_input,
        ct,
    ));
    if provider == AiProviderKind::OpenAiCompatible {
        provider_card = provider_card.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(muted_color)
                .child(view.msg(AiKey::HintOpenAiCompatUrl)),
        );
    }

    let open_assistant_btn = Button::new(
        "ai-settings-open-assistant",
        view.msg(AiKey::ActionOpenAssistant),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Xs)
    .icon(IconName::SquareTerminal)
    .tooltip_with_shortcut(view.msg(AiKey::TooltipToggleAssistant), shortcut)
    .motion(motion)
    .on_click(dispatch(
        sink,
        AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand),
    ));

    settings_section(
        SectionHeader::new(view.msg(AiKey::SectionProvider), ct)
            .trailing_element(open_assistant_btn),
        provider_card,
    )
}

fn render_credentials_section(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let provider = snap.config.provider;
    let (key_badge_label, key_badge_tone, _) = key_status_badge_spec(snap, view);

    let mut cred_card = Card::new(ct).gap(10.0).motion(motion).child(
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(ui_rem(6.0))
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

    let mut key_actions = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0));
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

    settings_section(
        SectionHeader::new(view.msg(AiKey::SectionCredentials), ct),
        cred_card,
    )
}

fn render_context_section(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cfg = &snap.config;
    settings_section(
        SectionHeader::new(view.msg(AiKey::SectionContext), ct),
        SettingsGroup::new(ct)
            .motion(motion)
            .child(
                ToggleRow::new(
                    "ai-toggle-cwd",
                    view.msg(AiKey::ToggleIncludeCwd),
                    cfg.include_cwd_context,
                    ct,
                )
                .group_position(GroupRowPosition::from_index(0, 4))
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
                .group_position(GroupRowPosition::from_index(1, 4))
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
                .group_position(GroupRowPosition::from_index(2, 4))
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
                .group_position(GroupRowPosition::from_index(3, 4))
                .motion(motion)
                .on_toggle(dispatch(sink, AiMessage::ToggleAllowHttp)),
            ),
    )
}

fn render_pawsh_mcp_server_section(
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let enabled = view.mcp_server_enabled;
    let sink_mcp = Rc::clone(sink);
    let status_badge = Badge::new(
        view.msg(if enabled {
            AiAgentKey::PawshMcpServerBadgeOn
        } else {
            AiAgentKey::PawshMcpServerBadgeOff
        }),
        ct,
    )
    .tone(if enabled {
        Tone::Success
    } else {
        Tone::Neutral
    })
    .size(ControlSize::Xs);

    settings_section(
        SectionHeader::new(view.msg(AiAgentKey::SectionPawshMcpServer), ct)
            .icon(IconName::Terminal)
            .trailing_element(status_badge),
        SettingsGroup::new(ct).motion(motion).child(
            ToggleRow::new(
                "ai-pawsh-mcp-server-enabled",
                view.msg(AiAgentKey::PawshMcpServerTitle),
                enabled,
                ct,
            )
            .subtitle(view.msg(AiAgentKey::PawshMcpServerDesc))
            .group_position(GroupRowPosition::Only)
            .motion(motion)
            .on_toggle(move |window, cx| {
                sink_mcp(HostAction::SetMcpServerEnabled(!enabled), window, cx);
            }),
        ),
    )
}

fn render_reset_footer(
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_end()
        .child(
            Button::new("ai-btn-reset", view.msg(AiKey::ActionResetDefaults), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ResetDefaults)),
        )
        .into_any_element()
}

/// Renders a drilled-in macOS-style sub-section of Preferences -> AI Assistant.
pub fn render_settings_sub_section(
    sub_section_id: &str,
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0));

    if let Some(banner) = render_feedback_banner(snap, ct, motion, sink) {
        root = root.child(banner);
    }

    match sub_section_id {
        SUB_PROVIDER => Some(
            root.child(render_provider_section(snap, view, m, ct, motion, sink))
                .child(render_credentials_section(snap, view, ct, motion, sink))
                .child(render_reset_footer(view, ct, motion, sink))
                .into_any_element(),
        ),
        SUB_LIMITS_PRICING => Some(
            root.child(settings_section(
                SectionHeader::new(view.msg(AiKey::SectionLimits), ct),
                render_limits_settings_card(snap, view, m, ct, motion, sink),
            ))
            .child(settings_section(
                SectionHeader::new(view.msg(AiKey::SectionPricing), ct),
                render_pricing_settings_card(snap, view, m, ct, motion, sink),
            ))
            .into_any_element(),
        ),
        SUB_SAFETY => Some(
            root.child(render_context_section(snap, view, ct, motion, sink))
                .child(settings_section(
                    SectionHeader::new(view.msg(AiKey::SectionRedaction), ct),
                    render_redaction_settings_card(snap, view, ct, motion, sink),
                ))
                .into_any_element(),
        ),
        SUB_AGENT_MCP => Some(
            root.child(settings_section(
                SectionHeader::new(view.msg(AiAgentKey::SectionAgent), ct),
                render_agent_settings_card(snap, view, m, ct, motion, sink),
            ))
            .child(render_pawsh_mcp_server_section(view, ct, motion, sink))
            .child(settings_section(
                SectionHeader::new(view.msg(AiAgentKey::SectionMcp), ct),
                render_mcp_settings_card(snap, view, m, ct, motion, sink),
            ))
            .into_any_element(),
        ),
        _ => None,
    }
}

pub fn render_settings_tab(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0));

    if let Some(banner) = render_feedback_banner(snap, ct, motion, sink) {
        root = root.child(banner);
    }

    root.child(render_provider_section(snap, view, m, ct, motion, sink))
        .child(settings_section(
            SectionHeader::new(view.msg(AiKey::SectionLimits), ct),
            render_limits_settings_card(snap, view, m, ct, motion, sink),
        ))
        .child(render_credentials_section(snap, view, ct, motion, sink))
        .child(render_context_section(snap, view, ct, motion, sink))
        .child(settings_section(
            SectionHeader::new(view.msg(AiKey::SectionPricing), ct),
            render_pricing_settings_card(snap, view, m, ct, motion, sink),
        ))
        .child(settings_section(
            SectionHeader::new(view.msg(AiKey::SectionRedaction), ct),
            render_redaction_settings_card(snap, view, ct, motion, sink),
        ))
        .child(settings_section(
            SectionHeader::new(view.msg(AiAgentKey::SectionAgent), ct),
            render_agent_settings_card(snap, view, m, ct, motion, sink),
        ))
        .child(render_pawsh_mcp_server_section(view, ct, motion, sink))
        .child(settings_section(
            SectionHeader::new(view.msg(AiAgentKey::SectionMcp), ct),
            render_mcp_settings_card(snap, view, m, ct, motion, sink),
        ))
        .child(render_reset_footer(view, ct, motion, sink))
        .into_any_element()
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

struct FetchedModelItem {
    id: String,
    label: String,
    selected: bool,
}

fn render_fetched_models_picker(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let active_model = snap.config.active_profile().model;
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

    let models_rc: Rc<Vec<FetchedModelItem>> = Rc::new(
        snap.fetched_models
            .iter()
            .map(|model| {
                let label = match &model.display_name {
                    Some(display) if display != &model.id => format!("{} ({})", model.id, display),
                    _ => model.id.clone(),
                };
                FetchedModelItem {
                    id: model.id.clone(),
                    label,
                    selected: model.id == active_model,
                }
            })
            .collect(),
    );
    let pair_rows = models_rc.len().div_ceil(2);
    let comp_copy = *ct;
    let list_sink = Rc::clone(sink);

    let models_list = VirtualList::uniform_measured_item(
        "ai-fetched-models-scroll",
        pair_rows,
        move |row_ix, _, _| {
            let left_idx = row_ix * 2;
            let right_idx = left_idx + 1;
            let mut row = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(5.0));
            for idx in [left_idx, right_idx] {
                if let Some(model) = models_rc.get(idx) {
                    row = row.child(
                        div().flex_1().min_w(ui_rem(0.0)).child(
                            Chip::new(("ai-model-pick", idx), model.label.clone(), &comp_copy)
                                .active(model.selected)
                                .bordered(true)
                                .size(ControlSize::Xs)
                                .max_width(240.0)
                                .motion(motion)
                                .on_click(dispatch(
                                    &list_sink,
                                    AiMessage::SelectModel(model.id.clone()),
                                )),
                        ),
                    );
                } else {
                    row = row.child(div().flex_1().min_w(ui_rem(0.0)));
                }
            }
            row.into_any_element()
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .row_gap(ui_rem(5.0))
    .motion(motion)
    .w_full()
    .min_w(ui_rem(0.0))
    .max_h(ui_rem(148.0))
    .p(ui_rem(m.list_row_px))
    .rounded(ui_rem(m.radius_sm))
    .bg(ct.control_bg)
    .border_1()
    .border_color(border_col);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.5))
                .text_color(muted_color)
                .child(view.fmt(AiKey::models_available_count(snap.fetched_models.len()))),
        )
        // Wrap the scrollable `VirtualList` in a non-scroll container so Taffy's
        // `flex_col` intrinsic sizing honors `max_h` instead of inflating parent
        // cards with unclamped `flex_basis` blank space.
        .child(div().w_full().min_w(ui_rem(0.0)).child(models_list))
        .into_any_element()
}

fn render_limits_settings_card(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cfg = &snap.config;
    let provider = cfg.provider;
    let profile = cfg.active_profile();
    let max_temp = provider.max_temperature();
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    // 1. Max output tokens input + quick presets
    let max_tok_field = &snap.inputs.settings_max_tokens;
    let sink_tok_sel = Rc::clone(sink);
    let max_tok_input = TextInput::new(
        "ai-settings-max-tokens-input",
        max_tok_field.text().to_string(),
        ct,
    )
    .placeholder("2048")
    .focused(snap.inputs.focused == Some(AiInputFocus::SettingsMaxTokens))
    .selection(max_tok_field.selection_anchor(), max_tok_field.cursor())
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(dispatch(
        sink,
        AiMessage::FocusInput(Some(AiInputFocus::SettingsMaxTokens)),
    ))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sink_tok_sel(
            ACTIONS.message(AiMessage::SetSelection {
                focus: AiInputFocus::SettingsMaxTokens,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    let mut max_tok_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(div().w(ui_rem(112.0)).flex_shrink_0().child(max_tok_input));

    for preset in [1024_u32, 2048, 4096, 8192] {
        max_tok_row = max_tok_row.child(
            Chip::new(
                SharedString::from(format!("ai-max-tok-preset-{preset}")),
                preset.to_string(),
                ct,
            )
            .active(profile.max_tokens == preset)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SetMaxTokensPreset(preset))),
        );
    }

    let max_tokens_form = FormField::new(view.msg(AiKey::FieldMaxTokens), ct)
        .description(view.msg(AiKey::DescMaxTokens))
        .child(max_tok_row);

    // 2. Temperature continuous slider + 0.1 numeric stepper
    let norm_temp = if max_temp > MIN_TEMPERATURE {
        ((profile.temperature - MIN_TEMPERATURE) / (max_temp - MIN_TEMPERATURE)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sink_slider = Rc::clone(sink);
    let on_temp_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let raw = MIN_TEMPERATURE + t.clamp(0.0, 1.0) * (max_temp - MIN_TEMPERATURE);
        let rounded = (raw * 20.0).round() / 20.0;
        sink_slider(
            ACTIONS.message(AiMessage::SetTemperature(rounded)),
            window,
            cx,
        );
    });

    let temp_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(140.0))
                .child(Slider::new("ai-temp-slider", norm_temp, ct, on_temp_pick).motion(motion)),
        )
        .child(
            NumericStepper::new(
                "ai-temp-stepper",
                format!("{:.2}", profile.temperature),
                IconName::Minus,
                IconName::Plus,
                ct,
            )
            .size(ControlSize::Sm)
            .min_value_width(42.0)
            .can_decrement(profile.temperature > MIN_TEMPERATURE + 0.001)
            .can_increment(profile.temperature < max_temp - 0.001)
            .motion(motion)
            .on_decrement(dispatch(sink, AiMessage::StepTemperature(-0.1)))
            .on_increment(dispatch(sink, AiMessage::StepTemperature(0.1))),
        );

    let max_temp_str = format!("{max_temp:.1}");
    let mut temp_col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap))
        .child(
            FormField::new(view.msg(AiKey::FieldTemperature), ct)
                .description(view.fmt(AiKey::desc_temperature_range(&max_temp_str)))
                .child(temp_row),
        );

    if model_omits_temperature(provider, &profile.model) {
        temp_col = temp_col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.5))
                .text_color(muted_color)
                .child(view.msg(AiKey::HintReasoningTempOmitted)),
        );
    }

    // 3. Automatic 429 / 5xx retries stepper
    let retries_form = FormField::new(view.msg(AiKey::FieldMaxRetries), ct)
        .description(view.msg(AiKey::DescMaxRetries))
        .child(
            div().w_full().flex().items_center().child(
                NumericStepper::new(
                    "ai-retries-stepper",
                    cfg.max_retries.to_string(),
                    IconName::Minus,
                    IconName::Plus,
                    ct,
                )
                .size(ControlSize::Sm)
                .min_value_width(32.0)
                .can_decrement(cfg.max_retries > 0)
                .can_increment(cfg.max_retries < MAX_RETRIES_CAP)
                .motion(motion)
                .on_decrement(dispatch(sink, AiMessage::StepMaxRetries(-1)))
                .on_increment(dispatch(sink, AiMessage::StepMaxRetries(1))),
            ),
        );

    Card::new(ct)
        .gap(m.card_pad.min(12.0))
        .motion(motion)
        .child(max_tokens_form)
        .child(Divider::horizontal(ct))
        .child(temp_col)
        .child(Divider::horizontal(ct))
        .child(retries_form)
        .into_any_element()
}

fn render_pricing_settings_card(
    snap: &AiSettingsSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cfg = &snap.config;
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

    let build_price_input = |id: &'static str, focus: AiInputFocus, placeholder: SharedString| {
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
    };

    let editor_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap))
        .child(div().flex_1().min_w(ui_rem(140.0)).child(build_price_input(
            "ai-price-model-input",
            AiInputFocus::SettingsPriceModel,
            view.msg(AiKey::PlaceholderPriceModel),
        )))
        .child(
            div()
                .w(ui_rem(86.0))
                .flex_shrink_0()
                .child(build_price_input(
                    "ai-price-in-input",
                    AiInputFocus::SettingsPriceInput,
                    view.msg(AiKey::PlaceholderPriceInput),
                )),
        )
        .child(
            div()
                .w(ui_rem(86.0))
                .flex_shrink_0()
                .child(build_price_input(
                    "ai-price-out-input",
                    AiInputFocus::SettingsPriceOutput,
                    view.msg(AiKey::PlaceholderPriceOutput),
                )),
        )
        .child(
            Button::new("ai-btn-save-price", view.msg(AiKey::ActionSavePrice), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Plus)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::SaveModelPrice)),
        );

    let mut editor_form = FormField::new(view.msg(AiKey::FieldPriceEditor), ct).child(editor_row);
    if let Some(err) = &snap.inputs.price_error {
        editor_form = editor_form.error(err.clone());
    }

    let entries = Rc::new(effective_pricing_entries(&cfg.model_prices));
    let comp_copy = *ct;
    let row_px = m.list_row_px;
    let row_py = m.list_row_py;
    let radius_sm = m.radius_sm;
    let input_gap = m.input_gap;
    let custom_badge_label = view.msg(AiKey::BadgeCustomPrice);
    let edit_tip = view.msg(AiKey::ActionEditPrice);
    let remove_tip = view.msg(AiKey::ActionRemovePrice);
    let list_sink = Rc::clone(sink);

    let pricing_list = VirtualList::uniform_measured_item(
        "ai-pricing-table-scroll",
        entries.len(),
        move |idx, _, _| {
            let Some(entry) = entries.get(idx) else {
                return div().into_any_element();
            };
            let mut trailing = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_family("monospace")
                        .text_color(muted_color)
                        .whitespace_nowrap()
                        .child(format_rate_pair(&entry.pricing)),
                )
                .child(
                    IconButton::new(("ai-price-edit", idx), IconName::Edit, &comp_copy)
                        .variant(ButtonVariant::Ghost)
                        .icon_size(ICON_SM)
                        .box_size(20.0)
                        .tooltip(edit_tip.clone())
                        .motion(motion)
                        .on_click(dispatch(
                            &list_sink,
                            AiMessage::EditModelPrice(entry.model.clone()),
                        )),
                );

            if entry.is_custom {
                trailing = trailing.child(
                    IconButton::new(("ai-price-del", idx), IconName::Trash, &comp_copy)
                        .variant(ButtonVariant::Ghost)
                        .icon_size(ICON_SM)
                        .box_size(20.0)
                        .tooltip(remove_tip.clone())
                        .motion(motion)
                        .on_click(dispatch(
                            &list_sink,
                            AiMessage::DeleteModelPrice(entry.model.clone()),
                        )),
                );
            }

            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(row_px))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(comp_copy.control_bg)
                .border_1()
                .border_color(border_col)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(input_gap))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.0))
                                .font_family("monospace")
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(comp_copy.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(entry.model.clone()),
                        )
                        .child(if entry.is_custom {
                            Badge::new(custom_badge_label.clone(), &comp_copy)
                                .tone(Tone::Accent)
                                .size(ControlSize::Xs)
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }),
                )
                .child(trailing)
                .into_any_element()
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .row_gap(ui_rem(4.0))
    .motion(motion)
    .w_full()
    .min_w(ui_rem(0.0))
    .max_h(ui_rem(196.0));

    Card::new(ct)
        .gap(m.card_pad.min(12.0))
        .motion(motion)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.5))
                .text_color(muted_color)
                .child(view.msg(AiKey::PricingOverview)),
        )
        .child(editor_form)
        // Wrap the scrollable `VirtualList` in a non-scroll container so Taffy's
        // `flex_col` intrinsic sizing honors `max_h(196)` instead of adding the full
        // unclamped 22+ row `flex_basis` as empty blank space below the reset button.
        .child(div().w_full().min_w(ui_rem(0.0)).child(pricing_list))
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "ai-btn-reset-prices",
                    view.msg(AiKey::ActionResetPrices),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::RotateCcw)
                .disabled(cfg.model_prices.is_empty())
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ResetModelPrices)),
            ),
        )
        .into_any_element()
}
