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
use crate::plugin::{SshConfigSyncSettings, SshConfigSyncStatus, SshCredentialSettings};
use crate::state::SshUiMessage;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{DiscoveredAgent, ReconnectPolicy, VaultStatus};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SECTION, ICON_SM, IconName, WhenExt, WorkspaceRenderView,
    render_icon,
};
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

/// Renders the `SSH` Preferences tab with OS credential vault status, SSH agents, two-way
/// `~/.ssh/config` sync controls, and reconnect policy.
#[allow(clippy::too_many_arguments)]
pub fn render_ssh_settings_tab(
    settings: SshCredentialSettings,
    vault_status: &VaultStatus,
    discovered_agents: &[DiscoveredAgent],
    reconnect: &ReconnectPolicy,
    sync_settings: &SshConfigSyncSettings,
    sync_status: &SshConfigSyncStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let glass = GlassTokens::from_theme(theme);
    let motion = view.effective_motion();
    let refresh_sink = Rc::clone(sink);
    let agents_refresh_sink = Rc::clone(sink);

    let (badge_text, badge_tone) = if !vault_status.available {
        (view.t("ssh.settings.badge_unavailable"), Tone::Danger)
    } else if vault_status.user_verification_available {
        (view.t("ssh.settings.badge_active"), Tone::Success)
    } else {
        (view.t("ssh.settings.badge_dpapi_only"), Tone::Warning)
    };

    let status_card = Card::new(ct).padding(12.0).motion(motion).child(
        div()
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
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w(px(0.0))
                            .flex_1()
                            .child(
                                render_icon(IconName::Lock, ICON_SECTION, theme.accent)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.0))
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
                            .child(Badge::new(badge_text.into_owned(), ct).tone(badge_tone))
                            .child(
                                IconButton::new("ssh-vault-refresh", IconName::RefreshCw, ct)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(24.0)
                                    .icon_size(ICON_SM)
                                    .tooltip(view.t("ssh.tooltip.refresh_vault").into_owned())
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
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(vault_status.detail.clone()),
            ),
    );

    #[cfg(target_os = "windows")]
    let (verify_title, verify_desc) = (
        view.t("ssh.settings.verify_windows_title"),
        view.t("ssh.settings.verify_windows_desc"),
    );
    #[cfg(not(target_os = "windows"))]
    let (verify_title, verify_desc) = (
        view.t("ssh.settings.verify_other_title"),
        view.t("ssh.settings.verify_other_desc"),
    );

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
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .truncate()
                            .child(view.t("ssh.settings.agents_heading").into_owned()),
                    ),
            )
            .child(
                IconButton::new("ssh-agents-refresh", IconName::RefreshCw, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(24.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.t("ssh.tooltip.refresh_agents").into_owned())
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
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("ssh.settings.agents_empty").into_owned()),
        );
    } else {
        for (idx, agent) in discovered_agents.iter().enumerate() {
            let (st_label, st_tone) = if agent.available {
                (view.t("ssh.settings.badge_available"), Tone::Success)
            } else {
                (view.t("ssh.settings.badge_unavailable"), Tone::Neutral)
            };
            agents_body = agents_body.child(
                div()
                    .id(("ssh-agent-item", idx))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(ct.radius_sm))
                    .bg(glass.control_bg)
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
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(agent.display_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .font_family(platform_mono_font())
                                            .text_size(px(10.5))
                                            .text_color(theme.text_muted)
                                            .truncate()
                                            .child(agent.endpoint.display_path()),
                                    ),
                            ),
                    )
                    .child(Badge::new(st_label.into_owned(), ct).tone(st_tone)),
            );
        }
    }

    agents_body = agents_body.child(
        div()
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .child(view.t("ssh.settings.agents_hint").into_owned()),
    );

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
        SegmentedItem::new(view.t("ssh.settings.reconnect_unlimited").into_owned()),
    ];
    let attempts_sink = Rc::clone(sink);
    let attempt_segmented = SegmentedControl::new(
        "ssh-reconn-attempts-seg",
        attempt_items,
        active_attempt_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .full_width(false)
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

    let attempts_row = Card::new(ct).padding(12.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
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
                    .when(!reconnect.enabled, |d| d.opacity(0.55))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(view.t("ssh.settings.reconnect_attempts_title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(view.t("ssh.settings.reconnect_attempts_desc").into_owned()),
                    ),
            )
            .child(attempt_segmented),
    );

    let sync_path_str = sync_status
        .config_path
        .as_deref()
        .map_or_else(|| "~/.ssh/config".to_string(), |p| p.display().to_string());
    let (sync_badge_text, sync_badge_tone) = if !sync_settings.enabled {
        (view.t("ssh.settings.sync_status_disabled"), Tone::Neutral)
    } else if sync_status.last_error.is_some() {
        (view.t("ssh.settings.sync_status_error"), Tone::Danger)
    } else {
        (view.t("ssh.settings.badge_active"), Tone::Success)
    };
    let files_str = sync_status.watched_file_count.to_string();
    let synced_str = sync_status.synced_saved_count.to_string();
    let imported_str = sync_status.imported_only_count.to_string();
    let sync_counts = view.t_args(
        "ssh.settings.sync_counts",
        &[
            ("files", &files_str),
            ("synced", &synced_str),
            ("imported", &imported_str),
        ],
    );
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
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(sync_path_str),
                        ),
                )
                .child(Badge::new(sync_badge_text.into_owned(), ct).tone(sync_badge_tone)),
        )
        .child(
            div()
                .text_size(px(11.0))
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
                Button::new(
                    "ssh-sync-now-btn",
                    view.t("ssh.settings.sync_now").into_owned(),
                    ct,
                )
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
                    view.t("ssh.settings.sync_push_all").into_owned(),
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

    let security_note = Banner::new(
        "ssh-settings-security-note",
        view.t("ssh.settings.security_note").into_owned(),
        ct,
    )
    .tone(Tone::Neutral)
    .motion(motion);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(
            view.t("ssh.settings.sec_vault").into_owned(),
            ct,
        ))
        .child(status_card)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("ssh.settings.sec_policy").into_owned(),
            ct,
        ))
        .child(
            ToggleRow::new(
                "ssh-pref-use-system-store",
                view.t("ssh.settings.use_system_store_title").into_owned(),
                settings.use_system_store,
                ct,
            )
            .subtitle(view.t("ssh.settings.use_system_store_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetUseSystemCredentialStore(!settings.use_system_store),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-save-by-default",
                view.t("ssh.settings.save_by_default_title").into_owned(),
                settings.save_by_default,
                ct,
            )
            .subtitle(view.t("ssh.settings.save_by_default_desc").into_owned())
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
                verify_title.into_owned(),
                settings.require_os_verification,
                ct,
            )
            .subtitle(verify_desc.into_owned())
            .disabled(!settings.use_system_store)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetRequireOsVerification(!settings.require_os_verification),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("ssh.settings.sec_sync").into_owned(),
            ct,
        ))
        .child(sync_card)
        .child(
            ToggleRow::new(
                "ssh-pref-sync-enabled",
                view.t("ssh.settings.sync_enable_title").into_owned(),
                sync_settings.enabled,
                ct,
            )
            .subtitle(view.t("ssh.settings.sync_enable_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncEnabled(!sync_settings.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-sync-watch",
                view.t("ssh.settings.sync_watch_title").into_owned(),
                sync_settings.auto_watch,
                ct,
            )
            .subtitle(view.t("ssh.settings.sync_watch_desc").into_owned())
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
                view.t("ssh.settings.sync_new_hosts_title").into_owned(),
                sync_settings.sync_new_hosts,
                ct,
            )
            .subtitle(view.t("ssh.settings.sync_new_hosts_desc").into_owned())
            .disabled(!sync_settings.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncNewHosts(!sync_settings.sync_new_hosts),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("ssh.settings.sec_agents").into_owned(),
            ct,
        ))
        .child(agents_card)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("ssh.settings.sec_reconnect").into_owned(),
            ct,
        ))
        .child(
            ToggleRow::new(
                "ssh-pref-reconnect-enabled",
                view.t("ssh.settings.reconnect_enable_title").into_owned(),
                reconnect.enabled,
                ct,
            )
            .subtitle(view.t("ssh.settings.reconnect_enable_desc").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetReconnectEnabled(!reconnect.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "ssh-pref-reconnect-wake",
                view.t("ssh.settings.reconnect_wake_title").into_owned(),
                reconnect.reconnect_on_wake,
                ct,
            )
            .subtitle(view.t("ssh.settings.reconnect_wake_desc").into_owned())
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
                view.t("ssh.settings.reconnect_net_title").into_owned(),
                reconnect.reconnect_on_network_change,
                ct,
            )
            .subtitle(view.t("ssh.settings.reconnect_net_desc").into_owned())
            .disabled(!reconnect.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                SshUiMessage::SetReconnectOnNetworkChange(!reconnect.reconnect_on_network_change),
            )),
        )
        .child(attempts_row)
        .child(Divider::horizontal(ct))
        .child(security_note)
        .into_any_element()
}
