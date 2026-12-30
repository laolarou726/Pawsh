//! `SSH` Preferences tab contributed by `pawsh.ssh`.
//!
//! Displays:
//! 1. Active OS credential manager status (`Apple Keychain`, `Windows Hello & Credential
//!    Manager`, `Windows Credential Manager`, or `Secret Service`) & policy toggles.
//! 2. Live discovered SSH agents (Windows OpenSSH named pipe, 1Password, PuTTY Pageant,
//!    Unix `$SSH_AUTH_SOCK`) and FIDO2/YubiKey hardware key readiness.
//! 3. Two-way `~/.ssh/config` sync controls.
//! 4. Seamless reconnect policy controls (enable, wake probe, network change, max attempts).

use crate::PLUGIN_ID;
use crate::i18n::SshKey;
use crate::latency::{LATENCY_INTERVAL_PRESETS, SshLatencySettings};
use crate::plugin::{SshConfigSyncSettings, SshConfigSyncStatus, SshCredentialSettings};
use crate::state::SshUiMessage;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div,
};
use pawsh_plugin_api::{HostAction, SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ssh::{DiscoveredAgent, ReconnectPolicy, VaultStatus};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, GroupRowPosition, IconButton,
    SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, StatusDot,
    ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, ICON_SECTION, ICON_SM, IconName, WorkspaceRenderView, render_icon};
use std::rc::Rc;

/// Sub-section slug for SSH Credentials & Discovered Agents.
pub const SUB_SSH_CREDENTIALS: &str = "credentials";
/// Sub-section slug for `~/.ssh/config` Two-Way Sync.
pub const SUB_SSH_CONFIG_SYNC: &str = "config_sync";
/// Sub-section slug for Auto-Reconnect & Live Latency.
pub const SUB_SSH_CONNECTION: &str = "connection";

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: SshUiMessage,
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

fn vault_status_badge(
    vault_status: &VaultStatus,
    view: &WorkspaceRenderView<'_>,
) -> (gpui_kit::SharedString, Tone, SettingsBadgeTone) {
    if !vault_status.available {
        (
            view.msg(SshKey::SettingsBadgeUnavailable),
            Tone::Danger,
            SettingsBadgeTone::Danger,
        )
    } else if vault_status.user_verification_available {
        (
            view.msg(SshKey::SettingsBadgeActive),
            Tone::Success,
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.msg(SshKey::SettingsBadgeDpapiOnly),
            Tone::Warning,
            SettingsBadgeTone::Warning,
        )
    }
}

fn sync_status_badge(
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
) -> (gpui_kit::SharedString, Tone, SettingsBadgeTone) {
    if !sync_settings.enabled {
        (
            view.msg(SshKey::SettingsSyncStatusDisabled),
            Tone::Neutral,
            SettingsBadgeTone::Neutral,
        )
    } else if sync_status.last_error.is_some() {
        (
            view.msg(SshKey::SettingsSyncStatusError),
            Tone::Danger,
            SettingsBadgeTone::Danger,
        )
    } else {
        (
            view.msg(SshKey::SettingsBadgeActive),
            Tone::Success,
            SettingsBadgeTone::Success,
        )
    }
}

fn connection_summary_label(
    reconnect: &ReconnectPolicy,
    latency: SshLatencySettings,
    view: &WorkspaceRenderView<'_>,
) -> String {
    let reconn = view.msg(if reconnect.enabled {
        SshKey::SettingsOverviewReconnectOn
    } else {
        SshKey::SettingsOverviewReconnectOff
    });
    let lat = if latency.enabled {
        view.fmt(SshKey::settings_overview_latency_on(latency.interval_secs))
    } else {
        view.msg(SshKey::SettingsOverviewLatencyOff)
    };
    format!("{reconn} · {lat}")
}

