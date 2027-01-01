//! Unified, transport-agnostic connection technical info status-bar pill, Z4 details popover,
//! thread-safe session store, and configurable display settings.
//!
//! Persisted under `[plugins.settings."pawsh.status_bar".connection_info]`.

use crate::i18n::StatusBarKey;
use crate::{OVERLAY_CONNECTION_INFO, StatusBarUiMessage};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning, I18nSnapshot,
    SessionConnectionInfo, SessionId,
};
use pawsh_plugin_api::{HostAction, PluginActions};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, Divider, Icon, IconButton, IconSource,
    Popover, SectionHeader, Tone, TooltipView,
};
use pawsh_ui::motion::{MotionExt, MotionPolicy, PopoverEdge, SmoothScrollExt, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{BASE_UI_REM_PX, HostActionSink, I18nUiExt, ICON_SM, IconName, WorkspaceRenderView};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::RwLock;

const ACTIONS: PluginActions = PluginActions::new(crate::PLUGIN_ID);

const fn default_true() -> bool {
    true
}

/// Persisted display settings for the status-bar connection technical info pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionInfoSettings {
    /// Master toggle controlling visibility of the connection technical info pill (`true`).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Include key exchange / handshake / protocol mode (`true`).
    #[serde(default = "default_true")]
    pub show_kex: bool,
    /// Include encryption cipher / transport mode (`true`).
    #[serde(default = "default_true")]
    pub show_cipher: bool,
    /// Include integrity / MAC algorithm (or `AEAD`) (`false`).
    pub show_mac: bool,
    /// Include host key / certificate identity algorithm (`false`).
    pub show_host_key: bool,
    /// Shorten verbose SSH and TLS algorithm names (`true`).
    #[serde(default = "default_true")]
    pub compact_names: bool,
    /// Show the pill for local shell PTY sessions (`false` by default to keep local bars quiet).
    pub show_for_local: bool,
}

impl Default for ConnectionInfoSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_kex: true,
            show_cipher: true,
            show_mac: false,
            show_host_key: false,
            compact_names: true,
            show_for_local: false,
        }
    }
}

/// Thread-safe per-session store of the latest [`SessionConnectionInfo`] snapshot.
#[derive(Debug, Default)]
pub struct ConnectionInfoStore {
    by_session: RwLock<HashMap<SessionId, SessionConnectionInfo>>,
}

impl ConnectionInfoStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces the metadata for `session_id`, returning `true` when changed.
    pub fn update(&self, session_id: SessionId, info: SessionConnectionInfo) -> bool {
        let Ok(mut guard) = self.by_session.write() else {
            return false;
        };
        if guard.get(&session_id) == Some(&info) {
            return false;
        }
        guard.insert(session_id, info);
        true
    }

    /// Removes metadata for `session_id`, returning `true` if an entry existed.
    pub fn remove_session(&self, session_id: SessionId) -> bool {
        self.by_session
            .write()
            .is_ok_and(|mut guard| guard.remove(&session_id).is_some())
    }

    /// Clears all stored entries (e.g. on plugin deactivation).
    pub fn clear(&self) {
        if let Ok(mut guard) = self.by_session.write() {
            guard.clear();
        }
    }

    /// Clones the latest snapshot for `session_id`, if present.
    pub fn get(&self, session_id: SessionId) -> Option<SessionConnectionInfo> {
        self.by_session
            .read()
            .ok()
            .and_then(|guard| guard.get(&session_id).cloned())
    }
}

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

/// Maps a [`ConnectionSecurityLevel`] to its semantic UI [`Tone`].
#[inline]
pub const fn security_level_tone(level: ConnectionSecurityLevel) -> Tone {
    match level {
        ConnectionSecurityLevel::PostQuantum | ConnectionSecurityLevel::Modern => Tone::Success,
        ConnectionSecurityLevel::Legacy => Tone::Warning,
        ConnectionSecurityLevel::Insecure => Tone::Danger,
        ConnectionSecurityLevel::Local => Tone::Neutral,
    }
}

/// Maps a [`ConnectionSecurityLevel`] to a shield/info icon.
#[inline]
pub const fn security_level_icon(level: ConnectionSecurityLevel) -> IconName {
    match level {
        ConnectionSecurityLevel::PostQuantum | ConnectionSecurityLevel::Modern => {
            IconName::ShieldCheck
        }
        ConnectionSecurityLevel::Legacy | ConnectionSecurityLevel::Insecure => {
            IconName::ShieldAlert
        }
        ConnectionSecurityLevel::Local => IconName::Info,
    }
}

