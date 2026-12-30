//! Bilingual GPUI 0.3 Shared Team Vaults management section (embedded in Preferences -> Cloud Sync)
//! and Create / Join / Edit Team Vault modal (`OVERLAY_TEAM_VAULT_EDITOR`).

use crate::PLUGIN_ID;
use crate::config::{TeamMemberRole, TeamVaultConfig, TeamVaultRole};
use crate::crypto::VaultCipher;
use crate::i18n::CloudSyncKey;
use crate::state::{
    CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage, TeamCategoryKind, TeamVaultEditorState,
};
use crate::team::TeamSyncedItemRecord;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, EmptyState, Modal, SecretInput,
    SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextInput,
    ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView,
    browse_dir_input_row,
};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: CloudSyncMessage,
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

/// View-model passed into [`render_team_vaults_section`].
pub struct TeamVaultsRenderSnapshot<'a> {
    pub team_vaults: &'a [TeamVaultConfig],
    pub unlocked_ids: &'a BTreeSet<String>,
    pub statuses: &'a BTreeMap<String, String>,
    pub synced_items: &'a BTreeMap<String, Vec<TeamSyncedItemRecord>>,
    pub active_unlock_id: Option<&'a str>,
    pub inputs: &'a CloudSyncInputs,
    pub busy: bool,
}

