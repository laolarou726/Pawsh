//! Preferences -> Cloud Sync settings tab UI for `pawsh.cloud_sync`.

use crate::PLUGIN_ID;
use crate::config::{CloudSyncConfig, ProviderKind, WebDavAuthMode};
use crate::crypto::{KdfProfile, PERSONAL_VAULT_ID, VaultCipher};
use crate::state::{CloudSyncInputFocus, CloudSyncInputs, CloudSyncMessage, SyncOp, SyncStatus};
use crate::team::TeamSyncedItemRecord;
use crate::team_ui::{TeamVaultsRenderSnapshot, render_team_vaults_section};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::{HostAction, SyncScopeDescriptor};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, Divider, SecretInput, SectionHeader,
    SegmentedControl, SegmentedItem, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Snapshot passed to [`render_settings_tab`] so no lock is held while constructing GPUI elements.
pub struct SettingsRenderSnapshot {
    pub config: CloudSyncConfig,
    pub inputs: CloudSyncInputs,
    pub status: SyncStatus,
    pub unlocked: bool,
    pub has_vault_on_disk: bool,
    pub has_ram_secrets: bool,
    pub has_active_conflict: bool,
    pub personal_history_count: usize,
    pub discovered_contributors: Vec<SyncScopeDescriptor>,
    pub team_unlocked_ids: BTreeSet<String>,
    pub team_statuses: BTreeMap<String, String>,
    pub team_synced_items: BTreeMap<String, Vec<TeamSyncedItemRecord>>,
    pub active_team_unlock_id: Option<String>,
}