/// Full localized label for a security level.
pub fn security_level_label(level: ConnectionSecurityLevel, i18n: &I18nSnapshot) -> SharedString {
    let key = match level {
        ConnectionSecurityLevel::PostQuantum => StatusBarKey::ConnInfoLevelPq,
        ConnectionSecurityLevel::Modern => StatusBarKey::ConnInfoLevelModern,
        ConnectionSecurityLevel::Legacy => StatusBarKey::ConnInfoLevelLegacy,
        ConnectionSecurityLevel::Insecure => StatusBarKey::ConnInfoLevelInsecure,
        ConnectionSecurityLevel::Local => StatusBarKey::ConnInfoLevelLocal,
    };
    i18n.msg_shared(key)
}

/// Concise localized label used when all algorithm fields are disabled/empty.
pub fn security_level_short_label(
    level: ConnectionSecurityLevel,
    i18n: &I18nSnapshot,
) -> SharedString {
    let key = match level {
        ConnectionSecurityLevel::PostQuantum => StatusBarKey::ConnInfoLevelPqShort,
        ConnectionSecurityLevel::Modern => StatusBarKey::ConnInfoLevelModernShort,
        ConnectionSecurityLevel::Legacy => StatusBarKey::ConnInfoLevelLegacyShort,
        ConnectionSecurityLevel::Insecure => StatusBarKey::ConnInfoLevelInsecureShort,
        ConnectionSecurityLevel::Local => StatusBarKey::ConnInfoLevelLocalShort,
    };
    i18n.msg_shared(key)
}

fn warning_label(warning: ConnectionSecurityWarning, i18n: &I18nSnapshot) -> SharedString {
    let key = match warning {
        ConnectionSecurityWarning::WeakKex => StatusBarKey::ConnInfoWarnWeakKex,
        ConnectionSecurityWarning::WeakCipher => StatusBarKey::ConnInfoWarnWeakCipher,
        ConnectionSecurityWarning::WeakMac => StatusBarKey::ConnInfoWarnWeakMac,
        ConnectionSecurityWarning::WeakHostKey => StatusBarKey::ConnInfoWarnWeakHostKey,
        ConnectionSecurityWarning::PlaintextTransport => StatusBarKey::ConnInfoWarnPlaintext,
        ConnectionSecurityWarning::NoKeyExchange => StatusBarKey::ConnInfoWarnNoKex,
        ConnectionSecurityWarning::NoMac => StatusBarKey::ConnInfoWarnNoMac,
        ConnectionSecurityWarning::LegacyProtocol => StatusBarKey::ConnInfoWarnLegacyProtocol,
    };
    i18n.msg_shared(key)
}