/// Builds the macOS-style secondary sub-menu descriptors for `Preferences -> SSH`.
pub fn build_ssh_sub_sections(
    vault_status: &VaultStatus,
    discovered_agents: &[DiscoveredAgent],
    reconnect: &ReconnectPolicy,
    latency: SshLatencySettings,
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let available_agents = discovered_agents.iter().filter(|a| a.available).count();
    let (vault_label, _, vault_tone) = vault_status_badge(vault_status, view);
    let cred_badge = format!(
        "{vault_label} · {}",
        view.fmt(SshKey::settings_agents_count(available_agents))
    );

    let (sync_label, _, sync_tone) = sync_status_badge(sync_settings, sync_status, view);
    let total_sync_hosts = sync_status.synced_saved_count + sync_status.imported_only_count;
    let sync_badge = if total_sync_hosts > 0 {
        format!(
            "{sync_label} · {}",
            view.fmt(SshKey::settings_hosts_count(total_sync_hosts))
        )
    } else {
        sync_label.to_string()
    };

    let conn_badge = connection_summary_label(reconnect, latency, view);
    let conn_tone = if reconnect.enabled || latency.enabled {
        SettingsBadgeTone::Accent
    } else {
        SettingsBadgeTone::Neutral
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_SSH_CREDENTIALS,
            SshKey::SubCredentialsTitle.key(),
            SshKey::SubCredentialsDesc.key(),
        )
        .with_icon_path(IconName::Key.asset_path())
        .with_badge(cred_badge, vault_tone)
        .with_keywords([
            SshKey::SettingsSecVault.key(),
            SshKey::SettingsSecPolicy.key(),
            SshKey::SettingsSecAgents.key(),
            SshKey::SettingsUseSystemStoreTitle.key(),
            "keychain",
            "ssh-agent",
            "1password",
            "yubikey",
            "fido2",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SSH_CONFIG_SYNC,
            SshKey::SubConfigSyncTitle.key(),
            SshKey::SubConfigSyncDesc.key(),
        )
        .with_icon_path(IconName::FolderSync.asset_path())
        .with_badge(sync_badge, sync_tone)
        .with_keywords([
            SshKey::SettingsSecSync.key(),
            SshKey::SettingsSyncEnableTitle.key(),
            SshKey::SettingsSyncWatchTitle.key(),
            SshKey::SettingsSyncNow.key(),
            "~/.ssh/config",
            "openssh",
            "sync",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SSH_CONNECTION,
            SshKey::SubConnectionTitle.key(),
            SshKey::SubConnectionDesc.key(),
        )
        .with_icon_path(IconName::Wifi.asset_path())
        .with_badge(conn_badge, conn_tone)
        .with_keywords([
            SshKey::SettingsSecReconnect.key(),
            SshKey::SettingsSecLatency.key(),
            SshKey::SettingsReconnectEnableTitle.key(),
            SshKey::SettingsLatencyEnableTitle.key(),
            "reconnect",
            "latency",
            "ping",
            "rtt",
        ]),
    ]
}

/// Renders the compact Level-1 overview summary card shown above SSH sub-menu rows.
#[allow(
    clippy::too_many_arguments,
    reason = "SSH overview header summarizes vault, agents, reconnect, latency, and config sync state"
)]
pub fn render_ssh_overview_header(
    vault_status: &VaultStatus,
    discovered_agents: &[DiscoveredAgent],
    reconnect: &ReconnectPolicy,
    latency: SshLatencySettings,
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);

    let (vault_label, vault_tone, _) = vault_status_badge(vault_status, view);
    let available_agents = discovered_agents.iter().filter(|a| a.available).count();
    let (sync_label, sync_tone, _) = sync_status_badge(sync_settings, sync_status, view);
    let total_sync_hosts = sync_status.synced_saved_count + sync_status.imported_only_count;
    let sync_pill_text = if total_sync_hosts > 0 {
        format!(
            "~/.ssh/config: {sync_label} · {}",
            view.fmt(SshKey::settings_hosts_count(total_sync_hosts))
        )
    } else {
        format!("~/.ssh/config: {sync_label}")
    };

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(8.0))
                                .min_w(ui_rem(0.0))
                                .flex_1()
                                .child(
                                    render_icon(IconName::Lock, ICON_SECTION, theme.accent)
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(ui_rem(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .truncate()
                                        .child(vault_status.display_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    Badge::new(vault_label, ct)
                                        .tone(vault_tone)
                                        .size(ControlSize::Xs),
                                )
                                .child(
                                    IconButton::new(
                                        "ssh-overview-vault-refresh",
                                        IconName::RefreshCw,
                                        ct,
                                    )
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(24.0)
                                    .icon_size(ICON_SM)
                                    .tooltip(view.msg(SshKey::TooltipRefreshVault))
                                    .motion(motion)
                                    .on_click(
                                        move |window, cx| {
                                            refresh_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    SshUiMessage::RefreshVaultStatus,
                                                ),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            Badge::new(
                                view.fmt(SshKey::settings_agents_count(available_agents)),
                                ct,
                            )
                            .tone(if available_agents > 0 {
                                Tone::Success
                            } else {
                                Tone::Neutral
                            })
                            .size(ControlSize::Xs),
                        )
                        .child(
                            Badge::new(sync_pill_text, ct)
                                .tone(sync_tone)
                                .size(ControlSize::Xs),
                        )
                        .child(
                            Badge::new(connection_summary_label(reconnect, latency, view), ct)
                                .tone(if reconnect.enabled || latency.enabled {
                                    Tone::Accent
                                } else {
                                    Tone::Neutral
                                })
                                .size(ControlSize::Xs),
                        ),
                ),
        )
        .into_any_element()
}

/// Renders a drilled-in sub-section for `Preferences -> SSH` in Sub-Menu mode.
#[allow(
    clippy::too_many_arguments,
    reason = "SSH sub-section renderer threads credential, vault, agents, reconnect, latency, and sync state"
)]
pub fn render_ssh_settings_sub_section(
    sub_section_id: &str,
    settings: SshCredentialSettings,
    vault_status: &VaultStatus,
    discovered_agents: &[DiscoveredAgent],
    reconnect: &ReconnectPolicy,
    latency: SshLatencySettings,
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    match sub_section_id {
        SUB_SSH_CREDENTIALS => div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(14.0))
            .child(section(
                SectionHeader::new(view.msg(SshKey::SettingsSecVault), ct),
                render_vault_status_card(vault_status, view, sink).into_any_element(),
            ))
            .child(section(
                SectionHeader::new(view.msg(SshKey::SettingsSecPolicy), ct),
                render_credential_policy_group(settings, view, sink).into_any_element(),
            ))
            .child(section(
                SectionHeader::new(view.msg(SshKey::SettingsSecAgents), ct),
                render_agents_card(discovered_agents, view, sink).into_any_element(),
            ))
            .into_any_element(),
        SUB_SSH_CONFIG_SYNC => section(
            SectionHeader::new(view.msg(SshKey::SettingsSecSync), ct),
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(render_sync_status_card(
                    sync_settings,
                    sync_status,
                    view,
                    sink,
                ))
                .child(render_sync_settings_group(sync_settings, view, sink))
                .into_any_element(),
        )
        .into_any_element(),
        SUB_SSH_CONNECTION => div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(14.0))
            .child(section(
                SectionHeader::new(view.msg(SshKey::SettingsSecReconnect), ct),
                render_reconnect_settings_group(reconnect, view, sink).into_any_element(),
            ))
            .child(section(
                SectionHeader::new(view.msg(SshKey::SettingsSecLatency), ct),
                render_latency_settings_group(latency, view, motion, sink).into_any_element(),
            ))
            .into_any_element(),
        _ => render_ssh_settings_tab(
            settings,
            vault_status,
            discovered_agents,
            reconnect,
            latency,
            sync_settings,
            sync_status,
            view,
            sink,
        ),
    }
}

