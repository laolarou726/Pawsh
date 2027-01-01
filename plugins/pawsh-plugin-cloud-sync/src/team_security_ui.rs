//! Floating Z5 GPUI 0.3 **Team Vault Security, Ed25519 Keys & Tamper-Evident Audit Trail** modal
//! (`OVERLAY_TEAM_SECURITY`).
//!
//! Displays:
//! - Encryption-key rotation warning banner after key revocation.
//! - Local Ed25519 signing identity (OS keychain ONLY — never exposes private key material) with
//!   **Initialize**, **Rotate My Signing Key**, and **Rotate & Revoke Old Key** actions.
//! - Verified [`crate::team_crypto::SignedMemberManifest`] table with `Owner`/`Admin`/`Editor`/`Viewer`
//!   badges, active Ed25519 key IDs, and **Revoke Key** controls for authorized `Owner`/`Admin`s.
//! - Searchable, hash-chained **Tamper-Evident Audit Trail** with live signature verification badges.

use crate::PLUGIN_ID;
use crate::config::{TeamMemberRole, TeamVaultConfig};
use crate::i18n::CloudSyncKey;
use crate::state::{CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage};
use crate::team_audit::{
    AuditSignatureStatus, TeamAuditAction, TeamAuditFilter, TeamAuditFilterCategory, TeamAuditStore,
};
use crate::team_crypto::TrustedManifestState;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, EmptyState, Modal,
    SectionHeader, TextInput, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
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

/// Snapshot passed to [`render_team_security_modal`] so zero locks are held during GPUI rendering.
pub struct TeamSecurityRenderSnapshot<'a> {
    pub team: &'a TeamVaultConfig,
    pub manifest: Option<&'a TrustedManifestState>,
    pub audit_store: &'a TeamAuditStore,
    pub audit_filter: &'a TeamAuditFilter,
    pub inputs: &'a CloudSyncInputs,
    pub busy: bool,
}

fn role_label_key(role: TeamMemberRole) -> CloudSyncKey {
    match role {
        TeamMemberRole::Owner => CloudSyncKey::TeamRoleOwner,
        TeamMemberRole::Admin => CloudSyncKey::TeamRoleAdmin,
        TeamMemberRole::Editor => CloudSyncKey::TeamRoleEditor,
        TeamMemberRole::Viewer => CloudSyncKey::TeamRoleViewer,
    }
}

fn role_tone(role: TeamMemberRole) -> Tone {
    match role {
        TeamMemberRole::Owner => Tone::Accent,
        TeamMemberRole::Admin => Tone::Success,
        TeamMemberRole::Editor => Tone::Neutral,
        TeamMemberRole::Viewer => Tone::Warning,
    }
}

fn audit_action_label_key(action: TeamAuditAction) -> CloudSyncKey {
    match action {
        TeamAuditAction::Push => CloudSyncKey::TeamAuditActionPush,
        TeamAuditAction::ManifestUpdate => CloudSyncKey::TeamAuditActionManifest,
        TeamAuditAction::MemberAdded => CloudSyncKey::TeamAuditActionMemberAdded,
        TeamAuditAction::RoleChanged => CloudSyncKey::TeamAuditActionRoleChanged,
        TeamAuditAction::KeyRotated => CloudSyncKey::TeamAuditActionKeyRotated,
        TeamAuditAction::KeyRevoked => CloudSyncKey::TeamAuditActionKeyRevoked,
        TeamAuditAction::RejectedVerification => CloudSyncKey::TeamAuditActionRejected,
    }
}

fn localize_revoke_reason(reason: &str, view: &WorkspaceRenderView<'_>) -> SharedString {
    match reason {
        "revoked_from_ui" => view.msg(CloudSyncKey::TeamRevokeReasonUi),
        "self_key_rotation" => view.msg(CloudSyncKey::TeamRevokeReasonSelfRotation),
        "revoked_by_admin" => view.msg(CloudSyncKey::TeamRevokeReasonAdmin),
        other => SharedString::from(other.to_string()),
    }
}