fn detail_kind_label(kind: ConnectionDetailKind, i18n: &I18nSnapshot) -> SharedString {
    let key = match kind {
        ConnectionDetailKind::Protocol => StatusBarKey::ConnInfoRowProtocol,
        ConnectionDetailKind::Endpoint => StatusBarKey::ConnInfoRowEndpoint,
        ConnectionDetailKind::Transport => StatusBarKey::ConnInfoRowTransport,
        ConnectionDetailKind::ServerVersion => StatusBarKey::ConnInfoRowServer,
        ConnectionDetailKind::KeyExchange => StatusBarKey::ConnInfoRowKex,
        ConnectionDetailKind::Cipher => StatusBarKey::ConnInfoRowCipher,
        ConnectionDetailKind::Mac => StatusBarKey::ConnInfoRowMac,
        ConnectionDetailKind::HostKey => StatusBarKey::ConnInfoRowHostKey,
        ConnectionDetailKind::Compression => StatusBarKey::ConnInfoRowCompression,
        ConnectionDetailKind::StrictKex => StatusBarKey::ConnInfoRowStrictKex,
        ConnectionDetailKind::Rekeys => StatusBarKey::ConnInfoRowRekeys,
        ConnectionDetailKind::TlsVersion => StatusBarKey::ConnInfoRowTlsVersion,
        ConnectionDetailKind::TlsCipher => StatusBarKey::ConnInfoRowTlsCipher,
        ConnectionDetailKind::AuthScheme => StatusBarKey::ConnInfoRowAuthScheme,
        ConnectionDetailKind::Codec => StatusBarKey::ConnInfoRowCodec,
        ConnectionDetailKind::Resolution => StatusBarKey::ConnInfoRowResolution,
        ConnectionDetailKind::Tunnel => StatusBarKey::ConnInfoRowTunnel,
        ConnectionDetailKind::Gateway => StatusBarKey::ConnInfoRowGateway,
        ConnectionDetailKind::Port => StatusBarKey::ConnInfoRowPort,
        ConnectionDetailKind::BaudRate => StatusBarKey::ConnInfoRowBaudRate,
        ConnectionDetailKind::Framing => StatusBarKey::ConnInfoRowFraming,
        ConnectionDetailKind::FlowControl => StatusBarKey::ConnInfoRowFlowControl,
        ConnectionDetailKind::UdpPort => StatusBarKey::ConnInfoRowUdpPort,
        ConnectionDetailKind::Prediction => StatusBarKey::ConnInfoRowPrediction,
        ConnectionDetailKind::Options => StatusBarKey::ConnInfoRowOptions,
        ConnectionDetailKind::LineEnding => StatusBarKey::ConnInfoRowLineEnding,
        ConnectionDetailKind::LocalEcho => StatusBarKey::ConnInfoRowLocalEcho,
        ConnectionDetailKind::Runtime => StatusBarKey::ConnInfoRowRuntime,
        ConnectionDetailKind::Target => StatusBarKey::ConnInfoRowTarget,
        ConnectionDetailKind::Namespace => StatusBarKey::ConnInfoRowNamespace,
        ConnectionDetailKind::Shell => StatusBarKey::ConnInfoRowShell,
        ConnectionDetailKind::Term => StatusBarKey::ConnInfoRowTerm,
        ConnectionDetailKind::Encoding => StatusBarKey::ConnInfoRowEncoding,
        ConnectionDetailKind::SessionName => StatusBarKey::ConnInfoRowSessionName,
    };
    i18n.msg_shared(key)
}

fn format_field(raw: &str, compact: bool) -> String {
    if compact {
        SessionConnectionInfo::compact_algorithm_name(raw)
    } else {
        raw.to_string()
    }
}

/// Formats the compact status-bar label for any connection type according to `settings`.
///
/// Returns `None` when disabled globally or when `is_local_session && !settings.show_for_local`.
pub fn build_status_bar_label(
    info: &SessionConnectionInfo,
    settings: ConnectionInfoSettings,
    is_local_session: bool,
    i18n: &I18nSnapshot,
) -> Option<String> {
    if !settings.enabled || (is_local_session && !settings.show_for_local) {
        return None;
    }

    let mut parts: Vec<String> = Vec::with_capacity(4);
    if settings.show_kex
        && let Some(ref kex) = info.key_exchange
        && !kex.trim().is_empty()
    {
        parts.push(format_field(kex, settings.compact_names));
    }
    if settings.show_cipher
        && let Some(ref cipher) = info.cipher
        && !cipher.trim().is_empty()
    {
        parts.push(format_field(cipher, settings.compact_names));
    }
    if settings.show_mac {
        if let Some(ref mac) = info.mac {
            if !mac.trim().is_empty() {
                parts.push(format_field(mac, settings.compact_names));
            }
        } else if info.is_aead {
            parts.push("AEAD".to_string());
        }
    }
    if settings.show_host_key
        && let Some(ref hk) = info.host_key
        && !hk.trim().is_empty()
    {
        parts.push(format_field(hk, settings.compact_names));
    }

    if parts.is_empty() {
        Some(security_level_short_label(info.security_level, i18n).to_string())
    } else {
        Some(parts.join(" · "))
    }
}

/// Builds the single-line hover tooltip for the status-bar connection info pill.
pub fn build_status_bar_tooltip(info: &SessionConnectionInfo, i18n: &I18nSnapshot) -> SharedString {
    let level = security_level_label(info.security_level, i18n);
    let mut summary_parts = Vec::with_capacity(2);
    if let Some(ref kex) = info.key_exchange {
        summary_parts.push(kex.as_str());
    }
    if let Some(ref cipher) = info.cipher {
        summary_parts.push(cipher.as_str());
    }
    let summary = if summary_parts.is_empty() {
        info.protocol.clone()
    } else {
        summary_parts.join(" · ")
    };
    i18n.fmt_shared(StatusBarKey::conn_info_tooltip(
        &info.protocol,
        &*level,
        &summary,
    ))
}

