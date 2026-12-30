//! Preferences → Notifications remote push channels UI section (`ntfy`, `Webhook`, `Slack`,
//! `Telegram`), event routing toggles, OS keychain credential controls, and per-channel test
//! buttons. Respects `DensityMetrics`, `ui_rem`, and all 4 High-Contrast themes.

use crate::PLUGIN_ID;
use crate::credentials::PushSecretSlot;
use crate::i18n::NotificationsKey;
use crate::push::{NtfyPriority, PushChannelKind};
use crate::state::{NotificationInputField, NotificationsMessage, NotificationsState};
use gpui_kit::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Chip, ControlSize, FormField, GroupRowPosition,
    SecretInput, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingsGroup,
    TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::collections::HashMap;
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Live form editor buffers owned by `NotificationsUiPlugin` for Preferences → Notifications.
#[derive(Debug)]
pub struct NotificationFormInputs {
    pub ignored_commands: TextEditState,
    pub ntfy_server_url: TextEditState,
    pub ntfy_topic: TextEditState,
    pub ntfy_tags: TextEditState,
    pub ntfy_token: TextEditState,
    pub webhook_url: TextEditState,
    pub webhook_auth_header: TextEditState,
    pub webhook_auth_token: TextEditState,
    pub slack_webhook_url: TextEditState,
    pub telegram_chat_id: TextEditState,
    pub telegram_bot_token: TextEditState,
    pub focused: Option<NotificationInputField>,
    pub reveal_secret: HashMap<PushSecretSlot, bool>,
}

impl NotificationFormInputs {
    pub fn from_config(cfg: &crate::state::NotificationsConfig) -> Self {
        Self {
            ignored_commands: TextEditState::new(crate::state::format_ignored_commands_csv(
                &cfg.ignored_commands,
            )),
            ntfy_server_url: TextEditState::new(cfg.push.ntfy.server_url.clone()),
            ntfy_topic: TextEditState::new(cfg.push.ntfy.topic.clone()),
            ntfy_tags: TextEditState::new(cfg.push.ntfy.tags.clone()),
            ntfy_token: TextEditState::new(String::new()),
            webhook_url: TextEditState::new(cfg.push.webhook.url.clone()),
            webhook_auth_header: TextEditState::new(cfg.push.webhook.auth_header_name.clone()),
            webhook_auth_token: TextEditState::new(String::new()),
            slack_webhook_url: TextEditState::new(String::new()),
            telegram_chat_id: TextEditState::new(cfg.push.telegram.chat_id.clone()),
            telegram_bot_token: TextEditState::new(String::new()),
            focused: None,
            reveal_secret: HashMap::new(),
        }
    }

    /// Synchronizes all non-secret inputs from `cfg` without touching secret edit buffers.
    pub fn sync_non_secret_from_config(&mut self, cfg: &crate::state::NotificationsConfig) {
        let csv = crate::state::format_ignored_commands_csv(&cfg.ignored_commands);
        self.ignored_commands.sync_text(&csv);
        self.ntfy_server_url.sync_text(&cfg.push.ntfy.server_url);
        self.ntfy_topic.sync_text(&cfg.push.ntfy.topic);
        self.ntfy_tags.sync_text(&cfg.push.ntfy.tags);
        self.webhook_url.sync_text(&cfg.push.webhook.url);
        self.webhook_auth_header
            .sync_text(&cfg.push.webhook.auth_header_name);
        self.telegram_chat_id.sync_text(&cfg.push.telegram.chat_id);
    }

    pub fn field(&self, f: NotificationInputField) -> &TextEditState {
        match f {
            NotificationInputField::IgnoredCommands => &self.ignored_commands,
            NotificationInputField::NtfyServerUrl => &self.ntfy_server_url,
            NotificationInputField::NtfyTopic => &self.ntfy_topic,
            NotificationInputField::NtfyTags => &self.ntfy_tags,
            NotificationInputField::NtfyToken => &self.ntfy_token,
            NotificationInputField::WebhookUrl => &self.webhook_url,
            NotificationInputField::WebhookAuthHeader => &self.webhook_auth_header,
            NotificationInputField::WebhookAuthToken => &self.webhook_auth_token,
            NotificationInputField::SlackWebhookUrl => &self.slack_webhook_url,
            NotificationInputField::TelegramChatId => &self.telegram_chat_id,
            NotificationInputField::TelegramBotToken => &self.telegram_bot_token,
        }
    }