pub fn render_settings_tab(
    snap: &SettingsRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();
    let busy = matches!(snap.status, SyncStatus::Busy(_));
    let cfg = &snap.config;

    // 1. Status badge & subtitle
    let (status_label, status_tone) = match &snap.status {
        SyncStatus::Locked => (
            view.t("cloud_sync.status.locked").into_owned(),
            Tone::Neutral,
        ),
        SyncStatus::Ready(_) => (view.t("cloud_sync.status.ready").into_owned(), Tone::Accent),
        SyncStatus::Busy(op) => (
            match op {
                SyncOp::Unlocking => view.t("cloud_sync.status.unlocking").into_owned(),
                SyncOp::Testing => view.t("cloud_sync.status.testing").into_owned(),
                SyncOp::Pushing => view.t("cloud_sync.status.pushing").into_owned(),
                SyncOp::Pulling => view.t("cloud_sync.status.pulling").into_owned(),
                SyncOp::Merging => view.t("cloud_sync.status.merging").into_owned(),
                SyncOp::RollingBack => view.t("cloud_sync.status.rolling_back").into_owned(),
                SyncOp::TeamSyncing => view.t("cloud_sync.status.team_syncing").into_owned(),
            },
            Tone::Accent,
        ),
        SyncStatus::Synced { .. } => (
            view.t("cloud_sync.status.synced").into_owned(),
            Tone::Success,
        ),
        SyncStatus::Conflict { .. } => (
            view.t("cloud_sync.status.conflict").into_owned(),
            Tone::Warning,
        ),
        SyncStatus::Error(_) => (view.t("cloud_sync.status.error").into_owned(), Tone::Danger),
    };

    let last_sync_line = match &cfg.last_synced_at {
        Some(at) => view.t_args(
            "cloud_sync.meta.last_sync",
            &[
                ("time", at.as_str()),
                ("rev", &cfg.last_synced_revision.to_string()),
            ],
        ),
        None => view.t("cloud_sync.meta.never_synced").into_owned(),
    };

    // Quick action bar: Test Connection / Push Now / Pull Now / Lock Vault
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
                "cloud-sync-btn-test",
                view.t("cloud_sync.action.test").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Wifi)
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
                "cloud-sync-btn-push",
                view.t("cloud_sync.action.push").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::ArrowUp)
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
                "cloud-sync-btn-pull",
                view.t("cloud_sync.action.pull").into_owned(),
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
                "cloud-sync-btn-lock",
                view.t("cloud_sync.action.lock").into_owned(),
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

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(view.t("cloud_sync.settings.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .child(view.t("cloud_sync.settings.subtitle").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.text_muted)
                                .child(last_sync_line),
                        ),
                )
                .child(Badge::new(status_label, comp).tone(status_tone)),
        )
        .child(action_bar);

    // Optional live feedback / conflict banner
    match &snap.status {
        SyncStatus::Conflict {
            remote_device,
            remote_updated_at,
            remote_revision,
            ..
        } => {
            let msg = view.t_args(
                "cloud_sync.conflict.banner",
                &[
                    ("device", remote_device.as_str()),
                    ("rev", &remote_revision.to_string()),
                    ("time", remote_updated_at.as_str()),
                ],
            );
            let s_resolve_c = Rc::clone(sink);
            let s_pull_c = Rc::clone(sink);
            let s_force_c = Rc::clone(sink);
            let s_dismiss_c = Rc::clone(sink);
            let mut conflict_actions = div().flex().items_center().flex_wrap().gap(px(6.0));
            if snap.has_active_conflict {
                conflict_actions = conflict_actions.child(
                    Button::new(
                        "cloud-sync-conflict-resolve",
                        view.t("cloud_sync.action.resolve_conflicts").into_owned(),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Xs)
                    .icon(IconName::ShieldAlert)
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
                        view.t("cloud_sync.action.pull_remote").into_owned(),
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
                        view.t("cloud_sync.action.force_push").into_owned(),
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
                        view.t("cloud_sync.action.dismiss").into_owned(),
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
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        Banner::new("cloud-sync-conflict-banner", msg, comp)
                            .tone(Tone::Warning)
                            .motion(motion),
                    )
                    .child(conflict_actions),
            );
        }
        SyncStatus::Error(err) => {
            root = root.child(
                Banner::new("cloud-sync-error-banner", err.clone(), comp)
                    .tone(Tone::Danger)
                    .motion(motion),
            );
        }
        SyncStatus::Ready(msg) if !msg.is_empty() => {
            root = root.child(
                Banner::new("cloud-sync-ready-banner", msg.clone(), comp)
                    .tone(Tone::Accent)
                    .motion(motion),
            );
        }
        SyncStatus::Synced { message, .. } if !message.is_empty() => {
            root = root.child(
                Banner::new("cloud-sync-synced-banner", message.clone(), comp)
                    .tone(Tone::Success)
                    .motion(motion),
            );
        }
        _ => {}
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
            view.t("cloud_sync.section.encryption").into_owned(),
            comp,
        ));

    if !snap.unlocked && snap.has_vault_on_disk {
        enc_section = enc_section.child(
            Banner::new(
                "cloud-sync-vault-detected",
                view.t("cloud_sync.hint.vault_present").into_owned(),
                comp,
            )
            .tone(Tone::Accent)
            .motion(motion),
        );
    }

    enc_section = enc_section
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_secret_field(
                    &view.t("cloud_sync.field.passphrase"),
                    CloudSyncInputFocus::Passphrase,
                    &view.t("cloud_sync.placeholder.passphrase"),
                    &snap.inputs,
                    view,
                    theme,
                    motion,
                    sink,
                )))
                .child(
                    Button::new(
                        "cloud-sync-btn-unlock",
                        view.t("cloud_sync.action.unlock").into_owned(),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Md)
                    .icon(IconName::Key)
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
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("cloud_sync.hint.zero_knowledge").into_owned()),
        )
        .child({
            let s_cipher = Rc::clone(sink);
            let s_kdf = Rc::clone(sink);
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_muted)
                                .child(view.t("cloud_sync.field.cipher").into_owned()),
                        )
                        .child(
                            SegmentedControl::new(
                                "cloud-sync-cipher-seg",
                                vec![
                                    SegmentedItem::new(
                                        view.t("cloud_sync.cipher.aes256gcm").into_owned(),
                                    ),
                                    SegmentedItem::new(
                                        view.t("cloud_sync.cipher.chacha20").into_owned(),
                                    ),
                                ],
                                cfg.vault_cipher.index(),
                                comp,
                            )
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_change(move |idx, w, cx| {
                                s_cipher(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        CloudSyncMessage::SetVaultCipher(VaultCipher::from_index(
                                            idx,
                                        )),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_muted)
                                .child(view.t("cloud_sync.field.kdf_profile").into_owned()),
                        )
                        .child(
                            SegmentedControl::new(
                                "cloud-sync-kdf-seg",
                                vec![
                                    SegmentedItem::new(
                                        view.t("cloud_sync.kdf.interactive").into_owned(),
                                    ),
                                    SegmentedItem::new(
                                        view.t("cloud_sync.kdf.sensitive").into_owned(),
                                    ),
                                ],
                                cfg.vault_kdf_profile.index(),
                                comp,
                            )
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_change(move |idx, w, cx| {
                                s_kdf(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        CloudSyncMessage::SetVaultKdfProfile(
                                            KdfProfile::from_index(idx),
                                        ),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                )
        })
        .child(
            ToggleRow::new(
                "cloud-sync-toggle-remember-creds",
                view.t("cloud_sync.toggle.remember_creds").into_owned(),
                cfg.remember_encrypted_credentials,
                comp,
            )
            .subtitle(view.t("cloud_sync.toggle.remember_creds_desc").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_rem(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleRememberCreds),
                    window,
                    cx,
                );
            }),
        );

    if snap.unlocked && cfg.remember_encrypted_credentials && snap.has_ram_secrets {
        enc_section = enc_section.child(
            div().flex().items_center().child(
                Button::new(
                    "cloud-sync-btn-save-creds",
                    view.t("cloud_sync.action.save_creds").into_owned(),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Lock)
                .disabled(busy)
                .motion(motion)
                .on_click(move |window, cx| {
                    s_save_creds(
                        HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::SaveCredentials),
                        window,
                        cx,
                    );
                }),
            ),
        );
    }

    // 3. Third-Party Provider Section
    let provider_items = vec![
        SegmentedItem::new(view.t("cloud_sync.provider.github_gist").into_owned()),
        SegmentedItem::new(view.t("cloud_sync.provider.webdav").into_owned()),
        SegmentedItem::new(view.t("cloud_sync.provider.s3").into_owned()),
        SegmentedItem::new(view.t("cloud_sync.provider.folder").into_owned()),
    ];
    let s_prov = Rc::clone(sink);
    let provider_selector = SegmentedControl::new(
        "cloud-sync-provider-seg",
        provider_items,
        cfg.provider.index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        s_prov(
            HostAction::plugin_message(
                PLUGIN_ID,
                CloudSyncMessage::SetProvider(ProviderKind::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let provider_fields = render_provider_fields(cfg, &snap.inputs, view, theme, motion, sink);

    // 4. Sync Scopes & Auto-Sync Section
    let s_core = Rc::clone(sink);
    let s_app = Rc::clone(sink);
    let s_plug = Rc::clone(sink);
    let s_auto = Rc::clone(sink);

    let scopes_section = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(SectionHeader::new(
            view.t("cloud_sync.section.scopes").into_owned(),
            comp,
        ))
        .child(
            ToggleRow::new(
                "cloud-sync-scope-core",
                view.t("cloud_sync.scope.core").into_owned(),
                cfg.scopes.core_terminal,
                comp,
            )
            .subtitle(view.t("cloud_sync.scope.core_desc").into_owned())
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
                view.t("cloud_sync.scope.appearance").into_owned(),
                cfg.scopes.appearance,
                comp,
            )
            .subtitle(view.t("cloud_sync.scope.appearance_desc").into_owned())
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
                view.t("cloud_sync.scope.plugins").into_owned(),
                cfg.scopes.plugins,
                comp,
            )
            .subtitle(view.t("cloud_sync.scope.plugins_desc").into_owned())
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
                "cloud-sync-toggle-auto",
                view.t("cloud_sync.toggle.auto_sync").into_owned(),
                cfg.auto_sync,
                comp,
            )
            .subtitle(view.t("cloud_sync.toggle.auto_sync_desc").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_auto(
                    HostAction::plugin_message(PLUGIN_ID, CloudSyncMessage::ToggleAutoSync),
                    window,
                    cx,
                );
            }),
        );

    // 5. Opt-In Encrypted Credential & Snippet Vault Section
    let s_vault = Rc::clone(sink);
    let s_vcreds = Rc::clone(sink);
    let s_vkeys = Rc::clone(sink);
    let s_vplug = Rc::clone(sink);

    let mut vault_section = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(SectionHeader::new(
            view.t("cloud_sync.section.vault").into_owned(),
            comp,
        ))
        .child(
            ToggleRow::new(
                "cloud-sync-scope-encrypted-vault",
                view.t("cloud_sync.scope.encrypted_vault").into_owned(),
                cfg.scopes.encrypted_vault,
                comp,
            )
            .subtitle(view.t("cloud_sync.scope.encrypted_vault_desc").into_owned())
            .motion(motion)
            .on_toggle(move |window, cx| {
                s_vault(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        CloudSyncMessage::ToggleScopeEncryptedVault,
                    ),
                    window,
                    cx,
                );
            }),
        );

    if cfg.scopes.encrypted_vault {
        vault_section = vault_section
            .child(
                ToggleRow::new(
                    "cloud-sync-vault-ssh-creds",
                    view.t("cloud_sync.scope.vault_ssh_creds").into_owned(),
                    cfg.scopes.vault_ssh_credentials,
                    comp,
                )
                .subtitle(view.t("cloud_sync.scope.vault_ssh_creds_desc").into_owned())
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
                    view.t("cloud_sync.scope.vault_ssh_keys").into_owned(),
                    cfg.scopes.vault_ssh_keys,
                    comp,
                )
                .subtitle(view.t("cloud_sync.scope.vault_ssh_keys_desc").into_owned())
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
                    view.t("cloud_sync.scope.vault_plugin_scopes").into_owned(),
                    cfg.scopes.vault_plugin_scopes,
                    comp,
                )
                .subtitle(
                    view.t("cloud_sync.scope.vault_plugin_scopes_desc")
                        .into_owned(),
                )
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

        if cfg.scopes.vault_plugin_scopes {
            if snap.discovered_contributors.is_empty() {
                vault_section = vault_section.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("cloud_sync.vault.contributors_none").into_owned()),
                );
            } else {
                let mut contrib_row = div().flex().items_center().flex_wrap().gap(px(6.0)).child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t_args(
                            "cloud_sync.vault.contributors_active",
                            &[("count", &snap.discovered_contributors.len().to_string())],
                        )),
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
        }
    }

    // 6. Snapshot Revision History & Safe Rollback Section
    let s_hist_open = Rc::clone(sink);
    let s_hist_snap = Rc::clone(sink);
    let history_section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(
            view.t("cloud_sync.section.history").into_owned(),
            comp,
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t_args(
                    "cloud_sync.history.summary",
                    &[
                        ("count", &snap.personal_history_count.to_string()),
                        ("max", &cfg.max_history_snapshots.to_string()),
                    ],
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "cloud-sync-open-history",
                        view.t("cloud_sync.action.open_history").into_owned(),
                        comp,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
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
                        view.t("cloud_sync.action.create_checkpoint").into_owned(),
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

    root.child(Divider::horizontal(comp))
        .child(enc_section)
        .child(Divider::horizontal(comp))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(SectionHeader::new(
                    view.t("cloud_sync.section.provider").into_owned(),
                    comp,
                ))
                .child(provider_selector)
                .child(provider_fields),
        )
        .child(Divider::horizontal(comp))
        .child(scopes_section)
        .child(Divider::horizontal(comp))
        .child(vault_section)
        .child(Divider::horizontal(comp))
        .child(history_section)
        .child(Divider::horizontal(comp))
        .child(team_section)
        .into_any_element()
}