/// Renders the Shared Team Vaults section inside the Preferences -> Cloud Sync tab.
pub fn render_team_vaults_section(
    snap: &TeamVaultsRenderSnapshot<'_>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;

    let header = SectionHeader::new(view.msg(CloudSyncKey::SectionTeamVaults), comp)
        .trailing_element(
            Button::new("cloud-sync-team-add", view.msg(CloudSyncKey::TeamAdd), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Plus)
                .disabled(snap.busy)
                .motion(motion)
                .on_click(dispatch(sink, CloudSyncMessage::OpenNewTeamVaultEditor)),
        );

    let mut root = div().w_full().flex().flex_col().gap(px(8.0)).child(header);

    if snap.team_vaults.is_empty() {
        root = root
            .child(EmptyState::new(view.msg(CloudSyncKey::TeamEmpty), comp).icon(IconName::Users));
        return root.into_any_element();
    }

    for (idx, team) in snap.team_vaults.iter().enumerate() {
        let is_unlocked = snap.unlocked_ids.contains(&team.vault_id);
        let is_unlock_prompt = snap.active_unlock_id == Some(team.vault_id.as_str());
        let status_line = snap.statuses.get(&team.vault_id).map(String::as_str);
        let items = snap
            .synced_items
            .get(&team.vault_id)
            .map_or(&[][..], Vec::as_slice);
        root = root.child(render_team_vault_card(
            idx,
            team,
            is_unlocked,
            is_unlock_prompt,
            status_line,
            items,
            snap.inputs,
            snap.busy,
            view,
            theme,
            motion,
            sink,
        ));
    }

    root.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "team vault card renderer accepts vault config, lock/busy state, synced items, inputs, view, theme, motion, and sink"
)]
fn render_team_vault_card(
    idx: usize,
    team: &TeamVaultConfig,
    is_unlocked: bool,
    is_unlock_prompt: bool,
    status_line: Option<&str>,
    synced_items: &[TeamSyncedItemRecord],
    inputs: &CloudSyncInputs,
    busy: bool,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let effective_role = team.effective_member_role();
    let is_read_only = team.role == TeamVaultRole::ReadOnly || !effective_role.can_push();

    let (role_label, role_tone) = match team.verified_role {
        Some(TeamMemberRole::Owner) => (view.msg(CloudSyncKey::TeamRoleOwner), Tone::Accent),
        Some(TeamMemberRole::Admin) => (view.msg(CloudSyncKey::TeamRoleAdmin), Tone::Success),
        Some(TeamMemberRole::Editor) => (view.msg(CloudSyncKey::TeamRoleEditor), Tone::Success),
        Some(TeamMemberRole::Viewer) => (view.msg(CloudSyncKey::TeamRoleViewer), Tone::Warning),
        None if is_read_only => (view.msg(CloudSyncKey::TeamRoleReadOnly), Tone::Warning),
        None => (view.msg(CloudSyncKey::TeamRoleReadWrite), Tone::Success),
    };
    let role_badge = Badge::new(role_label, comp).tone(role_tone);
    let lock_badge = if is_unlocked {
        Badge::new(view.msg(CloudSyncKey::TeamUnlocked), comp).tone(Tone::Accent)
    } else {
        Badge::new(view.msg(CloudSyncKey::TeamLocked), comp).tone(Tone::Neutral)
    };

    let mut cat_badges = div().flex().items_center().flex_wrap().gap(px(4.0));
    if team.categories.shared_hosts {
        cat_badges = cat_badges
            .child(Badge::new(view.msg(CloudSyncKey::TeamCatHosts), comp).tone(Tone::Neutral));
    }
    if team.categories.environment_tags {
        cat_badges = cat_badges
            .child(Badge::new(view.msg(CloudSyncKey::TeamCatEnvTags), comp).tone(Tone::Neutral));
    }
    if team.categories.ssh_tunnels {
        cat_badges = cat_badges
            .child(Badge::new(view.msg(CloudSyncKey::TeamCatTunnels), comp).tone(Tone::Neutral));
    }
    if team.categories.snippets {
        cat_badges = cat_badges
            .child(Badge::new(view.msg(CloudSyncKey::TeamCatSnippets), comp).tone(Tone::Neutral));
    }
    if team.categories.shared_credentials {
        cat_badges = cat_badges.child(
            Badge::new(view.msg(CloudSyncKey::TeamCatCredentials), comp).tone(Tone::Warning),
        );
    }
    if team.local_signing_key_id.is_some() || team.trusted_manifest_epoch > 0 {
        cat_badges = cat_badges.child(
            Badge::new(view.msg(CloudSyncKey::TeamSignedBadge), comp)
                .tone(Tone::Success)
                .icon(IconName::ShieldCheck),
        );
    }
    if team.encryption_key_rotation_required {
        cat_badges = cat_badges.child(
            Badge::new(view.msg(CloudSyncKey::TeamEncRotationBadge), comp)
                .tone(Tone::Warning)
                .icon(IconName::AlertTriangle),
        );
    }
    if !synced_items.is_empty() {
        let badge_msg = if is_read_only {
            CloudSyncKey::team_readonly_items_badge(synced_items.len())
        } else {
            CloudSyncKey::team_synced_items_badge(synced_items.len())
        };
        cat_badges =
            cat_badges.child(Badge::new(view.fmt(badge_msg), comp).tone(if is_read_only {
                Tone::Warning
            } else {
                Tone::Accent
            }));
    }

    let viewer_locked = team.verified_role.is_some_and(|r| !r.can_push());
    let next_role = if is_read_only {
        TeamVaultRole::ReadWrite
    } else {
        TeamVaultRole::ReadOnly
    };
    let switch_label = if is_read_only {
        view.msg(CloudSyncKey::TeamSwitchToRw)
    } else {
        view.msg(CloudSyncKey::TeamSwitchToRo)
    };

    let mut actions = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(("team-pull", idx), view.msg(CloudSyncKey::TeamPull), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Download)
                .disabled(busy || !is_unlocked)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamPull(team.vault_id.clone()),
                )),
        )
        .child(
            Button::new(("team-push", idx), view.msg(CloudSyncKey::TeamPush), comp)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Xs)
                .icon(IconName::Upload)
                .disabled(busy || !is_unlocked || is_read_only)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamPush {
                        vault_id: team.vault_id.clone(),
                        force: false,
                    },
                )),
        )
        .child(
            Button::new(("team-role-switch", idx), switch_label, comp)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .disabled(busy || viewer_locked)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamSwitchRole {
                        vault_id: team.vault_id.clone(),
                        role: next_role,
                    },
                )),
        )
        .child(
            Button::new(
                ("team-security-audit", idx),
                view.msg(CloudSyncKey::TeamSecurityAuditBtn),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::ShieldCheck)
            .disabled(busy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::OpenTeamSecurity(team.vault_id.clone()),
            )),
        )
        .child(
            Button::new(
                ("team-history", idx),
                view.msg(CloudSyncKey::TeamHistory),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::History)
            .disabled(busy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::OpenRevisionHistory {
                    vault_id: team.vault_id.clone(),
                },
            )),
        )
        .child(
            Button::new(
                ("team-edit", idx),
                view.msg(CloudSyncKey::TeamConfigure),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Edit)
            .disabled(busy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::OpenEditTeamVaultEditor(team.vault_id.clone()),
            )),
        )
        .child(
            Button::new(
                ("team-remove", idx),
                view.msg(CloudSyncKey::TeamRemove),
                comp,
            )
            .variant(ButtonVariant::Danger)
            .size(ControlSize::Xs)
            .icon(IconName::Trash)
            .disabled(busy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::TeamRemove(team.vault_id.clone()),
            )),
        );

    if is_unlocked {
        actions = actions.child(
            Button::new(("team-lock", idx), view.msg(CloudSyncKey::TeamLock), comp)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::Lock)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamLock(team.vault_id.clone()),
                )),
        );
    } else {
        actions = actions.child(
            Button::new(
                ("team-unlock-open", idx),
                view.msg(CloudSyncKey::TeamUnlock),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Key)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::TeamSelectUnlock(Some(team.vault_id.clone())),
            )),
        );
    }

    let mut card = Card::new(comp)
        .padding(10.0)
        .gap(8.0)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(team.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text_muted)
                                .child(team.namespace()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(role_badge)
                        .child(lock_badge),
                ),
        )
        .child(cat_badges)
        .child(actions);

    if let Some(status) = status_line
        && !status.is_empty()
    {
        card = card.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.accent)
                .child(status.to_string()),
        );
    }

    if is_unlock_prompt && !is_unlocked {
        let f_sink = Rc::clone(sink);
        let s_sink = Rc::clone(sink);
        let r_sink = Rc::clone(sink);
        let is_focused = inputs.focused == Some(CloudSyncInputFocus::TeamUnlockPassphrase);
        let visible = !inputs.is_masked(CloudSyncInputFocus::TeamUnlockPassphrase);
        let field = inputs.field_ref(CloudSyncInputFocus::TeamUnlockPassphrase);

        card = card.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        SecretInput::new(
                            ("team-unlock-pass", idx),
                            field.text().to_string(),
                            visible,
                            IconName::Eye,
                            IconName::EyeOff,
                            comp,
                        )
                        .selection(field.selection_anchor(), field.cursor())
                        .placeholder(view.msg(CloudSyncKey::TeamUnlockPlaceholder))
                        .focused(is_focused)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_focus(move |w, cx| {
                            f_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    CloudSyncMessage::FocusInput(Some(
                                        CloudSyncInputFocus::TeamUnlockPassphrase,
                                    )),
                                ),
                                w,
                                cx,
                            );
                        })
                        .on_selection_change(move |anchor, cursor, w, cx| {
                            s_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    CloudSyncMessage::SetSelection {
                                        focus: CloudSyncInputFocus::TeamUnlockPassphrase,
                                        anchor,
                                        cursor,
                                    },
                                ),
                                w,
                                cx,
                            );
                        })
                        .on_toggle_reveal(move |w, cx| {
                            r_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    CloudSyncMessage::ToggleReveal(
                                        CloudSyncInputFocus::TeamUnlockPassphrase,
                                    ),
                                ),
                                w,
                                cx,
                            );
                        }),
                    ),
                )
                .child(
                    Button::new(
                        ("team-unlock-submit", idx),
                        view.msg(CloudSyncKey::TeamUnlock),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .disabled(field.is_empty())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        CloudSyncMessage::TeamUnlock(team.vault_id.clone()),
                    )),
                ),
        );
    }

    card.into_any_element()
}