    pub fn field_mut(&mut self, f: NotificationInputField) -> &mut TextEditState {
        match f {
            NotificationInputField::IgnoredCommands => &mut self.ignored_commands,
            NotificationInputField::NtfyServerUrl => &mut self.ntfy_server_url,
            NotificationInputField::NtfyTopic => &mut self.ntfy_topic,
            NotificationInputField::NtfyTags => &mut self.ntfy_tags,
            NotificationInputField::NtfyToken => &mut self.ntfy_token,
            NotificationInputField::WebhookUrl => &mut self.webhook_url,
            NotificationInputField::WebhookAuthHeader => &mut self.webhook_auth_header,
            NotificationInputField::WebhookAuthToken => &mut self.webhook_auth_token,
            NotificationInputField::SlackWebhookUrl => &mut self.slack_webhook_url,
            NotificationInputField::TelegramChatId => &mut self.telegram_chat_id,
            NotificationInputField::TelegramBotToken => &mut self.telegram_bot_token,
        }
    }

    pub fn secret_field_mut(&mut self, slot: PushSecretSlot) -> &mut TextEditState {
        match slot {
            PushSecretSlot::NtfyToken => &mut self.ntfy_token,
            PushSecretSlot::WebhookAuthToken => &mut self.webhook_auth_token,
            PushSecretSlot::SlackWebhookUrl => &mut self.slack_webhook_url,
            PushSecretSlot::TelegramBotToken => &mut self.telegram_bot_token,
        }
    }

    #[inline]
    pub fn is_revealed(&self, slot: PushSecretSlot) -> bool {
        self.reveal_secret.get(&slot).copied().unwrap_or(false)
    }

    /// Wipes all in-memory secret text buffers safely via [`TextEditState::zeroize_and_clear`].
    pub fn zeroize_all_secrets(&mut self) {
        self.ntfy_token.zeroize_and_clear();
        self.webhook_auth_token.zeroize_and_clear();
        self.slack_webhook_url.zeroize_and_clear();
        self.telegram_bot_token.zeroize_and_clear();
        self.reveal_secret.clear();
    }
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: NotificationsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

fn channel_label(channel: PushChannelKind, view: &WorkspaceRenderView<'_>) -> SharedString {
    match channel {
        PushChannelKind::Ntfy => view.msg(NotificationsKey::SettingsPushChannelNtfy),
        PushChannelKind::Webhook => view.msg(NotificationsKey::SettingsPushChannelWebhook),
        PushChannelKind::Slack => view.msg(NotificationsKey::SettingsPushChannelSlack),
        PushChannelKind::Telegram => view.msg(NotificationsKey::SettingsPushChannelTelegram),
    }
}

fn build_text_field(
    id: &'static str,
    field: NotificationInputField,
    label: SharedString,
    placeholder: SharedString,
    inputs: &NotificationFormInputs,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let state = inputs.field(field);
    let sel_sink = Rc::clone(sink);
    let input = TextInput::from_state(id, state, ct)
        .placeholder(placeholder)
        .focused(inputs.focused == Some(field))
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(
            sink,
            NotificationsMessage::FocusField(Some(field)),
        ))
        .on_clear(dispatch_msg(sink, NotificationsMessage::ClearField(field)))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(NotificationsMessage::SetFieldSelection {
                    field,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });
    FormField::new(label, ct).child(input).into_any_element()
}

struct SecretFieldSpec {
    id: &'static str,
    field: NotificationInputField,
    slot: PushSecretSlot,
    label: SharedString,
    placeholder: SharedString,
    required_for_channel: bool,
}

