//! Preferences -> Cloud Sync settings tab UI for `pawsh.cloud_sync`.

use crate::PLUGIN_ID;
use crate::config::{AUTO_SYNC_DEBOUNCE_PRESETS, CloudSyncConfig, ProviderKind, WebDavAuthMode};
use crate::crypto::{KdfProfile, PERSONAL_VAULT_ID, VaultCipher};
use crate::i18n::CloudSyncKey;
use crate::personal_scopes::{PersonalScopeId, PersonalScopeStatusMap, ScopeSyncStatus};
use crate::state::{
    CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage, SavedSecretHints, SyncNotice, SyncOp,
    SyncStatus,
};
use crate::team::TeamSyncedItemRecord;
use crate::team_ui::{TeamVaultsRenderSnapshot, render_team_vaults_section};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::{
    HostAction, SettingsBadgeTone, SettingsSubSectionDescriptor, SyncScopeDescriptor,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, SecretInput,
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

/// Stable sub-section slugs for Preferences -> Cloud Sync in Sub-Menu mode.
pub const SUB_ENCRYPTION: &str = "encryption";
pub const SUB_PROVIDER: &str = "provider";
pub const SUB_SCOPES: &str = "scopes";
pub const SUB_HISTORY_TEAMS: &str = "history_teams";

/// Snapshot passed to [`render_settings_tab`] so no lock is held while constructing GPUI elements.
pub struct SettingsRenderSnapshot {
    pub config: CloudSyncConfig,
    pub inputs: CloudSyncInputs,
    pub status: SyncStatus,
    pub status_notice: Option<SyncNotice>,
    pub unlocked: bool,
    pub has_vault_on_disk: bool,
    pub has_sealed_session_secrets: bool,
    pub has_ram_secrets: bool,
    pub secrets_dirty: bool,
    pub saved_secret_hints: SavedSecretHints,
    pub has_active_conflict: bool,
    pub personal_history_count: usize,
    pub discovered_contributors: Vec<SyncScopeDescriptor>,
    pub personal_scope_statuses: PersonalScopeStatusMap,
    pub team_unlocked_ids: BTreeSet<String>,
    pub team_statuses: BTreeMap<String, String>,
    pub team_synced_items: BTreeMap<String, Vec<TeamSyncedItemRecord>>,
    pub active_team_unlock_id: Option<String>,
}

fn localize_notice(notice: &SyncNotice, view: &WorkspaceRenderView<'_>) -> SharedString {
    match notice {
        SyncNotice::VaultUnlockedInMemory => view.msg(CloudSyncKey::NoticeUnlockedInMemory),
        SyncNotice::VaultUnlockedRestoredDisk => view.msg(CloudSyncKey::NoticeUnlockedRestoredDisk),
        SyncNotice::VaultUnlockedRestoredSession => {
            view.msg(CloudSyncKey::NoticeUnlockedRestoredSession)
        }
        SyncNotice::CredentialsSaved => view.msg(CloudSyncKey::NoticeCredsSaved),
        SyncNotice::CredentialsMemoryOnly => view.msg(CloudSyncKey::NoticeCredsMemoryOnly),
        SyncNotice::NoRemoteVaultYet => view.msg(CloudSyncKey::NoticeNoRemoteVault),
        SyncNotice::Pushed { revision } => view.fmt(CloudSyncKey::notice_pushed(*revision)),
        SyncNotice::Pulled {
            remote_device,
            revision,
        } => view.fmt(CloudSyncKey::notice_pulled(
            remote_device.as_str(),
            *revision,
        )),
        SyncNotice::ConflictMergeApplied => view.msg(CloudSyncKey::NoticeConflictMerged),
        SyncNotice::CheckpointSaved => view.msg(CloudSyncKey::NoticeCheckpointSaved),
        SyncNotice::RolledBack { revision } => {
            view.fmt(CloudSyncKey::notice_rolled_back(*revision))
        }
        SyncNotice::WeakPassphrase => view.msg(CloudSyncKey::ErrWeakPassphrase),
        SyncNotice::WrongPassphrase => view.msg(CloudSyncKey::ErrWrongPassphrase),
        SyncNotice::VaultLockedForSync => view.msg(CloudSyncKey::ErrUnlockRequiredForSync),
        SyncNotice::VaultLockedForTest => view.msg(CloudSyncKey::ErrUnlockRequiredForTest),
        SyncNotice::VaultLockedForSave => view.msg(CloudSyncKey::ErrUnlockRequiredForSave),
        SyncNotice::VaultLockedForAction => view.msg(CloudSyncKey::ErrUnlockRequiredForAction),
        SyncNotice::MissingS3Credentials => view.msg(CloudSyncKey::ErrMissingS3Credentials),
        SyncNotice::MissingS3AccessKey => view.msg(CloudSyncKey::ErrMissingS3AccessKey),
        SyncNotice::MissingS3SecretKey => view.msg(CloudSyncKey::ErrMissingS3SecretKey),
        SyncNotice::MissingGithubPat => view.msg(CloudSyncKey::ErrMissingGithubPat),
        SyncNotice::MissingEndpointUrl => view.msg(CloudSyncKey::ErrMissingEndpointUrl),
        SyncNotice::InvalidS3Bucket => view.msg(CloudSyncKey::ErrInvalidS3Bucket),
        SyncNotice::MissingFolderPath => view.msg(CloudSyncKey::ErrMissingFolderPath),
        SyncNotice::HttpsRequired => view.msg(CloudSyncKey::ErrHttpsRequired),
    }
}

fn provider_label_key(kind: ProviderKind) -> CloudSyncKey {
    match kind {
        ProviderKind::GitHubGist => CloudSyncKey::ProviderGithubGist,
        ProviderKind::WebDav => CloudSyncKey::ProviderWebDav,
        ProviderKind::S3 => CloudSyncKey::ProviderS3,
        ProviderKind::LocalFolder => CloudSyncKey::ProviderFolder,
    }
}

fn count_enabled_personal_scopes(cfg: &CloudSyncConfig) -> usize {
    let s = &cfg.scopes;
    [
        s.core_terminal,
        s.appearance,
        s.plugins,
        s.hosts,
        s.keybindings,
        s.launch_configs,
        s.runbooks,
        s.history,
    ]
    .into_iter()
    .filter(|&on| on)
    .count()
}

/// Builds the 4 macOS-style sub-menu descriptors for Preferences -> Cloud Sync.
pub fn build_settings_sub_sections(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let cfg = &snap.config;
    let enabled_scopes = count_enabled_personal_scopes(cfg);
    let team_count = cfg.team_vaults.len();
    let (enc_badge, enc_tone) = if snap.unlocked {
        (
            view.msg(CloudSyncKey::StatusReady).to_string(),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.msg(CloudSyncKey::StatusLocked).to_string(),
            SettingsBadgeTone::Neutral,
        )
    };
    let provider_badge = view.msg(provider_label_key(cfg.provider)).to_string();
    let scopes_badge = view
        .fmt(CloudSyncKey::overview_scopes_badge(enabled_scopes, 8))
        .to_string();
    let scopes_tone = if enabled_scopes > 0 {
        SettingsBadgeTone::Accent
    } else {
        SettingsBadgeTone::Neutral
    };
    let history_teams_badge = view
        .fmt(CloudSyncKey::overview_history_teams_badge(
            snap.personal_history_count,
            team_count,
        ))
        .to_string();
    let history_teams_tone = if team_count > 0 {
        SettingsBadgeTone::Accent
    } else {
        SettingsBadgeTone::Neutral
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_ENCRYPTION,
            CloudSyncKey::SubEncryptionTitle.key(),
            CloudSyncKey::SubEncryptionDesc.key(),
        )
        .with_icon_path(IconName::Lock.asset_path())
        .with_badge(enc_badge, enc_tone)
        .with_keywords([
            CloudSyncKey::SectionEncryption.key(),
            CloudSyncKey::FieldPassphrase.key(),
            "argon2",
            "aes",
            "chacha20",
            "e2ee",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_PROVIDER,
            CloudSyncKey::SubProviderTitle.key(),
            CloudSyncKey::SubProviderDesc.key(),
        )
        .with_icon_path(IconName::CloudSync.asset_path())
        .with_badge(provider_badge, SettingsBadgeTone::Accent)
        .with_keywords([
            CloudSyncKey::SectionProvider.key(),
            "gist",
            "webdav",
            "s3",
            "folder",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SCOPES,
            CloudSyncKey::SubScopesTitle.key(),
            CloudSyncKey::SubScopesDesc.key(),
        )
        .with_icon_path(IconName::Layers.asset_path())
        .with_badge(scopes_badge, scopes_tone)
        .with_keywords([
            CloudSyncKey::SectionScopes.key(),
            CloudSyncKey::SectionVault.key(),
            "auto sync",
            "credentials",
            "vault",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_HISTORY_TEAMS,
            CloudSyncKey::SubHistoryTeamsTitle.key(),
            CloudSyncKey::SubHistoryTeamsDesc.key(),
        )
        .with_icon_path(IconName::Users.asset_path())
        .with_badge(history_teams_badge, history_teams_tone)
        .with_keywords([
            CloudSyncKey::SectionHistory.key(),
            CloudSyncKey::SectionTeamVaults.key(),
            "snapshot",
            "rollback",
            "team",
            "audit",
        ]),
    ]
}

fn build_status_badges(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let comp = &view.theme.components;
    let vault_badge = if snap.unlocked {
        Badge::new(view.msg(CloudSyncKey::StatusReady), comp)
            .tone(Tone::Success)
            .icon(IconName::Unlock)
    } else {
        Badge::new(view.msg(CloudSyncKey::StatusLocked), comp)
            .tone(Tone::Neutral)
            .icon(IconName::Lock)
    };

    let secondary_badge: Option<(SharedString, Tone)> = match &snap.status {
        SyncStatus::Locked | SyncStatus::Ready(_) => None,
        SyncStatus::Busy(op) => Some((
            match op {
                SyncOp::Unlocking => view.msg(CloudSyncKey::StatusUnlocking),
                SyncOp::Locking => view.msg(CloudSyncKey::StatusLocking),
                SyncOp::Testing => view.msg(CloudSyncKey::StatusTesting),
                SyncOp::Pushing => view.msg(CloudSyncKey::StatusPushing),
                SyncOp::Pulling => view.msg(CloudSyncKey::StatusPulling),
                SyncOp::Merging => view.msg(CloudSyncKey::StatusMerging),
                SyncOp::RollingBack => view.msg(CloudSyncKey::StatusRollingBack),
                SyncOp::TeamSyncing => view.msg(CloudSyncKey::StatusTeamSyncing),
            },
            Tone::Accent,
        )),
        SyncStatus::Synced { .. } => Some((view.msg(CloudSyncKey::StatusSynced), Tone::Success)),
        SyncStatus::Conflict { .. } => {
            Some((view.msg(CloudSyncKey::StatusConflict), Tone::Warning))
        }
        SyncStatus::Error(_) => Some((view.msg(CloudSyncKey::StatusError), Tone::Danger)),
    };

    let mut status_badges = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(vault_badge);
    if let Some((label, tone)) = secondary_badge {
        status_badges = status_badges.child(Badge::new(label, comp).tone(tone));
    }
    status_badges.into_any_element()
}

fn build_quick_action_bar(
    id_prefix: &'static str,
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &view.theme.components;
    let motion = view.effective_motion();
    let busy = matches!(snap.status, SyncStatus::Busy(_));
    let cfg = &snap.config;
    let s_test = Rc::clone(sink);
    let s_push = Rc::clone(sink);
    let s_pull = Rc::clone(sink);
    let s_lock = Rc::clone(sink);

    let mut action_bar = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(
                SharedString::from(format!("{id_prefix}-test")),
                view.msg(CloudSyncKey::ActionTest),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Plug)
            .disabled(busy)
            .motion(motion)
            .on_click(move |window, cx| {
                s_test(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::TestConnection),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Button::new(
                SharedString::from(format!("{id_prefix}-push")),
                view.msg(CloudSyncKey::ActionPush),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Upload)
            .disabled(busy || !snap.unlocked || !cfg.scopes.any_selected())
            .motion(motion)
            .on_click(move |window, cx| {
                s_push(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::PushNow { force: false },
                    ),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Button::new(
                SharedString::from(format!("{id_prefix}-pull")),
                view.msg(CloudSyncKey::ActionPull),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .disabled(busy || !snap.unlocked || !cfg.scopes.any_selected())
            .motion(motion)
            .on_click(move |window, cx| {
                s_pull(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::PullNow),
                    window,
                    cx,
                );
            }),
        );

    if snap.unlocked {
        action_bar = action_bar.child(
            Button::new(
                SharedString::from(format!("{id_prefix}-lock")),
                view.msg(CloudSyncKey::ActionLock),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Lock)
            .disabled(busy)
            .motion(motion)
            .on_click(move |window, cx| {
                s_lock(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::LockVault),
                    window,
                    cx,
                );
            }),
        );
    }

    action_bar.into_any_element()
}

fn build_status_banner(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let comp = &view.theme.components;
    let motion = view.effective_motion();
    let busy = matches!(snap.status, SyncStatus::Busy(_));
    match &snap.status {
        SyncStatus::Conflict {
            remote_device,
            remote_updated_at,
            remote_revision,
            ..
        } => {
            let msg = view.fmt(CloudSyncKey::conflict_banner(
                remote_device.as_str(),
                *remote_revision,
                remote_updated_at.as_str(),
            ));
            let s_resolve_c = Rc::clone(sink);
            let s_pull_c = Rc::clone(sink);
            let s_force_c = Rc::clone(sink);
            let s_dismiss_c = Rc::clone(sink);
            let mut conflict_actions = div().flex().items_center().flex_wrap().gap(px(6.0));
            if snap.has_active_conflict {
                conflict_actions = conflict_actions.child(
                    Button::new(
                        "cloud-sync-conflict-resolve",
                        view.msg(CloudSyncKey::ActionResolveConflicts),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Xs)
                    .icon(IconName::AlertTriangle)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_resolve_c(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::OpenConflictDiff,
                            ),
                            window,
                            cx,
                        );
                    }),
                );
            }
            conflict_actions = conflict_actions
                .child(
                    Button::new(
                        "cloud-sync-conflict-pull",
                        view.msg(CloudSyncKey::ActionPullRemote),
                        comp,
                    )
                    .variant(if snap.has_active_conflict {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Primary
                    })
                    .size(ControlSize::Xs)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_pull_c(
                            HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::PullNow),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "cloud-sync-conflict-force",
                        view.msg(CloudSyncKey::ActionForcePush),
                        comp,
                    )
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Xs)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_force_c(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::PushNow { force: true },
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "cloud-sync-conflict-dismiss",
                        view.msg(CloudSyncKey::ActionDismiss),
                        comp,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_dismiss_c(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::DismissConflict,
                            ),
                            window,
                            cx,
                        );
                    }),
                );
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        Banner::new("cloud-sync-conflict-banner", msg, comp)
                            .tone(Tone::Warning)
                            .motion(motion),
                    )
                    .child(conflict_actions)
                    .into_any_element(),
            )
        }
        SyncStatus::Error(err) => {
            let text = snap.status_notice.as_ref().map_or_else(
                || SharedString::from(err.clone()),
                |n| localize_notice(n, view),
            );
            Some(
                Banner::new("cloud-sync-error-banner", text, comp)
                    .tone(Tone::Danger)
                    .motion(motion)
                    .into_any_element(),
            )
        }
        SyncStatus::Ready(msg) if !msg.is_empty() || snap.status_notice.is_some() => {
            let text = snap.status_notice.as_ref().map_or_else(
                || SharedString::from(msg.clone()),
                |n| localize_notice(n, view),
            );
            (!text.is_empty()).then(|| {
                Banner::new("cloud-sync-ready-banner", text, comp)
                    .tone(Tone::Accent)
                    .motion(motion)
                    .into_any_element()
            })
        }
        SyncStatus::Synced { message, .. }
            if !message.is_empty() || snap.status_notice.is_some() =>
        {
            let text = snap.status_notice.as_ref().map_or_else(
                || SharedString::from(message.clone()),
                |n| localize_notice(n, view),
            );
            (!text.is_empty()).then(|| {
                Banner::new("cloud-sync-synced-banner", text, comp)
                    .tone(Tone::Success)
                    .motion(motion)
                    .into_any_element()
            })
        }
        _ => None,
    }
}

