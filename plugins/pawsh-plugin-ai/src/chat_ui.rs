//! GPUI 0.3 Multi-Turn Chat panel (`AiOverlayMode::Chat`) for `pawsh.ai`.
//!
//! Features:
//! - Per-Session vs Per-Workspace conversation scope selector + storage encryption status pill
//! - Conversation switcher pills with **New**, inline **Rename**, and two-step confirmed **Delete**
//! - Explicit banners for Vault Locked or persistence/decrypt errors (never silent empty state!)
//! - Scrollable message timeline with pure-Rust Markdown rendering, per-message collapsible
//!   `<think>` / reasoning disclosures, live streaming assistant bubble, and safe Insert/Copy
//!   fenced code blocks (never auto-executed, enforcing PROD/STAGING elevated review)
//! - Interactive attachable context chips bar (Selection, Last Command Block, CWD, Git Status,
//!   Recent Errors — all P1.5-redacted)
//! - Live redaction count & collapsible "Preview what will be sent" disclosure
//! - Accessible chat composer with Send / Stop button across Dark, Light, all 4 High-Contrast
//!   themes, Comfortable/Compact density, 1.0x/1.5x scale, and `en` / `zh-CN`.

use crate::PLUGIN_ID;
use crate::chat::{
    ChatConversation, ChatPersistenceError, ChatScope, ChatScopeKind, ChatStorageMode, ChatTurn,
    STREAMING_REASONING_ID,
};
use crate::config::EnvironmentTier;
use crate::context_chips::{ContextChipSelection, ContextSnapshot, render_context_chips_bar};
use crate::i18n::AiKey;
use crate::markdown::{MarkdownRenderOptions, MarkdownStaticCtx, render_markdown_owned};
use crate::overlay_stream::{
    ReasoningDisclosureProps, ReasoningStaticLabels, format_retry_status,
    render_reasoning_disclosure_owned, render_retry_status_row_owned, render_stop_button,
};
use crate::providers::ChatRole;
use crate::safety::ElevatedWarningBanner;
use crate::service::RedactedAiPayload;
use crate::state::{AiInputFocus, AiMessage, AiOverlayMode};
use crate::streaming::{AiStreamPhase, AiStreamViewState};
use crate::suggestions::{
    chat_suggestions, render_prompt_suggestions, should_show_chat_suggestions,
};
use gpui_kit::{
    AnyElement, FollowMode, FontWeight, InteractiveElement, IntoElement, ListAlignment,
    ListSizingBehavior, ParentElement, SharedString, Styled, div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ComponentTheme, ControlSize,
    Divider, DynamicList, IconButton, SegmentedControl, SegmentedItem, TextInput, Tone,
};
use pawsh_ui::{
    DensityMetrics, HostActionSink, ICON_SM, IconName, MotionPolicy, WorkspaceRenderView,
    render_icon, ui_rem,
};
use std::collections::HashSet;
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Snapshot of chat-mode state captured outside the `RwLock` before GPUI rendering.
pub struct AiChatSnapshot {
    pub active_scope: ChatScopeKind,
    pub resolved_scope: ChatScope,
    pub has_active_session: bool,
    pub conversations_in_scope: Vec<ChatConversationSummary>,
    pub active_conversation: Option<ChatConversation>,
    pub expanded_reasoning_ids: HashSet<String>,
    pub renaming_conversation_id: Option<String>,
    pub pending_delete_id: Option<String>,
    pub storage_mode: ChatStorageMode,
    pub persistence_error: Option<ChatPersistenceError>,
    pub chat_input_text: String,
    pub chat_input_cursor: usize,
    pub chat_input_anchor: Option<usize>,
    pub chat_input_focused: bool,
    pub rename_text: String,
    pub rename_cursor: usize,
    pub rename_anchor: Option<usize>,
    pub rename_focused: bool,
    pub context_chips: ContextChipSelection,
    pub context_snapshot: ContextSnapshot,
    pub env_tier: EnvironmentTier,
    pub elevated_confirmed: bool,
    pub busy: bool,
    pub streaming_conversation_id: Option<String>,
    pub stream: AiStreamViewState,
    pub outbound_preview: Option<RedactedAiPayload>,
    pub preview_payload_open: bool,
}