fn build_secret_controls(
    spec: SecretFieldSpec,
    state: &NotificationsState,
    inputs: &NotificationFormInputs,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let SecretFieldSpec {
        id,
        field,
        slot,
        label,
        placeholder,
        required_for_channel,
    } = spec;
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let stored = state.keychain_presence.has(slot);
    let revealed = inputs.is_revealed(slot);
    let edit = inputs.field(field);
    let sel_sink = Rc::clone(sink);

    let (badge_label, badge_tone) = if stored {
        (
            view.msg(NotificationsKey::SettingsPushKeychainStored),
            Tone::Success,
        )
    } else {
        (
            view.msg(NotificationsKey::SettingsPushKeychainMissing),
            if required_for_channel {
                Tone::Warning
            } else {
                Tone::Neutral
            },
        )
    };

    let secret_input = SecretInput::new(
        id,
        edit.text().to_string(),
        revealed,
        IconName::Eye,
        IconName::EyeOff,
        ct,
    )
    .placeholder(placeholder)
    .focused(inputs.focused == Some(field))
    .selection(edit.selection_anchor(), edit.cursor())
    .size(ControlSize::Sm)
    .leading_icon(IconName::Key)
    .motion(motion)
    .on_focus(dispatch_msg(
        sink,
        NotificationsMessage::FocusField(Some(field)),
    ))
    .on_toggle_reveal(dispatch_msg(
        sink,
        NotificationsMessage::ToggleSecretReveal(slot),
    ))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(NotificationsMessage::SetFieldSelection {
                field,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    let save_id = SharedString::from(format!("{id}-save"));
    let clear_id = SharedString::from(format!("{id}-clear"));
    let has_draft = !edit.text().trim().is_empty();

    let btn_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(m.input_gap))
        .child(
            Badge::new(badge_label, ct)
                .tone(badge_tone)
                .icon(if stored {
                    IconName::Lock
                } else {
                    IconName::Key
                })
                .size(ControlSize::Xs),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(m.input_gap))
                .child(
                    Button::new(
                        save_id,
                        view.msg(NotificationsKey::SettingsPushSaveSecret),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::Lock)
                    .disabled(!has_draft)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        NotificationsMessage::SaveChannelSecret(slot),
                    )),
                )
                .child(
                    Button::new(
                        clear_id,
                        view.msg(NotificationsKey::SettingsPushClearSecret),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Trash)
                    .disabled(!stored && !has_draft)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        NotificationsMessage::ClearChannelSecret(slot),
                    )),
                ),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap))
        .child(FormField::new(label, ct).child(secret_input))
        .child(btn_row)
        .into_any_element()
}