/// Renders the floating Z5 Team Vault Security & Audit Trail modal (`OVERLAY_TEAM_SECURITY`).
pub fn render_team_security_modal(
    snap: Option<&TeamSecurityRenderSnapshot<'_>>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();

    let Some(snap) = snap else {
        return div().into_any_element();
    };

    let team = snap.team;
    let epoch = snap.manifest.map_or(team.trusted_manifest_epoch, |m| {
        m.current.body.manifest_epoch
    });
    let subtitle = view.fmt(CloudSyncKey::team_security_subtitle(
        team.name.as_str(),
        epoch,
    ));

    let local_role = team.effective_member_role();

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(density.modal_body_gap));

    // 1. Optional Encryption-Key Rotation Warning Banner (post-revocation).
    if team.encryption_key_rotation_required {
        body = body.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    Banner::new(
                        "team-sec-rotation-warn",
                        view.msg(CloudSyncKey::TeamRotationWarningBanner),
                        comp,
                    )
                    .tone(Tone::Warning)
                    .motion(motion),
                )
                .child(
                    div().flex().justify_end().child(
                        Button::new(
                            "team-sec-rotation-ack",
                            view.msg(CloudSyncKey::TeamRotationAckBtn),
                            comp,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Xs)
                        .icon(IconName::Check)
                        .disabled(snap.busy)
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            CloudSyncMessage::TeamAcknowledgeKeyRotation(team.vault_id.clone()),
                        )),
                    ),
                ),
        );
    }

    // 2. Local Ed25519 Signing Identity Card (keychain-only).
    body = body.child(render_signing_identity_card(
        snap, local_role, view, theme, motion, sink,
    ));

    // 3. Verified Signed Member Manifest & Revoked Keys.
    body = body
        .child(Divider::horizontal(comp))
        .child(render_manifest_section(
            snap, local_role, view, theme, motion, sink,
        ));

    // 4. Tamper-Evident Hash-Chained Audit Trail Viewer.
    body = body
        .child(Divider::horizontal(comp))
        .child(render_audit_section(snap, view, theme, motion, sink));

    let footer = div().flex().items_center().justify_end().child(
        Button::new(
            "team-security-close",
            view.msg(CloudSyncKey::ActionClose),
            comp,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_click(dispatch(sink, CloudSyncMessage::CloseTeamSecurity)),
    );

    Modal::new("cloud-sync-team-security-modal", comp)
        .width(640.0)
        .max_height(680.0)
        .scrollable(true)
        .title(view.msg(CloudSyncKey::TeamSecurityTitle))
        .subtitle(subtitle)
        .icon(IconName::ShieldCheck)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, CloudSyncMessage::CloseTeamSecurity))
        .child(body)
        .footer(footer)
        .into_any_element()
}

fn render_signing_identity_card(
    snap: &TeamSecurityRenderSnapshot<'_>,
    local_role: TeamMemberRole,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let team = snap.team;
    let has_manifest = snap.manifest.is_some();
    let busy = snap.busy;
    let comp = &theme.components;

    let key_line = match team.local_signing_key_id.as_deref() {
        Some(kid) => view.fmt(CloudSyncKey::team_signing_key_active(kid)),
        None => view.msg(CloudSyncKey::TeamSigningKeyMissing),
    };

    let mut actions = div().flex().items_center().flex_wrap().gap(ui_rem(6.0));
    if team.local_signing_key_id.is_none() || !has_manifest {
        actions = actions.child(
            Button::new(
                "team-sec-init-key",
                view.msg(CloudSyncKey::TeamSigningKeyInitBtn),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Xs)
            .icon(IconName::Key)
            .disabled(busy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                CloudSyncMessage::TeamBootstrapIdentity(team.vault_id.clone()),
            )),
        );
    } else if local_role.can_manage_manifest() {
        actions = actions
            .child(
                Button::new(
                    "team-sec-rotate-key",
                    view.msg(CloudSyncKey::TeamSigningKeyRotateBtn),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::RefreshCw)
                .disabled(busy)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamRotateSigningKey {
                        vault_id: team.vault_id.clone(),
                        revoke_old_immediately: false,
                    },
                )),
            )
            .child(
                Button::new(
                    "team-sec-rotate-revoke",
                    view.msg(CloudSyncKey::TeamSigningKeyRotateRevokeBtn),
                    comp,
                )
                .variant(ButtonVariant::Danger)
                .size(ControlSize::Xs)
                .icon(IconName::ShieldAlert)
                .disabled(busy)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::TeamRotateSigningKey {
                        vault_id: team.vault_id.clone(),
                        revoke_old_immediately: true,
                    },
                )),
            );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::TeamSigningSection),
            comp,
        ))
        .child(
            Card::new(comp)
                .padding(10.0)
                .gap(8.0)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(ui_rem(11.5))
                                .text_color(theme.text)
                                .child(key_line),
                        )
                        .child(
                            Badge::new(view.msg(role_label_key(local_role)), comp)
                                .tone(role_tone(local_role)),
                        ),
                )
                .child(actions),
        )
        .into_any_element()
}