/// Renders the `SSH` Preferences tab with OS credential vault status, SSH agents, two-way
/// `~/.ssh/config` sync controls, and reconnect policy (Flat mode).
#[allow(
    clippy::too_many_arguments,
    reason = "SSH settings tab renderer takes credential settings, vault status, agents, reconnect policy, sync settings/status, view, and sink"
)]
pub fn render_ssh_settings_tab(
    settings: SshCredentialSettings,
    vault_status: &VaultStatus,
    discovered_agents: &[DiscoveredAgent],
    reconnect: &ReconnectPolicy,
    latency: SshLatencySettings,
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecVault), ct),
            render_vault_status_card(vault_status, view, sink).into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecPolicy), ct),
            render_credential_policy_group(settings, view, sink).into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecSync), ct),
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(render_sync_status_card(
                    sync_settings,
                    sync_status,
                    view,
                    sink,
                ))
                .child(render_sync_settings_group(sync_settings, view, sink))
                .into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecAgents), ct),
            render_agents_card(discovered_agents, view, sink).into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecReconnect), ct),
            render_reconnect_settings_group(reconnect, view, sink).into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(SshKey::SettingsSecLatency), ct),
            render_latency_settings_group(latency, view, motion, sink).into_any_element(),
        ))
        .into_any_element()
}