/// Compact summary item rendered in the conversation selector strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatConversationSummary {
    pub id: String,
    pub title: String,
    pub message_count: usize,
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

/// Renders the complete `AiOverlayMode::Chat` body inside the AI drawer or modal overlay.
pub fn render_chat_section(
    snap: &AiChatSnapshot,
    outbound_preview_element: Option<AnyElement>,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap + 4.0));

    // 1. Scope selector (Session vs Workspace) + Storage encryption indicator + CRUD buttons
    root = root.child(render_chat_header_bar(snap, view, ct, motion, sink));

    // 2. Explicit Vault Locked / Persistence / Decrypt Error Banner (NEVER hidden silently!)
    if let Some(err) = &snap.persistence_error {
        root = root.child(render_persistence_error_banner(err, view, ct, motion, sink));
    }

    // 3. Inline rename bar (when active)
    if snap.renaming_conversation_id.is_some() {
        root = root.child(render_rename_bar(snap, view, ct, motion, sink));
    }

    // 4. Two-step delete confirmation banner (when armed)
    if let Some(delete_id) = snap.pending_delete_id.as_deref() {
        let title = snap
            .conversations_in_scope
            .iter()
            .find(|c| c.id == delete_id)
            .map_or_else(
                || view.msg(AiKey::ChatDefaultTitle).to_string(),
                |c| c.title.clone(),
            );
        root = root.child(render_delete_confirm_bar(
            delete_id, &title, view, ct, motion, sink,
        ));
    }

    // 5. Conversation selector pills (when >= 1 conversation exists in current scope)
    if !snap.conversations_in_scope.is_empty() {
        root = root.child(render_conversation_pills(snap, view, ct, motion, sink));
    }

    // 6. Elevated PROD / STAGING confirmation guard when active session is elevated
    let elevated_banner = ElevatedWarningBanner::for_tier(snap.env_tier);
    if elevated_banner.requires_elevated_confirmation() {
        root = root.child(render_elevated_chat_guard(
            elevated_banner,
            snap.elevated_confirmed,
            view,
            ct,
            motion,
            sink,
        ));
    }

    // 7. Scrollable multi-turn conversation timeline (Markdown + per-message reasoning + live stream)
    root = root.child(render_conversation_timeline(snap, view, ct, motion, sink));

    // 8. Interactive attachable context chips strip (Selection, Last Cmd, CWD, Git, Errors)
    root = root.child(
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .pt(ui_rem(4.0))
            .border_t_1()
            .border_color(ct.border_divider)
            .child(render_context_chips_bar(
                &snap.context_chips,
                &snap.context_snapshot,
                view,
                ct,
                motion,
                sink,
            )),
    );

    // 9. Collapsible "Preview what will be sent" redaction disclosure (when draft/chips non-empty)
    if let Some(preview_el) = outbound_preview_element {
        root = root.child(preview_el);
    }

    // 10. Chat message composer + Send / Stop button
    root = root.child(render_chat_composer(snap, view, ct, motion, sink));

    root.into_any_element()
}