fn render_manifest_section(
    snap: &TeamSecurityRenderSnapshot<'_>,
    local_role: TeamMemberRole,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let team = snap.team;
    let manifest = snap.manifest;
    let busy = snap.busy;
    let comp = &theme.components;
    let density = view.density();
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(density.form_field_gap))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::TeamMembersSection),
            comp,
        ));

    let Some(trusted) = manifest else {
        return col
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(view.msg(CloudSyncKey::TeamSigningKeyMissing)),
            )
            .into_any_element();
    };

    for (m_idx, member) in trusted.current.body.members.iter().enumerate() {
        let mut keys_row = div().flex().items_center().flex_wrap().gap(ui_rem(6.0));
        let can_revoke_target =
            local_role.can_manage_manifest() && local_role.can_manage_target_role(member.role);
        for (k_idx, key) in member.public_keys.iter().enumerate() {
            keys_row = keys_row.child(
                div()
                    .text_size(ui_rem(10.5))
                    .font_family("monospace")
                    .text_color(theme.text_muted)
                    .child(key.key_id.clone()),
            );
            let is_self_only_owner = member.role == TeamMemberRole::Owner
                && trusted
                    .current
                    .body
                    .members
                    .iter()
                    .filter(|m| m.role == TeamMemberRole::Owner)
                    .count()
                    <= 1
                && member.public_keys.len() <= 1;
            if can_revoke_target && !is_self_only_owner {
                keys_row = keys_row.child(
                    Button::new(
                        ("team-revoke-key", m_idx * 32 + k_idx),
                        view.msg(CloudSyncKey::TeamRevokeKeyBtn),
                        comp,
                    )
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Xs)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        CloudSyncMessage::TeamRevokeKey {
                            vault_id: team.vault_id.clone(),
                            member_id: member.member_id.clone(),
                            key_id: Some(key.key_id.clone()),
                            reason: "revoked_from_ui".to_string(),
                        },
                    )),
                );
            }
        }

        col = col.child(
            Card::new(comp)
                .padding(8.0)
                .gap(6.0)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_size(ui_rem(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .child(member.display_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(ui_rem(10.5))
                                        .text_color(theme.text_muted)
                                        .child(member.member_id.clone()),
                                ),
                        )
                        .child(
                            Badge::new(view.msg(role_label_key(member.role)), comp)
                                .tone(role_tone(member.role)),
                        ),
                )
                .child(keys_row),
        );
    }

    if !trusted.current.body.revoked_keys.is_empty() {
        let mut rev_box =
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(SectionHeader::new(
                    view.msg(CloudSyncKey::TeamRevokedKeysSection),
                    comp,
                ));
        for rev in &trusted.current.body.revoked_keys {
            let reason_text = localize_revoke_reason(&rev.reason, view);
            rev_box = rev_box.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text_muted)
                            .child(format!(
                                "{} ({}) · {reason_text}",
                                rev.key_id, rev.member_id
                            )),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text_muted)
                            .child(rev.revoked_at.clone()),
                    ),
            );
        }
        col = col.child(rev_box);
    }

    col.into_any_element()
}