/// Renders the compact Level-1 status overview card + quick actions above the Cloud Sync sub-menu rows.
pub fn render_settings_overview_header(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let cfg = &snap.config;

    let last_sync_line = match &cfg.last_synced_at {
        Some(at) => view.fmt(CloudSyncKey::meta_last_sync(
            at.as_str(),
            cfg.last_synced_revision,
        )),
        None => view.msg(CloudSyncKey::MetaNeverSynced),
    };
    let enabled_scopes = count_enabled_personal_scopes(cfg);
    let team_count = cfg.team_vaults.len();

    let meta_badges = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(view.msg(provider_label_key(cfg.provider)), comp)
                .tone(Tone::Accent)
                .icon(IconName::CloudSync)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(CloudSyncKey::overview_scopes_badge(enabled_scopes, 8)),
                comp,
            )
            .tone(if enabled_scopes > 0 {
                Tone::Neutral
            } else {
                Tone::Warning
            })
            .icon(IconName::Layers)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(CloudSyncKey::overview_teams_badge(team_count)),
                comp,
            )
            .tone(Tone::Neutral)
            .icon(IconName::Users)
            .size(ControlSize::Xs),
        );

    let card = Card::new(comp)
        .gap(m.card_pad.min(8.0))
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(build_status_badges(snap, view))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(last_sync_line),
                ),
        )
        .child(meta_badges)
        .child(build_quick_action_bar(
            "cloud-sync-overview-btn",
            snap,
            view,
            sink,
        ));

    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(card);
    if let Some(banner) = build_status_banner(snap, view, sink) {
        root = root.child(banner);
    }
    root.into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloudSyncSectionFilter {
    All,
    Encryption,
    Provider,
    Scopes,
    HistoryTeams,
}