fn render_chat_header_bar(
    snap: &AiChatSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let scope_idx = match snap.active_scope {
        ChatScopeKind::Session => 0,
        ChatScopeKind::Workspace => 1,
    };
    let sink_scope = Rc::clone(sink);

    let scope_seg = SegmentedControl::new(
        "ai-chat-scope-seg",
        vec![
            SegmentedItem::new(view.msg(AiKey::ChatScopeSession)),
            SegmentedItem::new(view.msg(AiKey::ChatScopeWorkspace)),
        ],
        scope_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let next = if idx == 0 {
            ChatScopeKind::Session
        } else {
            ChatScopeKind::Workspace
        };
        sink_scope(ACTIONS.message(AiMessage::SetChatScope(next)), window, cx);
    });

    let (storage_label, storage_tone, storage_icon) = match snap.storage_mode {
        ChatStorageMode::VaultEncrypted => (
            view.msg(AiKey::ChatStorageEncrypted),
            Tone::Success,
            IconName::Lock,
        ),
        ChatStorageMode::VaultLocked => (
            view.msg(AiKey::ChatStorageVaultLocked),
            Tone::Warning,
            IconName::ShieldAlert,
        ),
        ChatStorageMode::Plaintext => (
            view.msg(AiKey::ChatStorageLocal),
            Tone::Neutral,
            IconName::Folder,
        ),
    };

    let active_conv_id = snap.active_conversation.as_ref().map(|c| c.id.clone());
    let has_active_conv = active_conv_id.is_some();

    let mut actions = div()
        .flex()
        .items_center()
        .gap(ui_rem(3.0))
        .flex_shrink_0()
        .child(
            IconButton::new("ai-chat-btn-new", IconName::Plus, ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM)
                .tooltip(view.msg(AiKey::ChatTooltipNew))
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::NewConversation)),
        )
        .child(
            IconButton::new("ai-chat-btn-rename", IconName::Edit, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM)
                .disabled(!has_active_conv)
                .tooltip(view.msg(AiKey::ChatTooltipRename))
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::StartRenameConversation)),
        );

    if let Some(conv_id) = active_conv_id {
        actions = actions.child(
            IconButton::new("ai-chat-btn-delete", IconName::Trash, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM)
                .tooltip(view.msg(AiKey::ChatTooltipDelete))
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ArmDeleteConversation(conv_id))),
        );
    } else {
        actions = actions.child(
            IconButton::new("ai-chat-btn-delete", IconName::Trash, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM)
                .disabled(true)
                .tooltip(view.msg(AiKey::ChatTooltipDelete))
                .motion(motion),
        );
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(5.0))
                .child(scope_seg)
                .child(
                    Badge::new(storage_label, ct)
                        .icon(storage_icon)
                        .tone(storage_tone)
                        .size(ControlSize::Xs),
                ),
        )
        .child(actions)
        .into_any_element()
}

fn render_persistence_error_banner(
    err: &ChatPersistenceError,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    match err {
        ChatPersistenceError::VaultLocked => Banner::new(
            "ai-chat-vault-locked-banner",
            view.msg(AiKey::ChatVaultLockedBody),
            ct,
        )
        .title(view.msg(AiKey::ChatVaultLockedTitle))
        .icon(IconName::Lock)
        .tone(Tone::Warning)
        .action(
            view.msg(AiKey::ChatActionReloadHistory),
            dispatch(sink, AiMessage::ReloadChatHistory),
        )
        .motion(motion)
        .into_any_element(),
        ChatPersistenceError::DecryptFailed(detail)
        | ChatPersistenceError::CorruptFile(detail)
        | ChatPersistenceError::Io(detail) => {
            let body = match err {
                ChatPersistenceError::DecryptFailed(_) => {
                    view.fmt(AiKey::chat_error_decrypt_failed(detail))
                }
                ChatPersistenceError::CorruptFile(_) => {
                    view.fmt(AiKey::chat_error_corrupt_file(detail))
                }
                ChatPersistenceError::Io(_) | ChatPersistenceError::VaultLocked => {
                    view.fmt(AiKey::chat_error_io(detail))
                }
            };
            Banner::new("ai-chat-persistence-error-banner", body, ct)
                .title(view.msg(AiKey::ChatPersistenceErrorTitle))
                .icon(IconName::AlertCircle)
                .tone(Tone::Danger)
                .action(
                    view.msg(AiKey::ChatActionReloadHistory),
                    dispatch(sink, AiMessage::ReloadChatHistory),
                )
                .motion(motion)
                .into_any_element()
        }
    }
}