fn render_audit_section(
    snap: &TeamSecurityRenderSnapshot<'_>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let report = snap.audit_store.verify_chain(snap.manifest);

    let chain_badge = if report.chain_intact {
        Badge::new(
            view.fmt(CloudSyncKey::team_audit_chain_verified(
                report.total_entries,
            )),
            comp,
        )
        .tone(Tone::Success)
        .icon(IconName::ShieldCheck)
    } else {
        Badge::new(
            view.fmt(CloudSyncKey::team_audit_chain_tampered(
                report.tampered_entries,
            )),
            comp,
        )
        .tone(Tone::Danger)
        .icon(IconName::ShieldAlert)
    };

    let header = SectionHeader::new(view.msg(CloudSyncKey::TeamAuditSection), comp)
        .trailing_element(chain_badge);

    let search_focus = CloudSyncInputFocus::TeamAuditSearch;
    let is_focused = snap.inputs.focused == Some(search_focus);
    let field = snap.inputs.field_ref(search_focus);
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);

    let search_input = TextInput::new("team-audit-search", field.text().to_string(), comp)
        .selection(field.selection_anchor(), field.cursor())
        .placeholder(view.msg(CloudSyncKey::TeamAuditSearchPlaceholder))
        .focused(is_focused)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(move |w, cx| {
            f_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    CloudSyncMessage::FocusInput(Some(search_focus)),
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
                        focus: search_focus,
                        anchor,
                        cursor,
                    },
                ),
                w,
                cx,
            );
        });

    let filter_chips_spec: &[(TeamAuditFilterCategory, CloudSyncKey)] = &[
        (
            TeamAuditFilterCategory::All,
            CloudSyncKey::TeamAuditFilterAll,
        ),
        (
            TeamAuditFilterCategory::Push,
            CloudSyncKey::TeamAuditFilterPush,
        ),
        (
            TeamAuditFilterCategory::Manifest,
            CloudSyncKey::TeamAuditFilterManifest,
        ),
        (
            TeamAuditFilterCategory::Keys,
            CloudSyncKey::TeamAuditFilterKeys,
        ),
        (
            TeamAuditFilterCategory::Rejected,
            CloudSyncKey::TeamAuditFilterRejected,
        ),
    ];

    let mut filter_row = div().flex().items_center().flex_wrap().gap(ui_rem(4.0));
    for (idx, &(cat, label_key)) in filter_chips_spec.iter().enumerate() {
        filter_row = filter_row.child(
            Chip::new(
                SharedString::from(format!("team-audit-chip-{idx}")),
                view.msg(label_key),
                comp,
            )
            .active(snap.audit_filter.category == cat)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(sink, CloudSyncMessage::TeamAuditSetFilter(cat))),
        );
    }

    let entries = snap
        .audit_store
        .filtered_entries(snap.audit_filter, &report);

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(view.density().form_field_gap))
        .child(header)
        .child(search_input)
        .child(filter_row);

    if entries.is_empty() {
        col = col.child(
            EmptyState::new(view.msg(CloudSyncKey::TeamAuditEmpty), comp).icon(IconName::History),
        );
        return col.into_any_element();
    }

    // Bound visible audit rows in modal for snappy rendering while search narrows any of 2,000 rows.
    for (entry, sig_status) in entries.into_iter().take(40) {
        let (badge_key, badge_tone) = match sig_status {
            AuditSignatureStatus::Verified => (CloudSyncKey::TeamAuditBadgeVerified, Tone::Success),
            AuditSignatureStatus::VerifiedHistoricalKey => {
                (CloudSyncKey::TeamAuditBadgeHistorical, Tone::Accent)
            }
            AuditSignatureStatus::Unsigned => (CloudSyncKey::TeamAuditBadgeUnsigned, Tone::Neutral),
            AuditSignatureStatus::Tampered => (CloudSyncKey::TeamAuditBadgeTampered, Tone::Danger),
        };
        let action_label = view.msg(audit_action_label_key(entry.action));
        col = col.child(
            Card::new(comp)
                .padding(8.0)
                .gap(4.0)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_size(ui_rem(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .child(format!("#{} · {action_label}", entry.seq)),
                                )
                                .child(
                                    div()
                                        .text_size(ui_rem(10.0))
                                        .text_color(theme.text_muted)
                                        .child(format!(
                                            "{} ({})",
                                            entry.actor_member_id, entry.actor_key_id
                                        )),
                                ),
                        )
                        .child(Badge::new(view.msg(badge_key), comp).tone(badge_tone)),
                )
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .child(format!("{} — {}", entry.timestamp_utc, entry.detail)),
                ),
        );
    }

    col.into_any_element()
}
