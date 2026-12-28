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
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{DiscoveredAgent, ReconnectPolicy, VaultStatus};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, ICON_SECTION, ICON_SM, IconName, WorkspaceRenderView, render_icon};
use std::rc::Rc;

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

/// Renders the `SSH` Preferences tab with OS credential vault status, SSH agents, two-way
/// `~/.ssh/config` sync controls, and reconnect policy.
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
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);
    let agents_refresh_sink = Rc::clone(sink);

    let (badge_text, badge_tone) = if !vault_status.available {
        (view.msg(SshKey::SettingsBadgeUnavailable), Tone::Danger)
    } else if vault_status.user_verification_available {
        (view.msg(SshKey::SettingsBadgeActive), Tone::Success)
    } else {
        (view.msg(SshKey::SettingsBadgeDpapiOnly), Tone::Warning)
    };

    let mut status_card_body = div().w_full().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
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
                    .gap(px(6.0))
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
    let status_card = Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(status_card_body);

    #[cfg(target_os = "windows")]
    let verify_title = view.msg(SshKey::SettingsVerifyWindowsTitle);
    #[cfg(not(target_os = "windows"))]
    let verify_title = view.msg(SshKey::SettingsVerifyOtherTitle);

    // Discovered SSH agents card (OpenSSH pipe, 1Password, Pageant, Unix SSH_AUTH_SOCK)
    let mut agents_body = div().w_full().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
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
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(ct.radius_sm))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(ct.border_subtle)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(StatusDot::from_tone(st_tone, ct).size(6.5))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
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

    let agents_card = Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(agents_body);

    // Max reconnect attempts selector row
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

    let sync_path_str = sync_status
        .config_path
        .as_deref()
        .map_or_else(|| "~/.ssh/config".to_string(), |p| p.display().to_string());
    let (sync_badge_text, sync_badge_tone) = if !sync_settings.enabled {
        (view.msg(SshKey::SettingsSyncStatusDisabled), Tone::Neutral)
    } else if sync_status.last_error.is_some() {
        (view.msg(SshKey::SettingsSyncStatusError), Tone::Danger)
    } else {
        (view.msg(SshKey::SettingsBadgeActive), Tone::Success)
    };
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
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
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
            .gap(px(8.0))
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
    let sync_card = Card::new(ct).padding(12.0).motion(motion).child(sync_body);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(view.msg(SshKey::SettingsSecVault), ct))
        .child(status_card)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(SshKey::SettingsSecPolicy), ct))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "ssh-pref-use-system-store",
                        view.msg(SshKey::SettingsUseSystemStoreTitle),
                        settings.use_system_store,
                        ct,
                    )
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
                    .indent(true)
                    .disabled(!settings.use_system_store)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        SshUiMessage::SetRequireOsVerification(!settings.require_os_verification),
                    )),
                ),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(SshKey::SettingsSecSync), ct))
        .child(sync_card)
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "ssh-pref-sync-enabled",
                        view.msg(SshKey::SettingsSyncEnableTitle),
                        sync_settings.enabled,
                        ct,
                    )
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
                    .indent(true)
                    .disabled(!sync_settings.enabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        SshUiMessage::SetSshConfigSyncNewHosts(!sync_settings.sync_new_hosts),
                    )),
                ),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(SshKey::SettingsSecAgents), ct))
        .child(agents_card)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.msg(SshKey::SettingsSecReconnect),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "ssh-pref-reconnect-enabled",
                        view.msg(SshKey::SettingsReconnectEnableTitle),
                        reconnect.enabled,
                        ct,
                    )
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
                    .indent(true)
                    .disabled(!reconnect.enabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        SshUiMessage::SetReconnectOnNetworkChange(
                            !reconnect.reconnect_on_network_change,
                        ),
                    )),
                )
                .child(attempts_row),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(SshKey::SettingsSecLatency), ct))
        .child(render_latency_settings_group(latency, view, motion, sink))
        .into_any_element()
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