fn render_rename_bar(
    snap: &AiChatSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_sel = Rc::clone(sink);
    Card::new(ct)
        .padding(8.0)
        .gap(6.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div().flex_1().min_w(ui_rem(0.0)).child(
                        TextInput::new("ai-chat-rename-input", snap.rename_text.clone(), ct)
                            .placeholder(view.msg(AiKey::ChatRenamePlaceholder))
                            .focused(snap.rename_focused)
                            .selection(snap.rename_anchor, snap.rename_cursor)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                AiMessage::FocusInput(Some(AiInputFocus::ChatRename)),
                            ))
                            .on_selection_change(move |anchor, cursor, window, cx| {
                                sink_sel(
                                    ACTIONS.message(AiMessage::SetSelection {
                                        focus: AiInputFocus::ChatRename,
                                        anchor,
                                        cursor,
                                    }),
                                    window,
                                    cx,
                                );
                            }),
                    ),
                )
                .child(
                    Button::new("ai-chat-rename-save", view.msg(AiKey::ChatRenameSave), ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(dispatch(sink, AiMessage::ConfirmRenameConversation)),
                )
                .child(
                    Button::new("ai-chat-rename-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(dispatch(sink, AiMessage::CancelRenameConversation)),
                ),
        )
        .into_any_element()
}

fn render_delete_confirm_bar(
    conv_id: &str,
    title: &str,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    Card::new(ct)
        .padding(8.0)
        .gap(6.0)
        .tone(Tone::Danger)
        .motion(motion)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(view.fmt(AiKey::chat_delete_confirm(title))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .child(
                            Button::new(
                                "ai-chat-delete-confirm",
                                view.msg(AiKey::ChatDeleteConfirmBtn),
                                ct,
                            )
                            .variant(ButtonVariant::Danger)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_click(dispatch(
                                sink,
                                AiMessage::ConfirmDeleteConversation(conv_id.to_string()),
                            )),
                        )
                        .child(
                            Button::new(
                                "ai-chat-delete-cancel",
                                view.msg(CoreKey::CommonCancel),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_click(dispatch(sink, AiMessage::CancelDeleteConversation)),
                        ),
                ),
        )
        .into_any_element()
}

fn render_conversation_pills(
    snap: &AiChatSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let active_id = snap.active_conversation.as_ref().map(|c| c.id.as_str());
    let mut row = div()
        .id("ai-chat-conv-list")
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(4.0));

    for (idx, conv) in snap.conversations_in_scope.iter().take(8).enumerate() {
        let is_active = active_id == Some(conv.id.as_str());
        let label = if conv.message_count > 0 {
            format!(
                "{} · {}",
                conv.title,
                view.fmt(AiKey::chat_turn_count(conv.message_count))
            )
        } else {
            conv.title.clone()
        };
        row = row.child(
            Chip::new(
                SharedString::from(format!("ai-chat-conv-pill-{idx}")),
                label,
                ct,
            )
            .active(is_active)
            .bordered(true)
            .tone(if is_active {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Xs)
            .max_width(180.0)
            .tooltip(conv.title.clone())
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::SelectConversation(conv.id.clone()),
            )),
        );
    }
    row.into_any_element()
}

fn render_elevated_chat_guard(
    banner: ElevatedWarningBanner,
    elevated_confirmed: bool,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let (tone, title, body) = match banner {
        ElevatedWarningBanner::ProductionRed => (
            Tone::Danger,
            view.msg(AiKey::SafetyProdTitle),
            view.msg(AiKey::SafetyProdBody),
        ),
        ElevatedWarningBanner::StagingAmber | ElevatedWarningBanner::None => (
            Tone::Warning,
            view.msg(AiKey::SafetyStagingTitle),
            view.msg(AiKey::SafetyStagingBody),
        ),
    };
    Card::new(ct)
        .padding(8.0)
        .gap(6.0)
        .tone(tone)
        .motion(motion)
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(
                    IconName::ShieldAlert,
                    ICON_SM,
                    if tone == Tone::Danger {
                        ct.danger
                    } else {
                        ct.warning
                    },
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(format!("{title} — {body}")),
                ),
        )
        .child(
            Checkbox::new(
                "ai-chat-elevated-confirm-chk",
                elevated_confirmed,
                IconName::Check,
                ct,
            )
            .label(view.msg(AiKey::SafetyConfirmElevated))
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleElevatedConfirmed)),
        )
        .into_any_element()
}