/// Renders the entire Remote Push Channels section inside Preferences → Notifications.
pub fn render_remote_push_section(
    state: &NotificationsState,
    inputs: &NotificationFormInputs,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let push = &state.config.push;
    let routing = &push.routing;
    let selected = state.selected_push_channel;
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let section_header = SectionHeader::new(view.msg(NotificationsKey::SettingsSectionPush), ct)
        .icon(IconName::Send)
        .trailing_element(
            Badge::new(view.msg(NotificationsKey::SettingsPushSecurityBadge), ct)
                .tone(Tone::Success)
                .icon(IconName::ShieldCheck)
                .size(ControlSize::Xs),
        );

    // 1. Per-event routing switches (4 individually toggleable event classes)
    let routing_card = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "notif-push-on-cmd",
                view.msg(NotificationsKey::SettingsPushOnCommandTitle),
                routing.on_command_finished,
                ct,
            )
            .group_position(GroupRowPosition::from_index(0, 4))
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetPushOnCommandFinished(!routing.on_command_finished),
            )),
        )
        .child(
            ToggleRow::new(
                "notif-push-on-trigger",
                view.msg(NotificationsKey::SettingsPushOnTriggerTitle),
                routing.on_trigger_match,
                ct,
            )
            .group_position(GroupRowPosition::from_index(1, 4))
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetPushOnTriggerMatch(!routing.on_trigger_match),
            )),
        )
        .child(
            ToggleRow::new(
                "notif-push-on-silence",
                view.msg(NotificationsKey::SettingsPushOnSilenceTitle),
                routing.on_silence_alert,
                ct,
            )
            .group_position(GroupRowPosition::from_index(2, 4))
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetPushOnSilenceAlert(!routing.on_silence_alert),
            )),
        )
        .child(
            ToggleRow::new(
                "notif-push-on-activity",
                view.msg(NotificationsKey::SettingsPushOnActivityTitle),
                routing.on_activity_alert,
                ct,
            )
            .group_position(GroupRowPosition::from_index(3, 4))
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetPushOnActivityAlert(!routing.on_activity_alert),
            )),
        );

    // 2. Channel selector chips (ntfy / Webhook / Slack / Telegram)
    let mut channel_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(m.input_gap));
    for channel in PushChannelKind::ALL {
        let enabled = push.is_channel_enabled(channel);
        let label = channel_label(channel, view);
        let chip_label = if enabled {
            SharedString::from(format!("{label} ●"))
        } else {
            label
        };
        channel_chips = channel_chips.child(
            Chip::new(
                SharedString::from(format!("notif-push-chip-{}", channel.slug())),
                chip_label,
                ct,
            )
            .active(selected == channel)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                NotificationsMessage::SelectPushChannel(channel),
            )),
        );
    }

    // 3. Active channel editor card (`SettingsGroup` keeps ToggleRows flush with FormFields)
    let chan_name = channel_label(selected, view);
    let chan_enabled = push.is_channel_enabled(selected);
    let mut chan_card = SettingsGroup::new(ct).motion(motion).child(
        ToggleRow::new(
            SharedString::from(format!("notif-push-enable-{}", selected.slug())),
            view.fmt(NotificationsKey::settings_push_channel_enable(
                chan_name.as_ref(),
            )),
            chan_enabled,
            ct,
        )
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            NotificationsMessage::SetPushChannelEnabled {
                channel: selected,
                enabled: !chan_enabled,
            },
        )),
    );

    if selected == PushChannelKind::Webhook {
        chan_card = chan_card.child(
            ToggleRow::new(
                "notif-webhook-bearer",
                view.msg(NotificationsKey::SettingsPushWebhookBearer),
                push.webhook.use_bearer_prefix,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetWebhookUseBearer(!push.webhook.use_bearer_prefix),
            )),
        );
    }

    let mut form_body = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(m.row_pad_x))
        .py(ui_rem(m.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap.max(8.0)));

    match selected {
        PushChannelKind::Ntfy => {
            let prio_items = vec![
                SegmentedItem::new(view.msg(NotificationsKey::SettingsPushNtfyPriorityMin)),
                SegmentedItem::new(view.msg(NotificationsKey::SettingsPushNtfyPriorityLow)),
                SegmentedItem::new(view.msg(NotificationsKey::SettingsPushNtfyPriorityDefault)),
                SegmentedItem::new(view.msg(NotificationsKey::SettingsPushNtfyPriorityHigh)),
                SegmentedItem::new(view.msg(NotificationsKey::SettingsPushNtfyPriorityUrgent)),
            ];
            let prio_sink = Rc::clone(sink);
            let prio_ctrl = SegmentedControl::new(
                "notif-push-ntfy-priority",
                prio_items,
                push.ntfy.priority.index(),
                ct,
            )
            .size(ControlSize::Sm)
            .pill_style(SegmentedPillStyle::Elevated)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(p) = NtfyPriority::from_index(idx) {
                    prio_sink(
                        ACTIONS.message(NotificationsMessage::SetNtfyPriority(p)),
                        window,
                        cx,
                    );
                }
            });

            form_body = form_body
                .child(build_text_field(
                    "notif-ntfy-server-input",
                    NotificationInputField::NtfyServerUrl,
                    view.msg(NotificationsKey::SettingsPushNtfyServer),
                    view.msg(NotificationsKey::SettingsPushNtfyServerPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(build_text_field(
                    "notif-ntfy-topic-input",
                    NotificationInputField::NtfyTopic,
                    view.msg(NotificationsKey::SettingsPushNtfyTopic),
                    view.msg(NotificationsKey::SettingsPushNtfyTopicPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(
                    FormField::new(view.msg(NotificationsKey::SettingsPushNtfyPriority), ct)
                        .child(prio_ctrl),
                )
                .child(build_text_field(
                    "notif-ntfy-tags-input",
                    NotificationInputField::NtfyTags,
                    view.msg(NotificationsKey::SettingsPushNtfyTags),
                    view.msg(NotificationsKey::SettingsPushNtfyTagsPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(build_secret_controls(
                    SecretFieldSpec {
                        id: "notif-ntfy-token-input",
                        field: NotificationInputField::NtfyToken,
                        slot: PushSecretSlot::NtfyToken,
                        label: view.msg(NotificationsKey::SettingsPushNtfyToken),
                        placeholder: view.msg(NotificationsKey::SettingsPushNtfyTokenPlaceholder),
                        required_for_channel: false,
                    },
                    state,
                    inputs,
                    view,
                    sink,
                ));
        }
        PushChannelKind::Webhook => {
            form_body = form_body
                .child(build_text_field(
                    "notif-webhook-url-input",
                    NotificationInputField::WebhookUrl,
                    view.msg(NotificationsKey::SettingsPushWebhookUrl),
                    view.msg(NotificationsKey::SettingsPushWebhookUrlPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(build_text_field(
                    "notif-webhook-header-input",
                    NotificationInputField::WebhookAuthHeader,
                    view.msg(NotificationsKey::SettingsPushWebhookHeader),
                    view.msg(NotificationsKey::SettingsPushWebhookHeaderPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(build_secret_controls(
                    SecretFieldSpec {
                        id: "notif-webhook-secret-input",
                        field: NotificationInputField::WebhookAuthToken,
                        slot: PushSecretSlot::WebhookAuthToken,
                        label: view.msg(NotificationsKey::SettingsPushWebhookSecret),
                        placeholder: view
                            .msg(NotificationsKey::SettingsPushWebhookSecretPlaceholder),
                        required_for_channel: false,
                    },
                    state,
                    inputs,
                    view,
                    sink,
                ));
        }
        PushChannelKind::Slack => {
            form_body = form_body
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(muted_color)
                        .child(view.msg(NotificationsKey::SettingsPushSlackHint)),
                )
                .child(build_secret_controls(
                    SecretFieldSpec {
                        id: "notif-slack-url-input",
                        field: NotificationInputField::SlackWebhookUrl,
                        slot: PushSecretSlot::SlackWebhookUrl,
                        label: view.msg(NotificationsKey::SettingsPushSlackUrl),
                        placeholder: view.msg(NotificationsKey::SettingsPushSlackUrlPlaceholder),
                        required_for_channel: true,
                    },
                    state,
                    inputs,
                    view,
                    sink,
                ));
        }
        PushChannelKind::Telegram => {
            form_body = form_body
                .child(build_text_field(
                    "notif-telegram-chat-id-input",
                    NotificationInputField::TelegramChatId,
                    view.msg(NotificationsKey::SettingsPushTelegramChatId),
                    view.msg(NotificationsKey::SettingsPushTelegramChatIdPlaceholder),
                    inputs,
                    view,
                    sink,
                ))
                .child(build_secret_controls(
                    SecretFieldSpec {
                        id: "notif-telegram-token-input",
                        field: NotificationInputField::TelegramBotToken,
                        slot: PushSecretSlot::TelegramBotToken,
                        label: view.msg(NotificationsKey::SettingsPushTelegramToken),
                        placeholder: view
                            .msg(NotificationsKey::SettingsPushTelegramTokenPlaceholder),
                        required_for_channel: true,
                    },
                    state,
                    inputs,
                    view,
                    sink,
                ));
        }
    }

    // Per-channel "Send Test Notification" action row with exact delivery feedback
    let is_testing = state.push_testing.get(&selected).copied().unwrap_or(false);
    let test_label = if is_testing {
        view.msg(NotificationsKey::SettingsPushSendingTest)
    } else {
        view.msg(NotificationsKey::SettingsPushSendTest)
    };
    let mut test_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(m.input_gap))
        .child(
            Button::new(
                SharedString::from(format!("notif-push-test-{}", selected.slug())),
                test_label,
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Send)
            .disabled(is_testing)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                NotificationsMessage::SendChannelTest(selected),
            )),
        );

    if let Some(status) = state.push_channel_status.get(&selected) {
        test_row = test_row.child(
            Badge::new(status.message.clone(), ct)
                .tone(if status.is_error {
                    Tone::Danger
                } else {
                    Tone::Success
                })
                .icon(if status.is_error {
                    IconName::AlertCircle
                } else {
                    IconName::Check
                })
                .size(ControlSize::Xs),
        );
    }

    chan_card = chan_card.child(form_body.child(test_row));

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(section_header);

    if let Some(banner) = &state.push_banner {
        root = root.child(
            Banner::new("notif-push-feedback-banner", banner.message.clone(), ct)
                .tone(if banner.is_error {
                    Tone::Danger
                } else {
                    Tone::Success
                })
                .icon(if banner.is_error {
                    IconName::AlertCircle
                } else {
                    IconName::Check
                })
                .motion(motion)
                .dismiss(
                    IconName::Close,
                    dispatch_msg(sink, NotificationsMessage::DismissPushBanner),
                ),
        );
    }

    root.child(routing_card)
        .child(channel_chips)
        .child(chan_card)
        .into_any_element()
}