/// Renders the compact clickable status-bar connection technical info pill.
pub fn render_connection_info_pill(
    info: &SessionConnectionInfo,
    settings: ConnectionInfoSettings,
    is_local_session: bool,
    is_popover_open: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let label = build_status_bar_label(info, settings, is_local_session, view.i18n.as_ref())?;
    let tone = security_level_tone(info.security_level);
    let icon = security_level_icon(info.security_level);
    let ct = &view.theme.components;
    let (tone_bg, fg, tone_border) = ct.tone_colors(tone);
    let hover_bg = ct.control_hover;
    let seg_h = view.chrome_metrics().status_segment_h;
    let tooltip = build_status_bar_tooltip(info, view.i18n.as_ref());
    let click_sink = Rc::clone(sink);

    let mut pill = div()
        .id("statusbar-conn-info")
        .h(ui_rem(seg_h))
        .min_w(ui_rem(0.0))
        .flex_shrink(1.0)
        .max_w(ui_rem(300.0))
        .px(ui_rem(5.0))
        .rounded(ui_rem(ct.radius_xs))
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .cursor_pointer()
        .tooltip(TooltipView::for_text(tooltip, ct, motion))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            click_sink(
                ACTIONS.message(StatusBarUiMessage::ToggleConnectionInfoPopover),
                window,
                cx,
            );
        });

    if is_popover_open || ct.high_contrast {
        pill = pill.bg(tone_bg).border_1().border_color(tone_border);
    } else {
        pill = pill.hover(move |s| s.bg(hover_bg));
    }

    Some(
        pill.child(
            div()
                .flex_shrink_0()
                .child(Icon::new(IconSource::from(icon), 11.0, fg)),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.5))
                .font_weight(if ct.high_contrast {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(fg)
                .whitespace_nowrap()
                .truncate()
                .child(label),
        )
        .into_any_element(),
    )
}