/// Renders the floating Z5 Create / Join / Configure Team Vault modal (`OVERLAY_TEAM_VAULT_EDITOR`).
pub fn render_team_vault_editor_modal(
    editor: Option<&TeamVaultEditorState>,
    inputs: &CloudSyncInputs,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let Some(editor) = editor else {
        return div().into_any_element();
    };

    let title = if editor.editing_vault_id.is_some() {
        view.msg(CloudSyncKey::TeamEditorTitleEdit)
    } else {
        view.msg(CloudSyncKey::TeamEditorTitleNew)
    };

    let role_items = vec![
        SegmentedItem::new(view.msg(CloudSyncKey::TeamRoleReadOnly)),
        SegmentedItem::new(view.msg(CloudSyncKey::TeamRoleReadWrite)),
    ];
    let s_role = Rc::clone(sink);
    let role_seg = SegmentedControl::new("team-editor-role", role_items, editor.role.index(), comp)
        .size(ControlSize::Sm)
        .compact()
        .motion(motion)
        .on_change(move |idx, w, cx| {
            s_role(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    CloudSyncMessage::TeamEditorSetRole(TeamVaultRole::from_index(idx)),
                ),
                w,
                cx,
            );
        });

    let cipher_items = vec![
        SegmentedItem::new(view.msg(CloudSyncKey::CipherAes256Gcm)),
        SegmentedItem::new(view.msg(CloudSyncKey::CipherChaCha20)),
    ];
    let s_cipher = Rc::clone(sink);
    let cipher_seg = SegmentedControl::new(
        "team-editor-cipher",
        cipher_items,
        editor.cipher.index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        s_cipher(
            HostAction::plugin_message(
                PLUGIN_ID,
                CloudSyncMessage::TeamEditorSetCipher(VaultCipher::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    let mut body = div().flex().flex_col().gap(px(10.0));
    if let Some(ref err) = editor.validation_error {
        body = body.child(
            Banner::new("team-editor-error", err.clone(), comp)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    body = body
        .child(render_modal_text_field(
            view.msg(CloudSyncKey::TeamFieldName),
            CloudSyncInputFocus::TeamName,
            view.msg(CloudSyncKey::TeamPlaceholderName),
            inputs,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_text_field(
            view.msg(CloudSyncKey::TeamFieldVaultId),
            CloudSyncInputFocus::TeamVaultId,
            view.msg(CloudSyncKey::TeamPlaceholderVaultId),
            inputs,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_secret_field(
            view.msg(CloudSyncKey::TeamFieldPassphrase),
            CloudSyncInputFocus::TeamPassphrase,
            view.msg(CloudSyncKey::TeamPlaceholderPassphrase),
            inputs,
            view,
            theme,
            motion,
            sink,
        ))
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "team-editor-role-row",
                        view.msg(CloudSyncKey::TeamFieldRole),
                        comp,
                    )
                    .control(role_seg)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "team-editor-cipher-row",
                        view.msg(CloudSyncKey::FieldCipher),
                        comp,
                    )
                    .stacked(true)
                    .control(cipher_seg)
                    .motion(motion),
                ),
        )
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::TeamFieldCategories),
            comp,
        ))
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "team-cat-hosts",
                        view.msg(CloudSyncKey::TeamCatHosts),
                        editor.categories.shared_hosts,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        CloudSyncMessage::TeamEditorToggleCategory(TeamCategoryKind::SharedHosts),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "team-cat-env",
                        view.msg(CloudSyncKey::TeamCatEnvTags),
                        editor.categories.environment_tags,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        CloudSyncMessage::TeamEditorToggleCategory(
                            TeamCategoryKind::EnvironmentTags,
                        ),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "team-cat-tunnels",
                        view.msg(CloudSyncKey::TeamCatTunnels),
                        editor.categories.ssh_tunnels,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        CloudSyncMessage::TeamEditorToggleCategory(TeamCategoryKind::SshTunnels),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "team-cat-snippets",
                        view.msg(CloudSyncKey::TeamCatSnippets),
                        editor.categories.snippets,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        CloudSyncMessage::TeamEditorToggleCategory(TeamCategoryKind::Snippets),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "team-cat-creds",
                        view.msg(CloudSyncKey::TeamCatCredentials),
                        editor.categories.shared_credentials,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        CloudSyncMessage::TeamEditorToggleCategory(
                            TeamCategoryKind::SharedCredentials,
                        ),
                    )),
                ),
        )
        .child(render_modal_dir_field(
            view.msg(CloudSyncKey::TeamFieldFolderOverride),
            CloudSyncInputFocus::TeamFolderOverride,
            view.msg(CloudSyncKey::TeamPlaceholderFolderOverride),
            inputs,
            view,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_text_field(
            view.msg(CloudSyncKey::TeamFieldGistOverride),
            CloudSyncInputFocus::TeamGistOverride,
            view.msg(CloudSyncKey::TeamPlaceholderGistOverride),
            inputs,
            theme,
            motion,
            sink,
        ));

    let footer = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            Button::new(
                "team-editor-cancel",
                view.msg(CloudSyncKey::ActionCancel),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, CloudSyncMessage::CloseTeamVaultEditor)),
        )
        .child(
            Button::new("team-editor-save", view.msg(CloudSyncKey::ActionSave), comp)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch(sink, CloudSyncMessage::TeamEditorSave)),
        );

    let modal_w = 560.0_f32;
    let modal_max_h = 640.0_f32;

    Modal::new("cloud-sync-team-editor-modal", comp)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(title)
        .icon(IconName::Users)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, CloudSyncMessage::CloseTeamVaultEditor))
        .child(body)
        .footer(footer)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "modal directory field renderer accepts label, focus, placeholder, inputs, view, theme, motion, and action sink"
)]
fn render_modal_dir_field(
    label: impl Into<SharedString>,
    focus: CloudSyncInputFocus,
    placeholder: impl Into<SharedString>,
    inputs: &CloudSyncInputs,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let is_focused = inputs.focused == Some(focus);
    let field = inputs.field_ref(focus);
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);
    let b_sink = Rc::clone(sink);

    let input = TextInput::new(
        ("cloud-sync-team-field", focus.idx()),
        field.text().to_string(),
        ct,
    )
    .selection(field.selection_anchor(), field.cursor())
    .placeholder(placeholder.into())
    .focused(is_focused)
    .size(ControlSize::Md)
    .motion(motion)
    .on_focus(move |w, cx| {
        f_sink(
            HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::FocusInput(Some(focus))),
            w,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, w, cx| {
        s_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                CloudSyncMessage::SetSelection {
                    focus,
                    anchor,
                    cursor,
                },
            ),
            w,
            cx,
        );
    });

    let input_row = browse_dir_input_row(
        format!("cloud-sync-team-dir-{}", focus.idx()),
        input,
        None,
        view.i18n.as_ref(),
        ct,
        move |chosen, w, cx| {
            b_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    CloudSyncMessage::SetInputText {
                        focus,
                        text: chosen,
                    },
                ),
                w,
                cx,
            );
        },
    )
    .size(ControlSize::Md)
    .motion(motion);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.into()),
        )
        .child(input_row)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "modal text field renderer accepts label, focus, placeholder, inputs, theme, motion, and action sink"
)]
fn render_modal_text_field(
    label: impl Into<SharedString>,
    focus: CloudSyncInputFocus,
    placeholder: impl Into<SharedString>,
    inputs: &CloudSyncInputs,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let is_focused = inputs.focused == Some(focus);
    let field = inputs.field_ref(focus);
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.into()),
        )
        .child(
            TextInput::new(
                ("cloud-sync-team-field", focus.idx()),
                field.text().to_string(),
                ct,
            )
            .selection(field.selection_anchor(), field.cursor())
            .placeholder(placeholder.into())
            .focused(is_focused)
            .size(ControlSize::Md)
            .motion(motion)
            .on_focus(move |w, cx| {
                f_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::FocusInput(Some(focus)),
                    ),
                    w,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                s_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::SetSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    w,
                    cx,
                );
            }),
        )
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "modal secret field renderer accepts label, focus, placeholder, inputs, view, theme, motion, and action sink"
)]
fn render_modal_secret_field(
    label: impl Into<SharedString>,
    focus: CloudSyncInputFocus,
    placeholder: impl Into<SharedString>,
    inputs: &CloudSyncInputs,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let is_focused = inputs.focused == Some(focus);
    let visible = !inputs.is_masked(focus);
    let field = inputs.field_ref(focus);
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);
    let r_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.into()),
        )
        .child(
            SecretInput::new(
                ("cloud-sync-team-secret", focus.idx()),
                field.text().to_string(),
                visible,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .selection(field.selection_anchor(), field.cursor())
            .placeholder(placeholder.into())
            .focused(is_focused)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.msg(CloudSyncKey::TooltipShowSecret),
                view.msg(CloudSyncKey::TooltipHideSecret),
            )
            .motion(motion)
            .on_focus(move |w, cx| {
                f_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::FocusInput(Some(focus)),
                    ),
                    w,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                s_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::SetSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    w,
                    cx,
                );
            })
            .on_toggle_reveal(move |w, cx| {
                r_sink(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleReveal(focus)),
                    w,
                    cx,
                );
            }),
        )
        .into_any_element()
}