fn render_vault_status_card(
    vault_status: &VaultStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Card {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);
    let (badge_text, badge_tone, _) = vault_status_badge(vault_status, view);

    let mut status_card_body = div().w_full().flex().flex_col().gap(ui_rem(8.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .min_w(ui_rem(0.0))
                    .flex_1()
                    .child(render_icon(IconName::Lock, ICON_SECTION, theme.accent).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ui_rem(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .truncate()
                            .child(vault_status.display_name.clone()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(Badge::new(badge_text, ct).tone(badge_tone))
                    .child(
                        IconButton::new("ssh-vault-refresh", IconName::RefreshCw, ct)
                            .variant(ButtonVariant::Ghost)
                            .box_size(24.0)
                            .icon_size(ICON_SM)
                            .tooltip(view.msg(SshKey::TooltipRefreshVault))
                            .motion(motion)
                            .on_click(move |window, cx| {
                                refresh_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::RefreshVaultStatus,
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                    ),
            ),
    );
    if !vault_status.available {
        status_card_body = status_card_body.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(vault_status.detail.clone()),
        );
    }
    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(status_card_body)
}

fn render_agents_card(
    discovered_agents: &[DiscoveredAgent],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Card {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let agents_refresh_sink = Rc::clone(sink);

    let mut agents_body = div().w_full().flex().flex_col().gap(ui_rem(8.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(7.0))
                    .child(render_icon(IconName::Key, ICON_SECTION, theme.accent).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .truncate()
                            .child(view.msg(SshKey::SettingsAgentsHeading)),
                    ),
            )
            .child(
                IconButton::new("ssh-agents-refresh", IconName::RefreshCw, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(24.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.msg(SshKey::TooltipRefreshAgents))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        agents_refresh_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::RefreshDiscoveredAgents,
                            ),
                            window,
                            cx,
                        );
                    }),
            ),
    );

    if discovered_agents.is_empty() {
        agents_body = agents_body.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(SshKey::SettingsAgentsEmpty)),
        );
    } else {
        for (idx, agent) in discovered_agents.iter().enumerate() {
            let (st_label, st_tone) = if agent.available {
                (view.msg(SshKey::SettingsBadgeAvailable), Tone::Success)
            } else {
                (view.msg(SshKey::SettingsBadgeUnavailable), Tone::Neutral)
            };
            agents_body = agents_body.child(
                div()
                    .id(("ssh-agent-item", idx))
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(ct.border_subtle)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(StatusDot::from_tone(st_tone, ct).size(6.5))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(ui_rem(1.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(ui_rem(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(agent.display_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .font_family(platform_mono_font())
                                            .text_size(ui_rem(10.5))
                                            .text_color(theme.text_muted)
                                            .truncate()
                                            .child(agent.endpoint.display_path()),
                                    ),
                            ),
                    )
                    .child(Badge::new(st_label, ct).tone(st_tone)),
            );
        }
    }

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(agents_body)
}

fn render_credential_policy_group(
    settings: SshCredentialSettings,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    #[cfg(target_os = "windows")]
    let verify_title = view.msg(SshKey::SettingsVerifyWindowsTitle);
    #[cfg(not(target_os = "windows"))]
    let verify_title = view.msg(SshKey::SettingsVerifyOtherTitle);

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "ssh-pref-use-system-store",
                view.msg(SshKey::SettingsUseSystemStoreTitle),
                settings.use_system_store,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetUseSystemCredentialStore(!settings.use_system_store),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-save-by-default",
                view.msg(SshKey::SettingsSaveByDefaultTitle),
                settings.save_by_default,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!settings.use_system_store)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSaveCredentialsByDefault(!settings.save_by_default),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-require-os-verification",
                verify_title,
                settings.require_os_verification,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .indent(true)
            .disabled(!settings.use_system_store)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetRequireOsVerification(!settings.require_os_verification),
            )),
        )
}

fn render_sync_status_card(
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Card {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let sync_path_str = sync_status
        .config_path
        .as_deref()
        .map_or_else(|| "~/.ssh/config".to_string(), |p| p.display().to_string());
    let (sync_badge_text, sync_badge_tone, _) = sync_status_badge(sync_settings, sync_status, view);
    let sync_counts = view.fmt(SshKey::sync_counts(
        sync_status.watched_file_count,
        sync_status.synced_saved_count,
        sync_status.imported_only_count,
    ));
    let sync_now_sink = Rc::clone(sink);
    let push_all_sink = Rc::clone(sink);

    let mut sync_body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(
                            render_icon(IconName::Server, ICON_SECTION, theme.accent)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(sync_path_str),
                        ),
                )
                .child(Badge::new(sync_badge_text, ct).tone(sync_badge_tone)),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(sync_counts),
        );
    if let Some(ref err) = sync_status.last_error {
        sync_body = sync_body.child(
            Banner::new("ssh-sync-error-banner", err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }
    sync_body = sync_body.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(8.0))
            .child(
                Button::new("ssh-sync-now-btn", view.msg(SshKey::SettingsSyncNow), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        sync_now_sink(
                            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SyncSshConfigNow),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new(
                    "ssh-sync-push-all-btn",
                    view.msg(SshKey::SettingsSyncPushAll),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .disabled(!sync_settings.enabled)
                .motion(motion)
                .on_click(move |window, cx| {
                    push_all_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::PushAllSavedToSshConfig,
                        ),
                        window,
                        cx,
                    );
                }),
            ),
    );
    Card::new(ct).padding(12.0).motion(motion).child(sync_body)
}