/// Renders the Z4 anchored details popover displaying full technical metadata for any connection.
pub fn render_connection_info_popover(
    info: &SessionConnectionInfo,
    copied: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let tone = security_level_tone(info.security_level);
    let icon = security_level_icon(info.security_level);
    let level_label = security_level_label(info.security_level, i18n);

    let vp = view.viewport_metrics();
    let card_w = vp.clamp_width_rems(360.0, 260.0, 380.0, 24.0).0 * BASE_UI_REM_PX;

    let status_h = if view.chrome_layout.show_status_bar {
        view.chrome_layout.status_bar_height()
    } else {
        view.chrome_metrics().status_bar_h
    };
    let anchored_top = view.chrome_layout.status_bar_at_top();
    let popover_max_h_design = if vp.has_valid_height() {
        let avail_px =
            (vp.viewport_height_px() - vp.scale.to_px_f32(status_h + 6.0) - 12.0).max(160.0);
        vp.scale.to_design(avail_px)
    } else {
        480.0
    };

    let close_sink = Rc::clone(sink);
    let header = SectionHeader::new(i18n.msg_shared(StatusBarKey::ConnInfoPopoverTitle), ct)
        .icon(icon)
        .trailing_element(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .flex_shrink_0()
                .child(Badge::new(level_label, ct).tone(tone).size(ControlSize::Xs))
                .child(
                    IconButton::new("statusbar-conn-info-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .tooltip(i18n.msg_shared(StatusBarKey::ConnInfoClose))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(HostAction::ClosePopover, window, cx);
                        }),
                ),
        );

    let mut rows = div()
        .id("statusbar-conn-info-rows")
        .w_full()
        .flex_1()
        .min_h(ui_rem(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0));

    if !info.warnings.is_empty() {
        let joined = info
            .warnings
            .iter()
            .map(|w| warning_label(*w, i18n).to_string())
            .collect::<Vec<_>>()
            .join(" · ");
        rows = rows.child(
            Banner::new("statusbar-conn-info-warn-banner", joined, ct)
                .tone(
                    if info.security_level == ConnectionSecurityLevel::Insecure {
                        Tone::Danger
                    } else {
                        Tone::Warning
                    },
                )
                .icon(IconName::AlertTriangle)
                .motion(motion),
        );
    }

    for detail in &info.details {
        let label = detail_kind_label(detail.kind, i18n);
        let mut val = div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(11.0))
            .text_color(theme.text)
            .whitespace_nowrap()
            .truncate()
            .child(detail.value.clone());
        if detail.monospace {
            val = val.font_family(platform_mono_font());
        }
        rows = rows.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(10.0))
                .child(
                    div()
                        .w(ui_rem(112.0))
                        .flex_shrink_0()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(val),
        );
    }

    let summary = info.format_clipboard_summary();
    let copy_sink = Rc::clone(sink);
    let settings_sink = Rc::clone(sink);
    let footer = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(8.0))
        .child(
            div().flex_1().min_w(ui_rem(0.0)).child(
                Button::new(
                    "statusbar-conn-info-copy-btn",
                    i18n.msg_shared(if copied {
                        StatusBarKey::ConnInfoCopied
                    } else {
                        StatusBarKey::ConnInfoCopyDetails
                    }),
                    ct,
                )
                .variant(if copied {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .size(ControlSize::Sm)
                .icon(if copied {
                    IconName::Check
                } else {
                    IconName::Copy
                })
                .full_width()
                .motion(motion)
                .on_click(move |window, cx| {
                    copy_sink(
                        ACTIONS.message(StatusBarUiMessage::CopyConnectionInfo(summary.clone())),
                        window,
                        cx,
                    );
                }),
            ),
        )
        .child(
            Button::new(
                "statusbar-conn-info-settings-btn",
                i18n.msg_shared(StatusBarKey::ConnInfoOpenSettings),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Settings)
            .motion(motion)
            .on_click(move |window, cx| {
                settings_sink(
                    ACTIONS.message(StatusBarUiMessage::OpenConnectionInfoSettings),
                    window,
                    cx,
                );
            }),
        );

    let popover = Popover::new("statusbar-connection-info-popover", ct)
        .edge(if anchored_top {
            PopoverEdge::Top
        } else {
            PopoverEdge::Bottom
        })
        .width(card_w)
        .max_height(popover_max_h_design)
        .padding(12.0)
        .motion(motion)
        .child(div().w_full().flex_shrink_0().child(header))
        .child(Divider::horizontal(ct))
        .child(rows.smooth_scroll())
        .child(Divider::horizontal(ct))
        .child(footer);

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != OVERLAY_CONNECTION_INFO);

    let mut container = div().absolute().left(ui_rem(12.0));
    container = if anchored_top {
        container.top(ui_rem(status_h + 6.0))
    } else {
        container.bottom(ui_rem(status_h + 6.0))
    };
    if !exiting {
        container = container.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    }

    container
        .child(popover)
        .motion_enter(
            "statusbar-conn-info-popover-enter",
            &motion,
            TransitionPreset::PopoverEnter {
                edge: if anchored_top {
                    PopoverEdge::Top
                } else {
                    PopoverEdge::Bottom
                },
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{ConnectionTechDetail, I18nRegistry, Locale, PluginId};

    fn i18n_for(locale: Locale) -> std::sync::Arc<I18nSnapshot> {
        let reg = I18nRegistry::new();
        reg.register_bundles(&PluginId::from(crate::PLUGIN_ID), crate::i18n::BUNDLES);
        reg.set_locale(locale);
        reg.snapshot()
    }

    fn ssh_pq_info() -> SessionConnectionInfo {
        SessionConnectionInfo {
            protocol: "SSH".to_string(),
            endpoint: "ops@prod:22".to_string(),
            security_level: ConnectionSecurityLevel::PostQuantum,
            key_exchange: Some("mlkem768x25519-sha256".to_string()),
            cipher: Some("chacha20-poly1305@openssh.com".to_string()),
            mac: None,
            is_aead: true,
            host_key: Some("ssh-ed25519".to_string()),
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "SSH"),
                ConnectionTechDetail::mono(
                    ConnectionDetailKind::KeyExchange,
                    "mlkem768x25519-sha256",
                ),
            ],
        }
    }

    #[test]
    fn settings_default_and_roundtrip_toml() {
        let d = ConnectionInfoSettings::default();
        assert!(d.enabled);
        assert!(d.show_kex);
        assert!(d.show_cipher);
        assert!(!d.show_mac);
        assert!(!d.show_host_key);
        assert!(d.compact_names);
        assert!(!d.show_for_local);

        let empty = toml::Value::Table(toml::Table::new());
        let parsed: ConnectionInfoSettings = empty.try_into().unwrap();
        assert_eq!(parsed, d);
    }

    #[test]
    fn formats_labels_across_all_connection_types_and_settings() {
        let en = i18n_for(Locale::En);
        let zh = i18n_for(Locale::ZhCn);
        let ssh = ssh_pq_info();

        // Disabled -> None
        let off = ConnectionInfoSettings {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(build_status_bar_label(&ssh, off, false, &en), None);

        // SSH default compact
        assert_eq!(
            build_status_bar_label(&ssh, ConnectionInfoSettings::default(), false, &en).as_deref(),
            Some("mlkem768x25519 · chacha20-poly1305")
        );

        // SSH full with MAC (AEAD) + host key
        let full = ConnectionInfoSettings {
            enabled: true,
            show_kex: true,
            show_cipher: true,
            show_mac: true,
            show_host_key: true,
            compact_names: false,
            show_for_local: true,
        };
        assert_eq!(
            build_status_bar_label(&ssh, full, false, &en).as_deref(),
            Some("mlkem768x25519-sha256 · chacha20-poly1305@openssh.com · AEAD · ssh-ed25519")
        );

        // RDP TLS 1.3 compact
        let rdp = SessionConnectionInfo {
            protocol: "RDP".to_string(),
            endpoint: "win:3389".to_string(),
            security_level: ConnectionSecurityLevel::Modern,
            key_exchange: Some("NLA/CredSSP · TLS 1.3".to_string()),
            cipher: Some("TLS13_AES_256_GCM_SHA384".to_string()),
            mac: None,
            is_aead: true,
            host_key: Some("X.509".to_string()),
            warnings: Vec::new(),
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&rdp, ConnectionInfoSettings::default(), false, &en).as_deref(),
            Some("NLA/CredSSP · TLS 1.3 · AES-256-GCM")
        );

        // VNC unencrypted
        let vnc = SessionConnectionInfo {
            protocol: "VNC".to_string(),
            endpoint: "box:5900".to_string(),
            security_level: ConnectionSecurityLevel::Insecure,
            key_exchange: Some("VNC Auth".to_string()),
            cipher: Some("Plaintext".to_string()),
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: vec![ConnectionSecurityWarning::PlaintextTransport],
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&vnc, ConnectionInfoSettings::default(), false, &en).as_deref(),
            Some("VNC Auth · Plaintext")
        );

        // Mosh
        let mosh = SessionConnectionInfo {
            protocol: "Mosh".to_string(),
            endpoint: "dev@box:22".to_string(),
            security_level: ConnectionSecurityLevel::Modern,
            key_exchange: Some("SSH Bootstrap".to_string()),
            cipher: Some("AES-128-OCB3".to_string()),
            mac: None,
            is_aead: true,
            host_key: None,
            warnings: Vec::new(),
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&mosh, ConnectionInfoSettings::default(), false, &en).as_deref(),
            Some("SSH Bootstrap · AES-128-OCB3")
        );

        // Telnet
        let telnet = SessionConnectionInfo {
            protocol: "Telnet".to_string(),
            endpoint: "switch:23".to_string(),
            security_level: ConnectionSecurityLevel::Insecure,
            key_exchange: Some("RFC 854".to_string()),
            cipher: Some("Plaintext".to_string()),
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: vec![ConnectionSecurityWarning::PlaintextTransport],
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&telnet, ConnectionInfoSettings::default(), false, &en)
                .as_deref(),
            Some("RFC 854 · Plaintext")
        );

        // Serial
        let serial = SessionConnectionInfo {
            protocol: "Serial".to_string(),
            endpoint: "/dev/ttyUSB0".to_string(),
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some("115200 8N1".to_string()),
            cipher: None,
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&serial, ConnectionInfoSettings::default(), false, &en)
                .as_deref(),
            Some("115200 8N1")
        );

        // Local PTY hidden by default, shown when opted in
        let local = SessionConnectionInfo {
            protocol: "Local".to_string(),
            endpoint: "zsh".to_string(),
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some("Local PTY".to_string()),
            cipher: Some("xterm-256color".to_string()),
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: Vec::new(),
        };
        assert_eq!(
            build_status_bar_label(&local, ConnectionInfoSettings::default(), true, &en),
            None
        );
        let show_local = ConnectionInfoSettings {
            show_for_local: true,
            ..Default::default()
        };
        assert_eq!(
            build_status_bar_label(&local, show_local, true, &en).as_deref(),
            Some("Local PTY · xterm-256color")
        );

        // Fallback short security label when all fields off
        let badge_only = ConnectionInfoSettings {
            enabled: true,
            show_kex: false,
            show_cipher: false,
            show_mac: false,
            show_host_key: false,
            compact_names: true,
            show_for_local: false,
        };
        assert_eq!(
            build_status_bar_label(&ssh, badge_only, false, &en).as_deref(),
            Some("PQ")
        );
        assert_eq!(
            build_status_bar_label(&ssh, badge_only, false, &zh).as_deref(),
            Some("抗量子")
        );
    }
}
