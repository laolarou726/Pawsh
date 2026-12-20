//! `SSH` Preferences tab contributed by `pawsh.ssh`.
//!
//! Displays:
//! 1. Active OS credential manager status (`Apple Keychain`, `Windows Hello & Credential
//!    Manager`, `Windows Credential Manager`, or `Secret Service`) & policy toggles.
//! 2. Live discovered SSH agents (Windows OpenSSH named pipe, 1Password, PuTTY Pageant,
//!    Unix `$SSH_AUTH_SOCK`) and FIDO2/YubiKey hardware key readiness.
//! 3. Seamless reconnect policy controls (enable, wake probe, network change, max attempts).

use crate::PLUGIN_ID;
use crate::plugin::{SshConfigSyncSettings, SshConfigSyncStatus, SshCredentialSettings};
use crate::state::SshUiMessage;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{DiscoveredAgent, ReconnectPolicy, VaultStatus};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SECTION, ICON_SM, IconName, WorkspaceRenderView, render_icon,
    section_divider, section_header, toggle_row,
};
use std::rc::Rc;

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
    let glass = GlassTokens::from_theme(theme);
    let hover_bg = glass.control_hover_bg;
    let refresh_sink = Rc::clone(sink);
    let agents_refresh_sink = Rc::clone(sink);

    let (badge_text, badge_fg, badge_bg) = if !vault_status.available {
        (
            view.t("ssh.settings.badge_unavailable"),
            theme.danger,
            glass.danger_tint,
        )
    } else if vault_status.user_verification_available {
        (
            view.t("ssh.settings.badge_active"),
            theme.success,
            glass.control_active_bg,
        )
    } else {
        (
            view.t("ssh.settings.badge_dpapi_only"),
            theme.warning,
            glass.warning_tint,
        )
    };

    let status_card = div()
        .w_full()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .overflow_hidden()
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
                            render_icon(IconName::Lock, ICON_SECTION, theme.accent).flex_shrink_0(),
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
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(99.0))
                                .bg(badge_bg)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(badge_fg)
                                .whitespace_nowrap()
                                .child(badge_text.into_owned()),
                        )
                        .child(
                            div()
                                .id("ssh-vault-refresh")
                                .w(px(24.0))
                                .h(px(24.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(move |_ev, window, cx| {
                                    refresh_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SshUiMessage::RefreshVaultStatus,
                                        ),
                                        window,
                                        cx,
                                    );
                                })
                                .child(render_icon(IconName::RefreshCw, ICON_SM, theme.text_muted)),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(vault_status.detail.clone()),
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
    let mut agents_card = div()
        .w_full()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .overflow_hidden()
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
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .child(
                            render_icon(IconName::Key, ICON_SECTION, theme.accent).flex_shrink_0(),
                        )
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
                    div()
                        .id("ssh-agents-refresh")
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex_shrink_0()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_ev, window, cx| {
                            agents_refresh_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::RefreshDiscoveredAgents,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(IconName::RefreshCw, ICON_SM, theme.text_muted)),
                ),
        );

    if discovered_agents.is_empty() {
        agents_card = agents_card.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("ssh.settings.agents_empty").into_owned()),
        );
    } else {
        for (idx, agent) in discovered_agents.iter().enumerate() {
            let (st_label, st_fg, st_bg) = if agent.available {
                (
                    view.t("ssh.settings.badge_available"),
                    theme.success,
                    glass.control_active_bg,
                )
            } else {
                (
                    view.t("ssh.settings.badge_unavailable"),
                    theme.text_muted,
                    glass.pill_bg,
                )
            };
            agents_card = agents_card.child(
                div()
                    .id(("ssh-agent-item", idx))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(glass.control_bg)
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
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(agent.display_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme.text_muted)
                                    .truncate()
                                    .child(agent.endpoint.display_path()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(99.0))
                            .bg(st_bg)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(st_fg)
                            .whitespace_nowrap()
                            .child(st_label.into_owned()),
                    ),
            );
        }
    }

    agents_card = agents_card.child(
        div()
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .child(view.t("ssh.settings.agents_hint").into_owned()),
    );

    // Max reconnect attempts selector row
    let attempt_options: [(u32, String); 4] = [
        (5, "5".to_string()),
        (10, "10".to_string()),
        (20, "20".to_string()),
        (0, view.t("ssh.settings.reconnect_unlimited").into_owned()),
    ];
    let mut attempt_chips = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0));
    for (val, label) in attempt_options {
        let selected = reconnect.max_attempts == val;
        let act_sink = Rc::clone(sink);
        attempt_chips = attempt_chips.child(
            div()
                .id(("ssh-reconn-attempts", val as usize))
                .h(px(24.0))
                .px(px(8.0))
                .flex_shrink_0()
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if selected {
                    glass.control_active_bg
                } else {
                    rgba(0x00000000).into()
                })
                .border_1()
                .border_color(if selected {
                    theme.accent
                } else {
                    glass.subtle_border
                })
                .flex()
                .items_center()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if selected {
                    theme.text
                } else {
                    theme.text_muted
                })
                .hover(move |s| if selected { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetReconnectMaxAttempts(val),
                        ),
                        window,
                        cx,
                    );
                })
                .child(label),
        );
    }

    let attempts_row = div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .overflow_hidden()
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
        .child(attempt_chips);

    let sync_path_str = sync_status
        .config_path
        .as_deref()
        .map_or_else(|| "~/.ssh/config".to_string(), |p| p.display().to_string());
    let (sync_badge_text, sync_badge_fg, sync_badge_bg) = if !sync_settings.enabled {
        (
            view.t("ssh.settings.sync_status_disabled"),
            theme.text_muted,
            glass.pill_bg,
        )
    } else if sync_status.last_error.is_some() {
        (
            view.t("ssh.settings.sync_status_error"),
            theme.danger,
            glass.danger_tint,
        )
    } else {
        (
            view.t("ssh.settings.badge_active"),
            theme.success,
            glass.control_active_bg,
        )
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
    let mut sync_card = div()
        .w_full()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(glass.subtle_border)
        .overflow_hidden()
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
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(99.0))
                        .bg(sync_badge_bg)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(sync_badge_fg)
                        .whitespace_nowrap()
                        .child(sync_badge_text.into_owned()),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(sync_counts),
        );
    if let Some(ref err) = sync_status.last_error {
        sync_card = sync_card.child(
            div()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(glass.danger_tint)
                .text_size(px(11.0))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }
    sync_card = sync_card.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("ssh-sync-now-btn")
                    .flex_shrink_0()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .bg(glass.control_bg)
                    .border_1()
                    .border_color(glass.subtle_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(move |_ev, window, cx| {
                        sync_now_sink(
                            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SyncSshConfigNow),
                            window,
                            cx,
                        );
                    })
                    .child(
                        render_icon(IconName::RefreshCw, ICON_SM, theme.text_muted).flex_shrink_0(),
                    )
                    .child(view.t("ssh.settings.sync_now").into_owned()),
            )
            .child(
                div()
                    .id("ssh-sync-push-all-btn")
                    .flex_shrink_0()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .bg(glass.control_bg)
                    .border_1()
                    .border_color(glass.subtle_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(move |_ev, window, cx| {
                        push_all_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::PushAllSavedToSshConfig,
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(view.t("ssh.settings.sync_push_all").into_owned()),
            ),
    );

    let security_note = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(glass.control_bg)
        .border_1()
        .border_color(glass.divider)
        .text_size(px(11.5))
        .text_color(theme.text_muted)
        .child(view.t("ssh.settings.security_note").into_owned());

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(section_header(
            view.t("ssh.settings.sec_vault"),
            None,
            theme,
        ))
        .child(status_card)
        .child(section_divider(theme))
        .child(section_header(
            view.t("ssh.settings.sec_policy"),
            None,
            theme,
        ))
        .child(toggle_row(
            "ssh-pref-use-system-store",
            view.t("ssh.settings.use_system_store_title"),
            view.t("ssh.settings.use_system_store_desc"),
            settings.use_system_store,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetUseSystemCredentialStore(!settings.use_system_store),
            ),
        ))
        .child(toggle_row(
            "ssh-pref-save-by-default",
            view.t("ssh.settings.save_by_default_title"),
            view.t("ssh.settings.save_by_default_desc"),
            settings.save_by_default,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetSaveCredentialsByDefault(!settings.save_by_default),
            ),
        ))
        .child(toggle_row(
            "ssh-pref-require-os-verification",
            verify_title,
            verify_desc,
            settings.require_os_verification,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetRequireOsVerification(!settings.require_os_verification),
            ),
        ))
        .child(section_divider(theme))
        .child(section_header(view.t("ssh.settings.sec_sync"), None, theme))
        .child(sync_card)
        .child(toggle_row(
            "ssh-pref-sync-enabled",
            view.t("ssh.settings.sync_enable_title"),
            view.t("ssh.settings.sync_enable_desc"),
            sync_settings.enabled,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncEnabled(!sync_settings.enabled),
            ),
        ))
        .child(toggle_row(
            "ssh-pref-sync-watch",
            view.t("ssh.settings.sync_watch_title"),
            view.t("ssh.settings.sync_watch_desc"),
            sync_settings.auto_watch,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigAutoWatch(!sync_settings.auto_watch),
            ),
        ))
        .child(toggle_row(
            "ssh-pref-sync-new-hosts",
            view.t("ssh.settings.sync_new_hosts_title"),
            view.t("ssh.settings.sync_new_hosts_desc"),
            sync_settings.sync_new_hosts,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetSshConfigSyncNewHosts(!sync_settings.sync_new_hosts),
            ),
        ))
        .child(section_divider(theme))
        .child(section_header(
            view.t("ssh.settings.sec_agents"),
            None,
            theme,
        ))
        .child(agents_card)
        .child(section_divider(theme))
        .child(section_header(
            view.t("ssh.settings.sec_reconnect"),
            None,
            theme,
        ))
        .child(toggle_row(
            "ssh-pref-reconnect-enabled",
            view.t("ssh.settings.reconnect_enable_title"),
            view.t("ssh.settings.reconnect_enable_desc"),
            reconnect.enabled,
            theme,
            dispatch_msg(sink, SshUiMessage::SetReconnectEnabled(!reconnect.enabled)),
        ))
        .child(toggle_row(
            "ssh-pref-reconnect-wake",
            view.t("ssh.settings.reconnect_wake_title"),
            view.t("ssh.settings.reconnect_wake_desc"),
            reconnect.reconnect_on_wake,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetReconnectOnWake(!reconnect.reconnect_on_wake),
            ),
        ))
        .child(toggle_row(
            "ssh-pref-reconnect-net",
            view.t("ssh.settings.reconnect_net_title"),
            view.t("ssh.settings.reconnect_net_desc"),
            reconnect.reconnect_on_network_change,
            theme,
            dispatch_msg(
                sink,
                SshUiMessage::SetReconnectOnNetworkChange(!reconnect.reconnect_on_network_change),
            ),
        ))
        .child(attempts_row)
        .child(section_divider(theme))
        .child(security_note)
        .into_any_element()
}