fn fnv1a_bytes(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[derive(Clone)]
struct ChatBubbleStaticCtx {
    density: DensityMetrics,
    role_user: SharedString,
    role_assistant: SharedString,
    status_stopped: SharedString,
    status_stopped_empty: SharedString,
    status_busy: SharedString,
    status_streaming: SharedString,
    status_waiting_tokens: SharedString,
    reasoning_thinking_title: SharedString,
    markdown: MarkdownStaticCtx,
    reasoning: ReasoningStaticLabels,
    env_tier: EnvironmentTier,
    elevated_confirmed: bool,
}

fn render_conversation_timeline(
    snap: &AiChatSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = *view.density();
    let messages: &[ChatTurn] = snap
        .active_conversation
        .as_ref()
        .map_or(&[], |c| c.messages.as_slice());
    let active_conv_id = snap.active_conversation.as_ref().map(|c| c.id.as_str());
    let is_streaming_chat = snap.busy
        && snap.stream.mode == Some(AiOverlayMode::Chat)
        && snap.streaming_conversation_id.is_some()
        && snap.streaming_conversation_id.as_deref() == active_conv_id;

    if messages.is_empty() && !is_streaming_chat {
        if should_show_chat_suggestions(snap, is_streaming_chat) {
            let items = chat_suggestions(view.i18n.as_ref(), &snap.context_snapshot);
            return render_prompt_suggestions(
                "ai-chat-suggest",
                AiOverlayMode::Chat,
                &items,
                view,
                ct,
                motion,
                sink,
            );
        }
        return div().into_any_element();
    }

    let total_items = messages.len() + usize::from(is_streaming_chat);
    let conv_reset_key = fnv1a_bytes(
        0xcbf2_9ce4_8422_2325,
        active_conv_id.unwrap_or("").as_bytes(),
    );
    let mut layout_key = (u64::from(snap.elevated_confirmed))
        | ((snap.env_tier as u64) << 1)
        | ((snap.expanded_reasoning_ids.len() as u64) << 8);
    for id in &snap.expanded_reasoning_ids {
        layout_key ^= fnv1a_bytes(0xcbf2_9ce4_8422_2325, id.as_bytes());
    }
    let tail_key = (u64::from(is_streaming_chat))
        ^ ((snap.stream.visible_text.len() as u64) << 2)
        ^ ((snap.stream.reasoning_text.len() as u64) << 20)
        ^ (u64::from(snap.stream.is_thinking_active) << 40)
        ^ (u64::from(snap.stream.retry_status.is_some()) << 41);

    let turns_rc: Rc<Vec<ChatTurn>> = Rc::new(messages.to_vec());
    let expanded_rc: Rc<HashSet<String>> = Rc::new(snap.expanded_reasoning_ids.clone());
    let stream_rc: Option<Rc<(AiStreamViewState, Option<SharedString>)>> =
        is_streaming_chat.then(|| {
            let retry_text = snap
                .stream
                .retry_status
                .as_ref()
                .map(|r| format_retry_status(r, view));
            Rc::new((snap.stream.clone(), retry_text))
        });

    let bubble_ctx = ChatBubbleStaticCtx {
        density: m,
        role_user: view.msg(AiKey::ChatRoleUser),
        role_assistant: view.msg(AiKey::ChatRoleAssistant),
        status_stopped: view.msg(AiKey::StatusStopped),
        status_stopped_empty: view.msg(AiKey::StatusStoppedEmpty),
        status_busy: view.msg(AiKey::StatusBusy),
        status_streaming: view.msg(AiKey::StatusStreaming),
        status_waiting_tokens: view.msg(AiKey::StatusWaitingTokens),
        reasoning_thinking_title: view.msg(AiKey::ReasoningThinkingTitle),
        markdown: MarkdownStaticCtx::from_view(view, snap.env_tier),
        reasoning: ReasoningStaticLabels::from_view(view),
        env_tier: snap.env_tier,
        elevated_confirmed: snap.elevated_confirmed,
    };
    let comp_copy = *ct;
    let list_sink = Rc::clone(sink);
    let item_gap = m.form_field_gap + 4.0;

    // Wrap the scrollable `DynamicList` in a non-scroll container so Taffy's
    // `flex_col` intrinsic sizing honors `max_h(380)` instead of inflating the
    // surrounding chat section with blank space.
    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .child(
            DynamicList::new("ai-chat-messages-scroll", total_items, move |idx, _, _| {
                let is_last = idx + 1 == total_items;
                let inner = if let Some(turn) = turns_rc.get(idx) {
                    render_chat_turn_bubble(
                        idx,
                        turn,
                        &expanded_rc,
                        &bubble_ctx,
                        &comp_copy,
                        motion,
                        &list_sink,
                    )
                } else if let Some(ref stream_data) = stream_rc {
                    render_streaming_assistant_bubble(
                        &stream_data.0,
                        stream_data.1.as_ref(),
                        &expanded_rc,
                        &bubble_ctx,
                        &comp_copy,
                        motion,
                        &list_sink,
                    )
                } else {
                    return div().into_any_element();
                };

                let mut wrap = div().w_full().min_w(ui_rem(0.0)).child(inner);
                if !is_last {
                    wrap = wrap.pb(ui_rem(item_gap));
                }
                wrap.into_any_element()
            })
            .alignment(ListAlignment::Bottom)
            .follow_mode(FollowMode::Tail)
            .append_only(true)
            .sizing_behavior(ListSizingBehavior::Infer)
            .estimated_item_height(ui_rem(104.0))
            .reset_key(conv_reset_key)
            .layout_key(layout_key)
            .tail_key(tail_key)
            .w_full()
            .min_w(ui_rem(0.0))
            .max_h(ui_rem(380.0)),
        )
        .into_any_element()
}

fn render_chat_turn_bubble(
    idx: usize,
    turn: &ChatTurn,
    expanded_reasoning_ids: &HashSet<String>,
    ctx: &ChatBubbleStaticCtx,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = &ctx.density;
    let is_user = turn.role == ChatRole::User;
    let role_label = if is_user {
        ctx.role_user.clone()
    } else {
        ctx.role_assistant.clone()
    };
    let icon = if is_user {
        IconName::Terminal
    } else {
        IconName::SquareTerminal
    };

    let mut header = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(
                    icon,
                    ICON_SM,
                    if is_user { ct.text_muted } else { ct.accent },
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(role_label),
                ),
        );

    if turn.stopped {
        header = header.child(
            Badge::new(ctx.status_stopped.clone(), ct)
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
        );
    }

    let mut card = Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(m.form_field_gap + 2.0)
        .tone(if is_user { Tone::Accent } else { Tone::Neutral })
        .motion(motion)
        .child(header);

    if is_user && !turn.attached_chips.is_empty() {
        let mut chips_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(4.0));
        for chip_label in &turn.attached_chips {
            chips_row = chips_row.child(
                Badge::new(chip_label.clone(), ct)
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
            );
        }
        card = card.child(chips_row);
    }

    if !is_user && let Some(reasoning) = turn.reasoning.as_deref().filter(|r| !r.trim().is_empty())
    {
        let expanded = expanded_reasoning_ids.contains(&turn.id);
        let id_prefix = format!("ai-chat-turn-{idx}-reason");
        card = card.child(render_reasoning_disclosure_owned(
            ReasoningDisclosureProps {
                id_prefix: &id_prefix,
                reasoning_text: reasoning,
                is_thinking_live: false,
                expanded,
                toggle_msg: AiMessage::ToggleChatMessageReasoning(turn.id.clone()),
            },
            &ctx.reasoning,
            ct,
            motion,
            sink,
        ));
    }

    if is_user {
        card = card.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(turn.content.clone()),
        );
    } else if !turn.content.trim().is_empty() {
        let id_prefix = format!("ai-chat-msg-{idx}");
        card = card.child(render_markdown_owned(
            &turn.content,
            MarkdownRenderOptions {
                id_prefix: &id_prefix,
                env_tier: ctx.env_tier,
                elevated_confirmed: ctx.elevated_confirmed,
                streaming_cursor: false,
            },
            &ctx.markdown,
            ct,
            motion,
            sink,
        ));
    } else if turn.stopped {
        card = card.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(if ct.high_contrast {
                    ct.text
                } else {
                    ct.text_muted
                })
                .child(ctx.status_stopped_empty.clone()),
        );
    }

    card.into_any_element()
}