fn render_sync_settings_group(
    sync_settings: &SshConfigSyncSettings,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "ssh-pref-sync-enabled",
                view.msg(SshKey::SettingsSyncEnableTitle),
                sync_settings.enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncEnabled(!sync_settings.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-sync-watch",
                view.msg(SshKey::SettingsSyncWatchTitle),
                sync_settings.auto_watch,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!sync_settings.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigAutoWatch(!sync_settings.auto_watch),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-sync-new-hosts",
                view.msg(SshKey::SettingsSyncNewHostsTitle),
                sync_settings.sync_new_hosts,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .indent(true)
            .disabled(!sync_settings.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncNewHosts(!sync_settings.sync_new_hosts),
            )),
        )
}

fn render_reconnect_settings_group(
    reconnect: &ReconnectPolicy,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let attempt_values: [u32; 4] = [5, 10, 20, 0];
    let active_attempt_idx = attempt_values
        .iter()
        .position(|&v| v == reconnect.max_attempts)
        .unwrap_or(1);
    let attempt_items = vec![
        SegmentedItem::new("5"),
        SegmentedItem::new("10"),
        SegmentedItem::new("20"),
        SegmentedItem::new(view.msg(SshKey::SettingsReconnectUnlimited)),
    ];
    let attempts_sink = Rc::clone(sink);
    let attempt_segmented = SegmentedControl::new(
        "ssh-reconn-attempts-seg",
        attempt_items,
        active_attempt_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .disabled(!reconnect.enabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&val) = attempt_values.get(idx) {
            attempts_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetReconnectMaxAttempts(val)),
                window,
                cx,
            );
        }
    });

    let attempts_row = SettingRow::new(
        "ssh-reconn-attempts-row",
        view.msg(SshKey::SettingsReconnectAttemptsTitle),
        ct,
    )
    .indent(true)
    .disabled(!reconnect.enabled)
    .control(attempt_segmented)
    .motion(motion);

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "ssh-pref-reconnect-enabled",
                view.msg(SshKey::SettingsReconnectEnableTitle),
                reconnect.enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetReconnectEnabled(!reconnect.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-reconnect-wake",
                view.msg(SshKey::SettingsReconnectWakeTitle),
                reconnect.reconnect_on_wake,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!reconnect.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetReconnectOnWake(!reconnect.reconnect_on_wake),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-reconnect-net",
                view.msg(SshKey::SettingsReconnectNetTitle),
                reconnect.reconnect_on_network_change,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!reconnect.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetReconnectOnNetworkChange(!reconnect.reconnect_on_network_change),
            )),
        )
        .child(attempts_row)
}

fn render_latency_settings_group(
    latency: SshLatencySettings,
    view: &WorkspaceRenderView<'_>,
    motion: pawsh_ui::motion::MotionPolicy,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let selected_idx = LATENCY_INTERVAL_PRESETS
        .iter()
        .position(|&s| s == latency.interval_secs)
        .unwrap_or(1);
    let interval_sink = Rc::clone(sink);
    let interval_row = SettingRow::new(
        "ssh-pref-latency-interval-row",
        view.msg(SshKey::SettingsLatencyIntervalTitle),
        ct,
    )
    .indent(true)
    .disabled(!latency.enabled)
    .motion(motion)
    .control(
        SegmentedControl::new(
            "ssh-pref-latency-interval",
            LATENCY_INTERVAL_PRESETS
                .iter()
                .map(|&s| SegmentedItem::new(format!("{s}s")))
                .collect(),
            selected_idx,
            ct,
        )
        .size(ControlSize::Xs)
        .compact()
        .disabled(!latency.enabled)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&secs) = LATENCY_INTERVAL_PRESETS.get(idx) {
                interval_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::SetLatencyIntervalSecs(secs),
                    ),
                    window,
                    cx,
                );
            }
        }),
    );

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "ssh-pref-latency-enabled",
                view.msg(SshKey::SettingsLatencyEnableTitle),
                latency.enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetLatencyEnabled(!latency.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-latency-show-in-tab-title",
                view.msg(SshKey::SettingsLatencyTabTitle),
                latency.show_in_tab_title,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .subtitle(view.msg(SshKey::SettingsLatencyTabDesc))
            .indent(true)
            .disabled(!latency.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetLatencyShowInTabTitle(!latency.show_in_tab_title),
            )),
        )
        .child(interval_row)
}
