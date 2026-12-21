//! Bilingual GPUI 0.3 Shared Team Vaults management section (embedded in Preferences -> Cloud Sync)
//! and Create / Join / Edit Team Vault modal (`OVERLAY_TEAM_VAULT_EDITOR`).

use crate::PLUGIN_ID;
use crate::config::{TeamVaultConfig, TeamVaultRole};
use crate::crypto::VaultCipher;
use crate::state::{
    CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage, TeamCategoryKind, TeamVaultEditorState,
};
use crate::team::TeamSyncedItemRecord;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, EmptyState, Modal, SecretInput,
    SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextInput,
    ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: CloudSyncMessage,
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

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(SectionHeader::new(
            view.t("cloud_sync.section.team_vaults").into_owned(),
            comp,
        ))
        .child(
            Button::new(
                "cloud-sync-team-add",
                view.t("cloud_sync.team.add").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Plus)
            .disabled(snap.busy)
            .motion(motion)
            .on_click(dispatch(sink, CloudSyncMessage::OpenNewTeamVaultEditor)),
        );

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header);

    if snap.team_vaults.is_empty() {
        root = root.child(
            EmptyState::new(view.t("cloud_sync.team.empty").into_owned(), comp)
                .icon(IconName::Layers),
        );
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

#[allow(clippy::too_many_arguments)]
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
    let is_read_only = team.role == TeamVaultRole::ReadOnly;

    let role_badge = if is_read_only {
        Badge::new(view.t("cloud_sync.team.role.read_only").into_owned(), comp).tone(Tone::Warning)
    } else {
        Badge::new(view.t("cloud_sync.team.role.read_write").into_owned(), comp).tone(Tone::Success)
    };
    let lock_badge = if is_unlocked {
        Badge::new(view.t("cloud_sync.team.unlocked").into_owned(), comp).tone(Tone::Accent)
    } else {
        Badge::new(view.t("cloud_sync.team.locked").into_owned(), comp).tone(Tone::Neutral)
    };

    let mut cat_badges = div().flex().items_center().flex_wrap().gap(px(4.0));
    if team.categories.shared_hosts {
        cat_badges = cat_badges.child(
            Badge::new(view.t("cloud_sync.team.cat.hosts").into_owned(), comp).tone(Tone::Neutral),
        );
    }
    if team.categories.environment_tags {
        cat_badges = cat_badges.child(
            Badge::new(view.t("cloud_sync.team.cat.env_tags").into_owned(), comp)
                .tone(Tone::Neutral),
        );
    }
    if team.categories.ssh_tunnels {
        cat_badges = cat_badges.child(
            Badge::new(view.t("cloud_sync.team.cat.tunnels").into_owned(), comp)
                .tone(Tone::Neutral),
        );
    }
    if team.categories.snippets {
        cat_badges = cat_badges.child(
            Badge::new(view.t("cloud_sync.team.cat.snippets").into_owned(), comp)
                .tone(Tone::Neutral),
        );
    }
    if team.categories.shared_credentials {
        cat_badges = cat_badges.child(
            Badge::new(view.t("cloud_sync.team.cat.credentials").into_owned(), comp)
                .tone(Tone::Warning),
        );
    }
    if !synced_items.is_empty() {
        let key = if is_read_only {
            "cloud_sync.team.readonly_items_badge"
        } else {
            "cloud_sync.team.synced_items_badge"
        };
        cat_badges = cat_badges.child(
            Badge::new(
                view.t_args(key, &[("count", &synced_items.len().to_string())]),
                comp,
            )
            .tone(if is_read_only {
                Tone::Warning
            } else {
                Tone::Accent
            }),
        );
    }

    let next_role = if is_read_only {
        TeamVaultRole::ReadWrite
    } else {
        TeamVaultRole::ReadOnly
    };
    let switch_label = if is_read_only {
        view.t("cloud_sync.team.switch_to_rw").into_owned()
    } else {
        view.t("cloud_sync.team.switch_to_ro").into_owned()
    };

    let mut actions = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(
                ("team-pull", idx),
                view.t("cloud_sync.team.pull").into_owned(),
                comp,
            )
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
            Button::new(
                ("team-push", idx),
                view.t("cloud_sync.team.push").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Xs)
            .icon(IconName::ArrowUp)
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
                .disabled(busy)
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
                ("team-history", idx),
                view.t("cloud_sync.team.history").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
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
                view.t("cloud_sync.team.configure").into_owned(),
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
                view.t("cloud_sync.team.remove").into_owned(),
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
            Button::new(
                ("team-lock", idx),
                view.t("cloud_sync.team.lock").into_owned(),
                comp,
            )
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
                view.t("cloud_sync.team.unlock").into_owned(),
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
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(team.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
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

    if is_read_only {
        card = card.child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(view.t("cloud_sync.team.readonly_push_blocked").into_owned()),
        );
    }

    if let Some(status) = status_line
        && !status.is_empty()
    {
        card = card.child(
            div()
                .text_size(px(10.5))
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
                        .placeholder(view.t("cloud_sync.team.unlock_placeholder").into_owned())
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
                        view.t("cloud_sync.team.unlock").into_owned(),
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
        view.t("cloud_sync.team.editor.title_edit").into_owned()
    } else {
        view.t("cloud_sync.team.editor.title_new").into_owned()
    };

    let role_items = vec![
        SegmentedItem::new(view.t("cloud_sync.team.role.read_only").into_owned()),
        SegmentedItem::new(view.t("cloud_sync.team.role.read_write").into_owned()),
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
        SegmentedItem::new(view.t("cloud_sync.cipher.aes256gcm").into_owned()),
        SegmentedItem::new(view.t("cloud_sync.cipher.chacha20").into_owned()),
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
            &view.t("cloud_sync.team.field.name"),
            CloudSyncInputFocus::TeamName,
            &view.t("cloud_sync.team.placeholder.name"),
            inputs,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_text_field(
            &view.t("cloud_sync.team.field.vault_id"),
            CloudSyncInputFocus::TeamVaultId,
            &view.t("cloud_sync.team.placeholder.vault_id"),
            inputs,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_secret_field(
            &view.t("cloud_sync.team.field.passphrase"),
            CloudSyncInputFocus::TeamPassphrase,
            &view.t("cloud_sync.team.placeholder.passphrase"),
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
                        view.t("cloud_sync.team.field.role").into_owned(),
                        comp,
                    )
                    .control(role_seg)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "team-editor-cipher-row",
                        view.t("cloud_sync.field.cipher").into_owned(),
                        comp,
                    )
                    .stacked(true)
                    .control(cipher_seg)
                    .motion(motion),
                ),
        )
        .child(SectionHeader::new(
            view.t("cloud_sync.team.field.categories").into_owned(),
            comp,
        ))
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "team-cat-hosts",
                        view.t("cloud_sync.team.cat.hosts").into_owned(),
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
                        view.t("cloud_sync.team.cat.env_tags").into_owned(),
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
                        view.t("cloud_sync.team.cat.tunnels").into_owned(),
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
                        view.t("cloud_sync.team.cat.snippets").into_owned(),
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
                        view.t("cloud_sync.team.cat.credentials").into_owned(),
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
        .child(render_modal_text_field(
            &view.t("cloud_sync.team.field.folder_override"),
            CloudSyncInputFocus::TeamFolderOverride,
            &view.t("cloud_sync.team.placeholder.folder_override"),
            inputs,
            theme,
            motion,
            sink,
        ))
        .child(render_modal_text_field(
            &view.t("cloud_sync.team.field.gist_override"),
            CloudSyncInputFocus::TeamGistOverride,
            &view.t("cloud_sync.team.placeholder.gist_override"),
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
                view.t("cloud_sync.action.cancel").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(sink, CloudSyncMessage::CloseTeamVaultEditor)),
        )
        .child(
            Button::new(
                "team-editor-save",
                view.t("cloud_sync.action.save").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Check)
            .motion(motion)
            .on_click(dispatch(sink, CloudSyncMessage::TeamEditorSave)),
        );

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 560.0)
    } else {
        560.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 600.0)
    } else {
        600.0
    };

    Modal::new("cloud-sync-team-editor-modal", comp)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(title)
        .icon(IconName::Layers)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, CloudSyncMessage::CloseTeamVaultEditor))
        .child(body)
        .footer(footer)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_modal_text_field(
    label: &str,
    focus: CloudSyncInputFocus,
    placeholder: &str,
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
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.to_string()),
        )
        .child(
            TextInput::new(
                ("cloud-sync-team-field", focus.idx()),
                field.text().to_string(),
                ct,
            )
            .selection(field.selection_anchor(), field.cursor())
            .placeholder(placeholder.to_string())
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

#[allow(clippy::too_many_arguments)]
fn render_modal_secret_field(
    label: &str,
    focus: CloudSyncInputFocus,
    placeholder: &str,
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
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.to_string()),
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
            .placeholder(placeholder.to_string())
            .focused(is_focused)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.t("cloud_sync.tooltip.show_secret").into_owned(),
                view.t("cloud_sync.tooltip.hide_secret").into_owned(),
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