/// Renders a drilled-in macOS-style sub-section of Preferences -> Cloud Sync.
pub fn render_settings_sub_section(
    sub_section_id: &str,
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let filter = match sub_section_id {
        SUB_ENCRYPTION => CloudSyncSectionFilter::Encryption,
        SUB_PROVIDER => CloudSyncSectionFilter::Provider,
        SUB_SCOPES => CloudSyncSectionFilter::Scopes,
        SUB_HISTORY_TEAMS => CloudSyncSectionFilter::HistoryTeams,
        _ => return None,
    };
    Some(render_settings_sections(filter, snap, view, sink))
}

pub fn render_settings_tab(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_settings_sections(CloudSyncSectionFilter::All, snap, view, sink)
}

fn render_settings_sections(
    filter: CloudSyncSectionFilter,
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();
    let busy = matches!(snap.status, SyncStatus::Busy(_));
    let cfg = &snap.config;

    let mut root = div().w_full().flex().flex_col().gap(px(14.0));

    if filter == CloudSyncSectionFilter::All {
        let last_sync_line = match &cfg.last_synced_at {
            Some(at) => view.fmt(CloudSyncKey::meta_last_sync(
                at.as_str(),
                cfg.last_synced_revision,
            )),
            None => view.msg(CloudSyncKey::MetaNeverSynced),
        };
        root = root
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(theme.text_muted)
                                    .child(last_sync_line),
                            ),
                    )
                    .child(build_status_badges(snap, view)),
            )
            .child(build_quick_action_bar("cloud-sync-btn", snap, view, sink));
    }

    if let Some(banner) = build_status_banner(snap, view, sink) {
        root = root.child(banner);
    }

    // 2. Zero-Knowledge Encryption Section
    let s_unlock = Rc::clone(sink);
    let s_save_creds = Rc::clone(sink);
    let s_rem = Rc::clone(sink);

    let mut enc_section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::SectionEncryption),
            comp,
        ));

    if snap.unlocked {
        let summary_text = if cfg.remember_encrypted_credentials {
            if snap.has_ram_secrets && snap.secrets_dirty {
                view.msg(CloudSyncKey::VaultUnlockedSummaryPendingSave)
            } else if snap.has_vault_on_disk || snap.has_ram_secrets {
                view.msg(CloudSyncKey::VaultUnlockedSummaryDisk)
            } else {
                view.msg(CloudSyncKey::VaultUnlockedSummaryEmpty)
            }
        } else if snap.has_ram_secrets {
            view.msg(CloudSyncKey::VaultUnlockedSummarySession)
        } else {
            view.msg(CloudSyncKey::VaultUnlockedSummaryEmpty)
        };

        let mut unlocked_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(view.msg(CloudSyncKey::StatusReady)),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .child(summary_text),
                    ),
            );

        if cfg.remember_encrypted_credentials && snap.has_ram_secrets && snap.secrets_dirty {
            unlocked_row = unlocked_row.child(
                div().flex_shrink_0().child(
                    Button::new(
                        "cloud-sync-btn-save-creds",
                        view.msg(CloudSyncKey::ActionSaveCreds),
                        comp,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::Lock)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_save_creds(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::SaveCredentials,
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
            );
        }

        enc_section = enc_section.child(
            Card::new(comp)
                .tone(Tone::Success)
                .padding(10.0)
                .child(unlocked_row),
        );
    } else {
        if snap.has_vault_on_disk {
            enc_section = enc_section.child(
                Banner::new(
                    "cloud-sync-vault-detected",
                    view.msg(CloudSyncKey::HintVaultPresent),
                    comp,
                )
                .tone(Tone::Accent)
                .motion(motion),
            );
        } else if snap.has_sealed_session_secrets {
            enc_section = enc_section.child(
                Banner::new(
                    "cloud-sync-session-sealed",
                    view.msg(CloudSyncKey::HintSessionVaultSealed),
                    comp,
                )
                .tone(Tone::Accent)
                .motion(motion),
            );
        }

        enc_section = enc_section.child(
            div()
                .flex()
                .items_end()
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_secret_field(
                    view.msg(CloudSyncKey::FieldPassphrase),
                    None,
                    CloudSyncInputFocus::Passphrase,
                    view.msg(CloudSyncKey::PlaceholderPassphrase),
                    &snap.inputs,
                    view,
                    theme,
                    motion,
                    sink,
                )))
                .child(
                    Button::new(
                        "cloud-sync-btn-unlock",
                        view.msg(CloudSyncKey::ActionUnlock),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Md)
                    .icon(IconName::Unlock)
                    .disabled(busy || snap.inputs.passphrase.is_empty())
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_unlock(
                            HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::UnlockVault),
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }

    enc_section = enc_section.child({
        let s_cipher = Rc::clone(sink);
        let s_kdf = Rc::clone(sink);
        SettingsGroup::new(comp)
            .motion(motion)
            .child(
                SettingRow::new(
                    "cloud-sync-cipher-row",
                    view.msg(CloudSyncKey::FieldCipher),
                    comp,
                )
                .stacked(true)
                .control(
                    SegmentedControl::new(
                        "cloud-sync-cipher-seg",
                        vec![
                            SegmentedItem::new(view.msg(CloudSyncKey::CipherAes256Gcm)),
                            SegmentedItem::new(view.msg(CloudSyncKey::CipherChaCha20)),
                        ],
                        cfg.vault_cipher.index(),
                        comp,
                    )
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_change(move |idx, w, cx| {
                        s_cipher(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::SetVaultCipher(VaultCipher::from_index(idx)),
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .motion(motion),
            )
            .child(
                SettingRow::new(
                    "cloud-sync-kdf-row",
                    view.msg(CloudSyncKey::FieldKdfProfile),
                    comp,
                )
                .stacked(true)
                .control(
                    SegmentedControl::new(
                        "cloud-sync-kdf-seg",
                        vec![
                            SegmentedItem::new(view.msg(CloudSyncKey::KdfInteractive)),
                            SegmentedItem::new(view.msg(CloudSyncKey::KdfSensitive)),
                        ],
                        cfg.vault_kdf_profile.index(),
                        comp,
                    )
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_change(move |idx, w, cx| {
                        s_kdf(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::SetVaultKdfProfile(KdfProfile::from_index(idx)),
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .motion(motion),
            )
            .child(
                ToggleRow::new(
                    "cloud-sync-toggle-remember-creds",
                    view.msg(CloudSyncKey::ToggleRememberCreds),
                    cfg.remember_encrypted_credentials,
                    comp,
                )
                .subtitle(view.msg(CloudSyncKey::ToggleRememberCredsDesc))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    s_rem(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CloudSyncMessage::ToggleRememberCreds,
                        ),
                        window,
                        cx,
                    );
                }),
            )
    });

    // 3. Third-Party Provider Section
    let providers = [
        (ProviderKind::GitHubGist, CloudSyncKey::ProviderGithubGist),
        (ProviderKind::WebDav, CloudSyncKey::ProviderWebDav),
        (ProviderKind::S3, CloudSyncKey::ProviderS3),
        (ProviderKind::LocalFolder, CloudSyncKey::ProviderFolder),
    ];
    let mut provider_selector = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));
    for (pidx, (kind, label_key)) in providers.into_iter().enumerate() {
        let s_prov = Rc::clone(sink);
        provider_selector = provider_selector.child(
            Chip::new(
                SharedString::from(format!("cloud-sync-provider-chip-{pidx}")),
                view.msg(label_key),
                comp,
            )
            .active(cfg.provider == kind)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(move |window, cx| {
                s_prov(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::SetProvider(kind)),
                    window,
                    cx,
                );
            }),
        );
    }

    let provider_fields = render_provider_fields(snap, view, theme, motion, sink);

    // 4. Sync Scopes & Auto-Sync Section
    let s_core = Rc::clone(sink);
    let s_app = Rc::clone(sink);
    let s_plug = Rc::clone(sink);
    let s_hosts = Rc::clone(sink);
    let s_kb = Rc::clone(sink);
    let s_lc = Rc::clone(sink);
    let s_rb = Rc::clone(sink);
    let s_hist = Rc::clone(sink);
    let s_auto = Rc::clone(sink);

    let scope_short_key = |scope: PersonalScopeId| -> CloudSyncKey {
        match scope {
            PersonalScopeId::Hosts => CloudSyncKey::ScopeShortHosts,
            PersonalScopeId::Keybindings => CloudSyncKey::ScopeShortKeybindings,
            PersonalScopeId::LaunchConfigs => CloudSyncKey::ScopeShortLaunchConfigs,
            PersonalScopeId::Runbooks => CloudSyncKey::ScopeShortRunbooks,
            PersonalScopeId::History => CloudSyncKey::ScopeShortHistory,
        }
    };
    let scope_badge = |scope: PersonalScopeId| -> Option<(SharedString, Tone, Option<String>)> {
        match snap.personal_scope_statuses.get(&scope) {
            Some(ScopeSyncStatus::Synced { item_count, .. }) => Some((
                view.fmt(CloudSyncKey::scope_status_synced(*item_count)),
                Tone::Success,
                None,
            )),
            Some(ScopeSyncStatus::Skipped { reason }) => Some((
                view.msg(CloudSyncKey::ScopeStatusSkipped),
                Tone::Neutral,
                Some(reason.clone()),
            )),
            Some(ScopeSyncStatus::Error { message }) => Some((
                view.msg(CloudSyncKey::ScopeStatusError),
                Tone::Danger,
                Some(message.clone()),
            )),
            None | Some(ScopeSyncStatus::Idle) => None,
        }
    };

    let mut scopes_group = SettingsGroup::new(comp)
        .motion(motion)
        .child(
            ToggleRow::new(
                "cloud-sync-scope-core",
                view.msg(CloudSyncKey::ScopeCore),
                cfg.scopes.core_terminal,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeCoreDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_core(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeCore),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-appearance",
                view.msg(CloudSyncKey::ScopeAppearance),
                cfg.scopes.appearance,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeAppearanceDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_app(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeAppearance),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-plugins",
                view.msg(CloudSyncKey::ScopePlugins),
                cfg.scopes.plugins,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopePluginsDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_plug(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopePlugins),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-hosts",
                view.msg(CloudSyncKey::ScopeHosts),
                cfg.scopes.hosts,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeHostsDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_hosts(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeHosts),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-keybindings",
                view.msg(CloudSyncKey::ScopeKeybindings),
                cfg.scopes.keybindings,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeKeybindingsDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_kb(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeKeybindings),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-launch-configs",
                view.msg(CloudSyncKey::ScopeLaunchConfigs),
                cfg.scopes.launch_configs,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeLaunchConfigsDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_lc(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::ToggleScopeLaunchConfigs,
                    ),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-runbooks",
                view.msg(CloudSyncKey::ScopeRunbooks),
                cfg.scopes.runbooks,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeRunbooksDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_rb(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeRunbooks),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-scope-history",
                view.msg(CloudSyncKey::ScopeHistory),
                cfg.scopes.history,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ScopeHistoryDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_hist(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeHistory),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "cloud-sync-toggle-auto",
                view.msg(CloudSyncKey::ToggleAutoSync),
                cfg.auto_sync,
                comp,
            )
            .subtitle(view.msg(CloudSyncKey::ToggleAutoSyncDesc))
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_auto(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleAutoSync),
                    window,
                    cx,
                );
            }),
        );

    let density = view.density();
    if cfg.auto_sync {
        let mut preset_chips = div().flex().items_center().flex_wrap().gap(ui_rem(6.0));
        for (idx, secs) in AUTO_SYNC_DEBOUNCE_PRESETS.into_iter().enumerate() {
            let label = if secs >= 60 && secs.is_multiple_of(60) {
                view.fmt(CloudSyncKey::auto_sync_interval_mins(secs / 60))
            } else {
                view.fmt(CloudSyncKey::auto_sync_interval_secs(secs))
            };
            let s_int = Rc::clone(sink);
            preset_chips = preset_chips.child(
                Chip::new(
                    SharedString::from(format!("cloud-sync-debounce-chip-{idx}")),
                    label,
                    comp,
                )
                .active(cfg.auto_sync_debounce_secs == secs)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    s_int(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CloudSyncMessage::SetAutoSyncDebounceSecs(secs),
                        ),
                        window,
                        cx,
                    );
                }),
            );
        }
        scopes_group = scopes_group.child(
            SettingRow::new(
                "cloud-sync-debounce-row",
                view.msg(CloudSyncKey::FieldAutoSyncInterval),
                comp,
            )
            .indent(true)
            .stacked(true)
            .control(preset_chips)
            .motion(motion),
        );
    }

    let mut scope_status_strip = div().flex().items_center().flex_wrap().gap(ui_rem(6.0));
    let mut scope_detail_lines = div().flex().flex_col().gap(ui_rem(3.0));
    let mut has_any_scope_status = false;
    let mut has_any_scope_detail = false;
    for scope in PersonalScopeId::ALL {
        if let Some((badge_text, tone, detail_opt)) = scope_badge(scope) {
            has_any_scope_status = true;
            let short_label = view.msg(scope_short_key(scope));
            scope_status_strip = scope_status_strip
                .child(Badge::new(format!("{short_label}: {badge_text}"), comp).tone(tone));
            if let Some(detail) = detail_opt
                && !detail.trim().is_empty()
            {
                has_any_scope_detail = true;
                let color = if tone == Tone::Danger {
                    theme.danger
                } else {
                    theme.text_muted
                };
                scope_detail_lines = scope_detail_lines.child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(color)
                        .child(format!("{short_label}: {detail}")),
                );
            }
        }
    }

    let mut scopes_section = div()
        .flex()
        .flex_col()
        .gap(ui_rem(density.form_field_gap))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::SectionScopes),
            comp,
        ))
        .child(scopes_group);
    if has_any_scope_status {
        scopes_section = scopes_section.child(scope_status_strip);
    }
    if has_any_scope_detail {
        scopes_section = scopes_section.child(scope_detail_lines);
    }

    // 5. Opt-In Encrypted Credential & Snippet Vault Section
    let s_vault = Rc::clone(sink);
    let s_vcreds = Rc::clone(sink);
    let s_vkeys = Rc::clone(sink);
    let s_vplug = Rc::clone(sink);

    let mut vault_group = SettingsGroup::new(comp).motion(motion).child(
        ToggleRow::new(
            "cloud-sync-scope-encrypted-vault",
            view.msg(CloudSyncKey::ScopeEncryptedVault),
            cfg.scopes.encrypted_vault,
            comp,
        )
        .motion(motion)
        .on_toggle(move |window, cx| {
            s_vault(
                HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleScopeEncryptedVault),
                window,
                cx,
            );
        }),
    );

    if cfg.scopes.encrypted_vault {
        vault_group = vault_group
            .child(
                ToggleRow::new(
                    "cloud-sync-vault-ssh-creds",
                    view.msg(CloudSyncKey::ScopeVaultSshCreds),
                    cfg.scopes.vault_ssh_credentials,
                    comp,
                )
                .indent(true)
                .motion(motion)
                .on_toggle(move |window, cx| {
                    s_vcreds(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CloudSyncMessage::ToggleVaultSshCredentials,
                        ),
                        window,
                        cx,
                    );
                }),
            )
            .child(
                ToggleRow::new(
                    "cloud-sync-vault-ssh-keys",
                    view.msg(CloudSyncKey::ScopeVaultSshKeys),
                    cfg.scopes.vault_ssh_keys,
                    comp,
                )
                .indent(true)
                .motion(motion)
                .on_toggle(move |window, cx| {
                    s_vkeys(
                        HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleVaultSshKeys),
                        window,
                        cx,
                    );
                }),
            )
            .child(
                ToggleRow::new(
                    "cloud-sync-vault-plugin-scopes",
                    view.msg(CloudSyncKey::ScopeVaultPluginScopes),
                    cfg.scopes.vault_plugin_scopes,
                    comp,
                )
                .indent(true)
                .motion(motion)
                .on_toggle(move |window, cx| {
                    s_vplug(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CloudSyncMessage::ToggleVaultPluginScopes,
                        ),
                        window,
                        cx,
                    );
                }),
            );
    }

    let mut vault_section = div()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::SectionVault),
            comp,
        ))
        .child(vault_group);

    if cfg.scopes.encrypted_vault
        && cfg.scopes.vault_plugin_scopes
        && !snap.discovered_contributors.is_empty()
    {
        let mut contrib_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(view.fmt(CloudSyncKey::vault_contributors_active(
                        snap.discovered_contributors.len(),
                    ))),
            );
        for (c_idx, desc) in snap.discovered_contributors.iter().enumerate() {
            let enabled = cfg.is_contributor_scope_enabled(&desc.scope_id);
            let scope_id = desc.scope_id.clone();
            let s_contrib = Rc::clone(sink);
            contrib_row = contrib_row.child(
                Button::new(("cloud-sync-contrib", c_idx), desc.scope_id.clone(), comp)
                    .variant(if enabled {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        s_contrib(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::ToggleContributorScope(scope_id.clone()),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }
        vault_section = vault_section.child(contrib_row);
    }

    // 6. Snapshot Revision History & Safe Rollback Section
    let s_hist_open = Rc::clone(sink);
    let s_hist_snap = Rc::clone(sink);
    let history_section = div()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::SectionHistory),
            comp,
        ))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.fmt(CloudSyncKey::history_summary(
                    snap.personal_history_count,
                    cfg.max_history_snapshots,
                ))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "cloud-sync-open-history",
                        view.msg(CloudSyncKey::ActionOpenHistory),
                        comp,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::History)
                    .disabled(busy)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        s_hist_open(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::OpenRevisionHistory {
                                    vault_id: PERSONAL_VAULT_ID.to_string(),
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "cloud-sync-manual-snapshot",
                        view.msg(CloudSyncKey::ActionCreateCheckpoint),
                        comp,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Plus)
                    .disabled(busy || !snap.unlocked)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        s_hist_snap(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::CreateManualSnapshot,
                            ),
                            w,
                            cx,
                        );
                    }),
                ),
        );

    // 7. Shared Team Vaults Management Section
    let team_snap = TeamVaultsRenderSnapshot {
        team_vaults: &cfg.team_vaults,
        unlocked_ids: &snap.team_unlocked_ids,
        statuses: &snap.team_statuses,
        synced_items: &snap.team_synced_items,
        active_unlock_id: snap.active_team_unlock_id.as_deref(),
        inputs: &snap.inputs,
        busy,
    };
    let team_section = render_team_vaults_section(&team_snap, view, theme, motion, sink);

    let provider_section = div()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(SectionHeader::new(
            view.msg(CloudSyncKey::SectionProvider),
            comp,
        ))
        .child(provider_selector)
        .child(provider_fields);

    match filter {
        CloudSyncSectionFilter::All => root
            .child(Divider::horizontal(comp))
            .child(enc_section)
            .child(Divider::horizontal(comp))
            .child(provider_section)
            .child(Divider::horizontal(comp))
            .child(scopes_section)
            .child(Divider::horizontal(comp))
            .child(vault_section)
            .child(Divider::horizontal(comp))
            .child(history_section)
            .child(Divider::horizontal(comp))
            .child(team_section)
            .into_any_element(),
        CloudSyncSectionFilter::Encryption => root.child(enc_section).into_any_element(),
        CloudSyncSectionFilter::Provider => root.child(provider_section).into_any_element(),
        CloudSyncSectionFilter::Scopes => root
            .child(scopes_section)
            .child(Divider::horizontal(comp))
            .child(vault_section)
            .into_any_element(),
        CloudSyncSectionFilter::HistoryTeams => root
            .child(history_section)
            .child(Divider::horizontal(comp))
            .child(team_section)
            .into_any_element(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SecretFieldState {
    /// Non-empty secret saved cleanly in `credentials.enc`.
    SavedOnDisk,
    /// Non-empty secret in RAM with disk persistence enabled (pending save on sync/lock).
    ConfiguredPendingSave,
    /// Non-empty secret in RAM in session-only mode (`remember_encrypted_credentials == false`).
    SessionOnly,
    /// Empty input while vault is locked, and a saved/sealed encrypted secret will auto-restore.
    LockedSaved,
    /// Empty input and required for this provider.
    MissingRequired,
    /// Empty input and optional for this provider (e.g. anonymous WebDAV).
    MissingOptional,
}

fn classify_provider_secret(
    snap: &SettingsRenderSnapshot,
    focus: CloudSyncInputFocus,
    required: bool,
) -> SecretFieldState {
    if !snap.inputs.field_ref(focus).is_empty() {
        if snap.config.remember_encrypted_credentials {
            if snap.has_vault_on_disk && !snap.secrets_dirty {
                return SecretFieldState::SavedOnDisk;
            }
            return SecretFieldState::ConfiguredPendingSave;
        }
        return SecretFieldState::SessionOnly;
    }

    let locked_with_saved = !snap.unlocked
        && (snap.has_vault_on_disk || snap.has_sealed_session_secrets)
        && snap
            .saved_secret_hints
            .has_secret_for(focus, snap.has_vault_on_disk);
    if locked_with_saved {
        return SecretFieldState::LockedSaved;
    }

    if required {
        SecretFieldState::MissingRequired
    } else {
        SecretFieldState::MissingOptional
    }
}

/// Computes the honest status badge `(label, tone)` and state-aware placeholder for a provider
/// secret field — never showing fake `"••••••••"` mask dots when the secret is empty.
fn provider_secret_status(
    snap: &SettingsRenderSnapshot,
    focus: CloudSyncInputFocus,
    required: bool,
    empty_placeholder: SharedString,
    view: &WorkspaceRenderView<'_>,
) -> (Option<(SharedString, Tone)>, SharedString) {
    match classify_provider_secret(snap, focus, required) {
        SecretFieldState::SavedOnDisk => (
            Some((view.msg(CloudSyncKey::SecretBadgeSaved), Tone::Success)),
            empty_placeholder,
        ),
        SecretFieldState::ConfiguredPendingSave => (
            Some((view.msg(CloudSyncKey::SecretBadgeReady), Tone::Accent)),
            empty_placeholder,
        ),
        SecretFieldState::SessionOnly => (
            Some((view.msg(CloudSyncKey::SecretBadgeSession), Tone::Accent)),
            empty_placeholder,
        ),
        SecretFieldState::LockedSaved => (
            Some((
                view.msg(CloudSyncKey::SecretBadgeLockedSaved),
                Tone::Neutral,
            )),
            view.msg(CloudSyncKey::PlaceholderSecretLockedSaved),
        ),
        SecretFieldState::MissingRequired => (
            Some((view.msg(CloudSyncKey::SecretBadgeRequired), Tone::Warning)),
            empty_placeholder,
        ),
        SecretFieldState::MissingOptional => (None, empty_placeholder),
    }
}

fn render_provider_fields(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cfg = &snap.config;
    let inputs = &snap.inputs;
    let comp = &theme.components;
    match cfg.provider {
        ProviderKind::GitHubGist => {
            let (pat_badge, pat_placeholder) = provider_secret_status(
                snap,
                CloudSyncInputFocus::GithubPat,
                true,
                view.msg(CloudSyncKey::PlaceholderGithubPat),
                view,
            );
            div()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(render_secret_field(
                    view.msg(CloudSyncKey::FieldGithubPat),
                    pat_badge,
                    CloudSyncInputFocus::GithubPat,
                    pat_placeholder,
                    inputs,
                    view,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(ui_rem(8.0))
                        .child(div().flex_1().min_w(ui_rem(160.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldGistId),
                            CloudSyncInputFocus::GistId,
                            view.msg(CloudSyncKey::PlaceholderGistId),
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(ui_rem(150.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldGistFilename),
                            CloudSyncInputFocus::GistFilename,
                            "pawsh-sync-v1.json",
                            inputs,
                            theme,
                            motion,
                            sink,
                        ))),
                )
                .into_any_element()
        }

        ProviderKind::WebDav => {
            let auth_items = vec![
                SegmentedItem::new(view.msg(CloudSyncKey::AuthBasic)),
                SegmentedItem::new(view.msg(CloudSyncKey::AuthBearer)),
            ];
            let auth_idx = usize::from(cfg.webdav_auth_mode == WebDavAuthMode::Bearer);
            let s_auth = Rc::clone(sink);
            let s_http = Rc::clone(sink);
            let auth_seg = SegmentedControl::new("cloud-sync-dav-auth", auth_items, auth_idx, comp)
                .size(ControlSize::Sm)
                .compact()
                .motion(motion)
                .on_change(move |idx, window, cx| {
                    let mode = if idx == 1 {
                        WebDavAuthMode::Bearer
                    } else {
                        WebDavAuthMode::Basic
                    };
                    s_auth(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CloudSyncMessage::SetWebDavAuthMode(mode),
                        ),
                        window,
                        cx,
                    );
                });

            let mut col = div()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(render_text_field(
                    view.msg(CloudSyncKey::FieldWebDavUrl),
                    CloudSyncInputFocus::WebDavUrl,
                    view.msg(CloudSyncKey::PlaceholderWebDavUrl),
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(render_text_field(
                    view.msg(CloudSyncKey::FieldWebDavPath),
                    CloudSyncInputFocus::WebDavPath,
                    "pawsh-sync-v1.json",
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    SettingsGroup::new(comp).motion(motion).child(
                        SettingRow::new(
                            "cloud-sync-dav-auth-row",
                            view.msg(CloudSyncKey::FieldWebDavAuth),
                            comp,
                        )
                        .control(auth_seg)
                        .motion(motion),
                    ),
                );

            if cfg.webdav_auth_mode == WebDavAuthMode::Basic {
                let (dav_badge, dav_placeholder) = provider_secret_status(
                    snap,
                    CloudSyncInputFocus::WebDavPassword,
                    !cfg.webdav_username.trim().is_empty(),
                    view.msg(CloudSyncKey::PlaceholderWebDavPassword),
                    view,
                );
                col = col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(ui_rem(8.0))
                        .child(div().flex_1().min_w(ui_rem(180.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldWebDavUsername),
                            CloudSyncInputFocus::WebDavUsername,
                            "user@example.com",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(200.0))
                                .child(render_secret_field(
                                    view.msg(CloudSyncKey::FieldWebDavPassword),
                                    dav_badge,
                                    CloudSyncInputFocus::WebDavPassword,
                                    dav_placeholder,
                                    inputs,
                                    view,
                                    theme,
                                    motion,
                                    sink,
                                )),
                        ),
                );
            } else {
                let (tok_badge, tok_placeholder) = provider_secret_status(
                    snap,
                    CloudSyncInputFocus::WebDavPassword,
                    true,
                    view.msg(CloudSyncKey::PlaceholderWebDavToken),
                    view,
                );
                col = col.child(render_secret_field(
                    view.msg(CloudSyncKey::FieldWebDavToken),
                    tok_badge,
                    CloudSyncInputFocus::WebDavPassword,
                    tok_placeholder,
                    inputs,
                    view,
                    theme,
                    motion,
                    sink,
                ));
            }

            col.child(
                SettingsGroup::new(comp).motion(motion).child(
                    ToggleRow::new(
                        "cloud-sync-dav-http",
                        view.msg(CloudSyncKey::ToggleAllowHttp),
                        cfg.webdav_allow_insecure_http,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_http(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                CloudSyncMessage::ToggleWebDavAllowHttp,
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
            )
            .into_any_element()
        }

        ProviderKind::S3 => {
            let s_path = Rc::clone(sink);
            let s_http = Rc::clone(sink);
            let (s3_badge, s3_placeholder) = provider_secret_status(
                snap,
                CloudSyncInputFocus::S3SecretKey,
                true,
                view.msg(CloudSyncKey::PlaceholderS3SecretKey),
                view,
            );
            div()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(render_text_field(
                    view.msg(CloudSyncKey::FieldS3Endpoint),
                    CloudSyncInputFocus::S3Endpoint,
                    view.msg(CloudSyncKey::PlaceholderS3Endpoint),
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(ui_rem(8.0))
                        .child(div().flex_1().min_w(ui_rem(110.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldS3Region),
                            CloudSyncInputFocus::S3Region,
                            "auto",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(ui_rem(140.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldS3Bucket),
                            CloudSyncInputFocus::S3Bucket,
                            "pawsh-sync",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(ui_rem(150.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldS3ObjectKey),
                            CloudSyncInputFocus::S3ObjectKey,
                            "pawsh-sync-v1.json",
                            inputs,
                            theme,
                            motion,
                            sink,
                        ))),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_end()
                        .flex_wrap()
                        .gap(ui_rem(8.0))
                        .child(div().flex_1().min_w(ui_rem(160.0)).child(render_text_field(
                            view.msg(CloudSyncKey::FieldS3AccessKey),
                            CloudSyncInputFocus::S3AccessKeyId,
                            "AKIA…",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(200.0))
                                .child(render_secret_field(
                                    view.msg(CloudSyncKey::FieldS3SecretKey),
                                    s3_badge,
                                    CloudSyncInputFocus::S3SecretKey,
                                    s3_placeholder,
                                    inputs,
                                    view,
                                    theme,
                                    motion,
                                    sink,
                                )),
                        ),
                )
                .child(
                    SettingsGroup::new(comp)
                        .motion(motion)
                        .child(
                            ToggleRow::new(
                                "cloud-sync-s3-path-style",
                                view.msg(CloudSyncKey::ToggleS3PathStyle),
                                cfg.s3_force_path_style,
                                comp,
                            )
                            .subtitle(view.msg(CloudSyncKey::ToggleS3PathStyleDesc))
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                s_path(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        CloudSyncMessage::ToggleS3ForcePathStyle,
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            ToggleRow::new(
                                "cloud-sync-s3-http",
                                view.msg(CloudSyncKey::ToggleAllowHttp),
                                cfg.s3_allow_insecure_http,
                                comp,
                            )
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                s_http(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        CloudSyncMessage::ToggleS3AllowHttp,
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .into_any_element()
        }

        ProviderKind::LocalFolder => div()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .child(render_dir_field(
                view.msg(CloudSyncKey::FieldFolderPath),
                CloudSyncInputFocus::FolderPath,
                view.msg(CloudSyncKey::PlaceholderFolderPath),
                inputs,
                view,
                theme,
                motion,
                sink,
            ))
            .child(render_text_field(
                view.msg(CloudSyncKey::FieldFolderFilename),
                CloudSyncInputFocus::FolderFilename,
                "pawsh-sync-v1.json",
                inputs,
                theme,
                motion,
                sink,
            ))
            .into_any_element(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "directory field renderer takes label, focus target, placeholder, input state, view, theme, motion, and action sink"
)]
fn render_dir_field(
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
    let (anchor, cursor) = (field.selection_anchor(), field.cursor());
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);
    let b_sink = Rc::clone(sink);

    let input = TextInput::new(
        ("cloud-sync-field", focus.idx()),
        field.text().to_string(),
        ct,
    )
    .selection(anchor, cursor)
    .placeholder(placeholder.into())
    .focused(is_focused)
    .size(ControlSize::Md)
    .motion(motion)
    .on_focus(move |window, cx| {
        f_sink(
            HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::FocusInput(Some(focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        s_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                CloudSyncMessage::SetSelection {
                    focus,
                    anchor,
                    cursor,
                },
            ),
            window,
            cx,
        );
    });

    let input_row = browse_dir_input_row(
        format!("cloud-sync-dir-{}", focus.idx()),
        input,
        None,
        view.i18n.as_ref(),
        ct,
        move |chosen, window, cx| {
            b_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    CloudSyncMessage::SetInputText {
                        focus,
                        text: chosen,
                    },
                ),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Md)
    .motion(motion);

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .min_h(ui_rem(18.0))
                .flex()
                .items_center()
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
    reason = "settings field renderer takes label, focus target, placeholder, input state, theme, motion, and action sink"
)]
fn render_text_field(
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
    let (anchor, cursor) = (field.selection_anchor(), field.cursor());
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .min_h(ui_rem(18.0))
                .flex()
                .items_center()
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
                ("cloud-sync-field", focus.idx()),
                field.text().to_string(),
                ct,
            )
            .selection(anchor, cursor)
            .placeholder(placeholder.into())
            .focused(is_focused)
            .size(ControlSize::Md)
            .motion(motion)
            .on_focus(move |window, cx| {
                f_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::FocusInput(Some(focus)),
                    ),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                s_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::SetSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "secret field renderer takes label, optional status badge, focus target, placeholder, input state, view, theme, motion, and action sink"
)]
fn render_secret_field(
    label: impl Into<SharedString>,
    status_badge: Option<(SharedString, Tone)>,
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
    let (anchor, cursor) = (field.selection_anchor(), field.cursor());
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);
    let r_sink = Rc::clone(sink);

    let mut label_row = div()
        .w_full()
        .min_w_0()
        .min_h(ui_rem(18.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label.into()),
        );
    if let Some((badge_label, badge_tone)) = status_badge {
        label_row = label_row.child(
            div()
                .flex_shrink_0()
                .child(Badge::new(badge_label, ct).tone(badge_tone)),
        );
    }

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(label_row)
        .child(
            SecretInput::new(
                ("cloud-sync-secret", focus.idx()),
                field.text().to_string(),
                visible,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .selection(anchor, cursor)
            .placeholder(placeholder.into())
            .focused(is_focused)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.msg(CloudSyncKey::TooltipShowSecret),
                view.msg(CloudSyncKey::TooltipHideSecret),
            )
            .motion(motion)
            .on_focus(move |window, cx| {
                f_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::FocusInput(Some(focus)),
                    ),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                s_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::SetSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    window,
                    cx,
                );
            })
            .on_toggle_reveal(move |window, cx| {
                r_sink(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleReveal(focus)),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProviderSecrets;

    fn base_snapshot() -> SettingsRenderSnapshot {
        SettingsRenderSnapshot {
            config: CloudSyncConfig::default(),
            inputs: CloudSyncInputs::default(),
            status: SyncStatus::Locked,
            status_notice: None,
            unlocked: false,
            has_vault_on_disk: false,
            has_sealed_session_secrets: false,
            has_ram_secrets: false,
            secrets_dirty: false,
            saved_secret_hints: SavedSecretHints::default(),
            has_active_conflict: false,
            personal_history_count: 0,
            discovered_contributors: Vec::new(),
            personal_scope_statuses: PersonalScopeStatusMap::new(),
            team_unlocked_ids: BTreeSet::new(),
            team_statuses: BTreeMap::new(),
            team_synced_items: BTreeMap::new(),
            active_team_unlock_id: None,
        }
    }

    #[test]
    fn secret_field_indicator_accurately_reflects_locked_saved_session_and_missing_states() {
        let mut snap = base_snapshot();

        // Empty & unlocked -> MissingRequired (never pretends saved).
        snap.unlocked = true;
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::S3SecretKey, true),
            SecretFieldState::MissingRequired
        );
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::WebDavPassword, false),
            SecretFieldState::MissingOptional
        );

        // Filled, remember ON, dirty -> ConfiguredPendingSave; clean & on disk -> SavedOnDisk.
        snap.inputs.s3_secret_key.set_text("real-secret");
        snap.secrets_dirty = true;
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::S3SecretKey, true),
            SecretFieldState::ConfiguredPendingSave
        );
        snap.has_vault_on_disk = true;
        snap.secrets_dirty = false;
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::S3SecretKey, true),
            SecretFieldState::SavedOnDisk
        );

        // Memory-only mode -> SessionOnly.
        snap.config.remember_encrypted_credentials = false;
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::S3SecretKey, true),
            SecretFieldState::SessionOnly
        );

        // Locked with sealed session secrets -> S3 is LockedSaved, unconfigured WebDAV is MissingRequired.
        let mut sec = ProviderSecrets::default();
        sec.s3_secret_access_key = "real-secret".to_string();
        snap.unlocked = false;
        snap.has_vault_on_disk = false;
        snap.has_sealed_session_secrets = true;
        snap.inputs.clear_secrets();
        snap.saved_secret_hints = SavedSecretHints::from_secrets(&sec);
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::S3SecretKey, true),
            SecretFieldState::LockedSaved
        );
        assert_eq!(
            classify_provider_secret(&snap, CloudSyncInputFocus::WebDavPassword, true),
            SecretFieldState::MissingRequired
        );
    }
}