fn render_streaming_assistant_bubble(
    stream: &AiStreamViewState,
    retry_status_text: Option<&SharedString>,
    expanded_reasoning_ids: &HashSet<String>,
    ctx: &ChatBubbleStaticCtx,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = &ctx.density;
    let is_thinking_live = stream.phase == AiStreamPhase::Streaming && stream.is_thinking_active;
    let is_retrying = retry_status_text.is_some();
    let (badge_label, badge_tone) = if is_retrying {
        (ctx.status_busy.clone(), Tone::Warning)
    } else if is_thinking_live && stream.visible_text.trim().is_empty() {
        (ctx.reasoning_thinking_title.clone(), Tone::Accent)
    } else {
        (ctx.status_streaming.clone(), Tone::Accent)
    };

    let header = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(
                    IconName::SquareTerminal,
                    ICON_SM,
                    if is_retrying { ct.warning } else { ct.accent },
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(ctx.role_assistant.clone()),
                ),
        )
        .child(
            Badge::new(badge_label, ct)
                .tone(badge_tone)
                .size(ControlSize::Xs),
        );

    let mut card = Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(m.form_field_gap + 2.0)
        .tone(if is_retrying {
            Tone::Warning
        } else {
            Tone::Neutral
        })
        .motion(motion)
        .child(header);

    if let Some(retry_text) = retry_status_text {
        card = card.child(render_retry_status_row_owned(retry_text.clone(), m, ct));
    }

    if stream.has_reasoning() {
        let expanded = expanded_reasoning_ids.contains(STREAMING_REASONING_ID);
        card = card.child(render_reasoning_disclosure_owned(
            ReasoningDisclosureProps {
                id_prefix: "ai-chat-stream-reason",
                reasoning_text: &stream.reasoning_text,
                is_thinking_live,
                expanded,
                toggle_msg: AiMessage::ToggleChatMessageReasoning(
                    STREAMING_REASONING_ID.to_string(),
                ),
            },
            &ctx.reasoning,
            ct,
            motion,
            sink,
        ));
    }

    if stream.visible_text.trim().is_empty() {
        card = card.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(if ct.high_contrast {
                    ct.text
                } else {
                    ct.text_muted
                })
                .child(if is_thinking_live {
                    ctx.reasoning_thinking_title.clone()
                } else {
                    ctx.status_waiting_tokens.clone()
                }),
        );
    } else {
        card = card.child(render_markdown_owned(
            &stream.visible_text,
            MarkdownRenderOptions {
                id_prefix: "ai-chat-stream",
                env_tier: ctx.env_tier,
                elevated_confirmed: ctx.elevated_confirmed,
                streaming_cursor: true,
            },
            &ctx.markdown,
            ct,
            motion,
            sink,
        ));
    }

    card.into_any_element()
}

fn render_chat_composer(
    snap: &AiChatSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_sel = Rc::clone(sink);
    let action_btn: AnyElement = if snap.busy {
        render_stop_button(view, ct, motion, sink)
    } else {
        Button::new("ai-btn-chat-send", view.msg(AiKey::ActionSend), ct)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Send)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SubmitChat))
            .into_any_element()
    };

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    div().flex_1().min_w(ui_rem(0.0)).child(
                        TextInput::new("ai-chat-input", snap.chat_input_text.clone(), ct)
                            .placeholder(view.msg(AiKey::ChatInputPlaceholder))
                            .focused(snap.chat_input_focused)
                            .selection(snap.chat_input_anchor, snap.chat_input_cursor)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                AiMessage::FocusInput(Some(AiInputFocus::ChatInput)),
                            ))
                            .on_selection_change(move |anchor, cursor, window, cx| {
                                sink_sel(
                                    ACTIONS.message(AiMessage::SetSelection {
                                        focus: AiInputFocus::ChatInput,
                                        anchor,
                                        cursor,
                                    }),
                                    window,
                                    cx,
                                );
                            }),
                    ),
                )
                .child(action_btn),
        )
        .into_any_element()
}
