//! `Status Bar` Preferences tab (`status_bar`) configuring status-bar visibility and
//! connection technical information display across all connection types.

use crate::i18n::StatusBarKey;
use crate::{PLUGIN_ID, StatusBarConfig, StatusBarUiMessage, TAB_STATUS_BAR};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_plugin_api::{PluginActions, SettingsSearchItem};
use pawsh_ui::components::{GroupRowPosition, SectionHeader, SettingsGroup, ToggleRow};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch_msg(
    sink: &HostActionSink,
    msg: StatusBarUiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Builds Settings Search entries for the `Status Bar` Preferences tab.
pub fn build_settings_search_items() -> Vec<SettingsSearchItem> {
    vec![
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsVisibleTitle.key())
            .with_section(StatusBarKey::SettingsSecGeneral.key())
            .with_description(StatusBarKey::SettingsVisibleDesc.key())
            .with_keywords(["status bar", "bottom bar", "hide", "show"]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnEnabledTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_description(StatusBarKey::SettingsConnEnabledDesc.key())
            .with_keywords([
                "connection info",
                "technical info",
                "security",
                "encryption",
                "algorithm",
                "crypto",
                "ssh",
                "rdp",
                "vnc",
                "mosh",
                "telnet",
                "serial",
                "docker",
                "kubernetes",
                "status bar",
            ]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnKexTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_keywords([
                "kex",
                "key exchange",
                "handshake",
                "mlkem",
                "curve25519",
                "tls",
            ]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnCipherTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_keywords(["cipher", "encryption", "aes", "chacha20", "ocb3", "rc4"]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnMacTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_keywords(["mac", "integrity", "hmac", "aead", "sha256", "sha512"]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnHostKeyTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_keywords(["host key", "ed25519", "rsa", "ecdsa", "x509", "certificate"]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnCompactTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_description(StatusBarKey::SettingsConnCompactDesc.key())
            .with_keywords(["compact", "short", "abbreviate", "algorithm"]),
        SettingsSearchItem::new(TAB_STATUS_BAR, StatusBarKey::SettingsConnLocalTitle.key())
            .with_section(StatusBarKey::SettingsSecConnInfo.key())
            .with_description(StatusBarKey::SettingsConnLocalDesc.key())
            .with_keywords(["local", "pty", "shell", "zsh", "bash", "powershell"]),
    ]
}

/// Renders the `Status Bar` Preferences tab.
pub fn render_status_bar_settings_tab(
    config: &StatusBarConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let conn = config.connection_info;

    let general_group = SettingsGroup::new(ct).motion(motion).child(
        ToggleRow::new(
            "statusbar-pref-visible",
            view.msg(StatusBarKey::SettingsVisibleTitle),
            config.visible,
            ct,
        )
        .subtitle(view.msg(StatusBarKey::SettingsVisibleDesc))
        .group_position(GroupRowPosition::Only)
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            StatusBarUiMessage::SetVisible(!config.visible),
        )),
    );

    let conn_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-enabled",
                view.msg(StatusBarKey::SettingsConnEnabledTitle),
                conn.enabled,
                ct,
            )
            .subtitle(view.msg(StatusBarKey::SettingsConnEnabledDesc))
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoEnabled(!conn.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-kex",
                view.msg(StatusBarKey::SettingsConnKexTitle),
                conn.show_kex,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoShowKex(!conn.show_kex),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-cipher",
                view.msg(StatusBarKey::SettingsConnCipherTitle),
                conn.show_cipher,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoShowCipher(!conn.show_cipher),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-mac",
                view.msg(StatusBarKey::SettingsConnMacTitle),
                conn.show_mac,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoShowMac(!conn.show_mac),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-host-key",
                view.msg(StatusBarKey::SettingsConnHostKeyTitle),
                conn.show_host_key,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoShowHostKey(!conn.show_host_key),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-compact",
                view.msg(StatusBarKey::SettingsConnCompactTitle),
                conn.compact_names,
                ct,
            )
            .subtitle(view.msg(StatusBarKey::SettingsConnCompactDesc))
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoCompactNames(!conn.compact_names),
            )),
        )
        .child(
            ToggleRow::new(
                "statusbar-pref-conn-local",
                view.msg(StatusBarKey::SettingsConnLocalTitle),
                conn.show_for_local,
                ct,
            )
            .subtitle(view.msg(StatusBarKey::SettingsConnLocalDesc))
            .group_position(GroupRowPosition::Last)
            .indent(true)
            .disabled(!conn.enabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                StatusBarUiMessage::SetConnectionInfoShowForLocal(!conn.show_for_local),
            )),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    view.msg(StatusBarKey::SettingsSecGeneral),
                    ct,
                ))
                .child(general_group),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    view.msg(StatusBarKey::SettingsSecConnInfo),
                    ct,
                ))
                .child(conn_group),
        )
        .into_any_element()
}