fn render_provider_fields(
    cfg: &CloudSyncConfig,
    inputs: &CloudSyncInputs,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    match cfg.provider {
        ProviderKind::GitHubGist => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(render_secret_field(
                &view.t("cloud_sync.field.github_pat"),
                CloudSyncInputFocus::GithubPat,
                &view.t("cloud_sync.placeholder.github_pat"),
                inputs,
                view,
                theme,
                motion,
                sink,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                        &view.t("cloud_sync.field.gist_id"),
                        CloudSyncInputFocus::GistId,
                        &view.t("cloud_sync.placeholder.gist_id"),
                        inputs,
                        theme,
                        motion,
                        sink,
                    )))
                    .child(div().w(px(176.0)).flex_shrink_0().child(render_text_field(
                        &view.t("cloud_sync.field.gist_filename"),
                        CloudSyncInputFocus::GistFilename,
                        "pawsh-sync-v1.json",
                        inputs,
                        theme,
                        motion,
                        sink,
                    ))),
            )
            .into_any_element(),

        ProviderKind::WebDav => {
            let auth_items = vec![
                SegmentedItem::new(view.t("cloud_sync.auth.basic").into_owned()),
                SegmentedItem::new(view.t("cloud_sync.auth.bearer").into_owned()),
            ];
            let auth_idx = usize::from(cfg.webdav_auth_mode == WebDavAuthMode::Bearer);
            let s_auth = Rc::clone(sink);
            let s_http = Rc::clone(sink);
            let auth_seg = SegmentedControl::new("cloud-sync-dav-auth", auth_items, auth_idx, comp)
                .size(ControlSize::Xs)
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
                .gap(px(8.0))
                .child(render_text_field(
                    &view.t("cloud_sync.field.webdav_url"),
                    CloudSyncInputFocus::WebDavUrl,
                    &view.t("cloud_sync.placeholder.webdav_url"),
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(render_text_field(
                    &view.t("cloud_sync.field.webdav_path"),
                    CloudSyncInputFocus::WebDavPath,
                    "pawsh-sync-v1.json",
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_muted)
                                .child(view.t("cloud_sync.field.webdav_auth").into_owned()),
                        )
                        .child(auth_seg),
                );

            if cfg.webdav_auth_mode == WebDavAuthMode::Basic {
                col = col.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                            &view.t("cloud_sync.field.webdav_username"),
                            CloudSyncInputFocus::WebDavUsername,
                            "user@example.com",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(px(0.0)).child(render_secret_field(
                            &view.t("cloud_sync.field.webdav_password"),
                            CloudSyncInputFocus::WebDavPassword,
                            "••••••••",
                            inputs,
                            view,
                            theme,
                            motion,
                            sink,
                        ))),
                );
            } else {
                col = col.child(render_secret_field(
                    &view.t("cloud_sync.field.webdav_token"),
                    CloudSyncInputFocus::WebDavPassword,
                    "Bearer token",
                    inputs,
                    view,
                    theme,
                    motion,
                    sink,
                ));
            }

            col.child(
                ToggleRow::new(
                    "cloud-sync-dav-http",
                    view.t("cloud_sync.toggle.allow_http").into_owned(),
                    cfg.webdav_allow_insecure_http,
                    comp,
                )
                .subtitle(view.t("cloud_sync.toggle.allow_http_desc").into_owned())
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
            )
            .into_any_element()
        }

        ProviderKind::S3 => {
            let s_path = Rc::clone(sink);
            let s_http = Rc::clone(sink);
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(render_text_field(
                    &view.t("cloud_sync.field.s3_endpoint"),
                    CloudSyncInputFocus::S3Endpoint,
                    &view.t("cloud_sync.placeholder.s3_endpoint"),
                    inputs,
                    theme,
                    motion,
                    sink,
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(div().w(px(120.0)).flex_shrink_0().child(render_text_field(
                            &view.t("cloud_sync.field.s3_region"),
                            CloudSyncInputFocus::S3Region,
                            "auto",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                            &view.t("cloud_sync.field.s3_bucket"),
                            CloudSyncInputFocus::S3Bucket,
                            "pawsh-sync",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                            &view.t("cloud_sync.field.s3_object_key"),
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
                        .flex()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                            &view.t("cloud_sync.field.s3_access_key"),
                            CloudSyncInputFocus::S3AccessKeyId,
                            "AKIA…",
                            inputs,
                            theme,
                            motion,
                            sink,
                        )))
                        .child(div().flex_1().min_w(px(0.0)).child(render_secret_field(
                            &view.t("cloud_sync.field.s3_secret_key"),
                            CloudSyncInputFocus::S3SecretKey,
                            "••••••••",
                            inputs,
                            view,
                            theme,
                            motion,
                            sink,
                        ))),
                )
                .child(
                    ToggleRow::new(
                        "cloud-sync-s3-path-style",
                        view.t("cloud_sync.toggle.s3_path_style").into_owned(),
                        cfg.s3_force_path_style,
                        comp,
                    )
                    .subtitle(view.t("cloud_sync.toggle.s3_path_style_desc").into_owned())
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
                        view.t("cloud_sync.toggle.allow_http").into_owned(),
                        cfg.s3_allow_insecure_http,
                        comp,
                    )
                    .subtitle(view.t("cloud_sync.toggle.allow_http_desc").into_owned())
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
                )
                .into_any_element()
        }

        ProviderKind::LocalFolder => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(render_text_field(
                &view.t("cloud_sync.field.folder_path"),
                CloudSyncInputFocus::FolderPath,
                &view.t("cloud_sync.placeholder.folder_path"),
                inputs,
                theme,
                motion,
                sink,
            ))
            .child(render_text_field(
                &view.t("cloud_sync.field.folder_filename"),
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

#[allow(clippy::too_many_arguments)]
fn render_text_field(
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
    let (anchor, cursor) = (field.selection_anchor(), field.cursor());
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w_0()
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
                ("cloud-sync-field", focus.idx()),
                field.text().to_string(),
                ct,
            )
            .selection(anchor, cursor)
            .placeholder(placeholder.to_string())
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

#[allow(clippy::too_many_arguments)]
fn render_secret_field(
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
    let (anchor, cursor) = (field.selection_anchor(), field.cursor());
    let f_sink = Rc::clone(sink);
    let s_sink = Rc::clone(sink);
    let r_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w_0()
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
                ("cloud-sync-secret", focus.idx()),
                field.text().to_string(),
                visible,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .selection(anchor, cursor)
            .placeholder(placeholder.to_string())
            .focused(is_focused)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.t("cloud_sync.tooltip.show_secret").into_owned(),
                view.t("cloud_sync.tooltip.hide_secret").into_owned(),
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
