//! Collapsible `32px` remote desktop session toolbar, slide-over `300px` live settings drawer,
//! special key-combo strip, and quiet connection-status overlay card for [`super::DesktopPaneView`].

use crate::i18n::DesktopKey;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Divider, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, Switch, Tone,
};
use pawsh_core::{
    ConnectionState, DesktopCapabilities, DesktopClipboardMode, DesktopCursorMode,
    DesktopLiveSettings, DesktopQualityPreset, DesktopScalingMode, DesktopSpecialKeyCombo,
    DesktopTelemetry, I18nSnapshot, SessionId, SessionTarget,
};
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_plugin_api::HostAction;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon, render_icon_path};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, I18nUiExt, ResolvedTheme, WhenExt,
    status_dot_color,
};
use std::rc::Rc;

/// Logical height of the collapsible remote desktop session toolbar.
pub const DESKTOP_TOOLBAR_HEIGHT: f32 = 32.0;

/// Logical width of the right-docked in-pane live settings drawer.
pub const DESKTOP_DRAWER_WIDTH: f32 = 304.0;

/// Local UI actions emitted by toolbar and live settings drawer controls back to `DesktopPaneView`.
#[derive(Clone, Debug)]
pub enum DesktopUiAction {
    UpdateLiveSettings(DesktopLiveSettings),
    SendSpecialCombo(DesktopSpecialKeyCombo),
    SendClipboard,
    TypeClipboard,
    ForceFullRefresh,
    Reconnect,
    ToggleToolbarCollapsed,
    ToggleSettingsDrawer,
    ToggleSpecialKeysMenu,
}

/// Callback dispatching a [`DesktopUiAction`] onto the owning [`super::DesktopPaneView`].
pub type DesktopActionCallback = Rc<dyn Fn(DesktopUiAction, &mut Window, &mut App)>;

/// Read-only context bundled for toolbar rendering (keeps argument counts compact).
pub struct DesktopToolbarProps<'a> {
    pub session_id: SessionId,
    pub target: &'a SessionTarget,
    pub state: &'a ConnectionState,
    pub live: &'a DesktopLiveSettings,
    pub caps: DesktopCapabilities,
    pub telemetry: &'a DesktopTelemetry,
    pub fb_dims: (u32, u32),
    pub toolbar_collapsed: bool,
    pub settings_open: bool,
    pub special_keys_open: bool,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
    pub i18n: &'a I18nSnapshot,
}

/// Formats the compact single-line telemetry HUD string (`60 FPS · 4 ms · 1.8 Mbps · Tight`).
#[must_use]
pub fn format_telemetry_hud(telemetry: &DesktopTelemetry) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if telemetry.fps >= 0.5 {
        parts.push(format!("{:.0} FPS", telemetry.fps));
    }
    if let Some(rtt) = telemetry.rtt_ms {
        parts.push(format!("{rtt} ms"));
    }
    if telemetry.rx_kbps >= 1000.0 {
        parts.push(format!("{:.1} Mbps", telemetry.rx_kbps / 1000.0));
    } else if telemetry.rx_kbps >= 1.0 {
        parts.push(format!("{:.0} kbps", telemetry.rx_kbps));
    }
    if !telemetry.active_encoding.is_empty() {
        parts.push(telemetry.active_encoding.clone());
    }
    parts.join(" · ")
}

fn next_scaling_mode(mode: DesktopScalingMode) -> DesktopScalingMode {
    match mode {
        DesktopScalingMode::Fit => DesktopScalingMode::ActualSize,
        DesktopScalingMode::ActualSize => DesktopScalingMode::Stretch,
        DesktopScalingMode::Stretch => DesktopScalingMode::Fit,
    }
}

fn scaling_label(mode: DesktopScalingMode, i18n: &I18nSnapshot) -> SharedString {
    match mode {
        DesktopScalingMode::Fit => i18n.msg_shared(DesktopKey::ToolbarScaleFit),
        DesktopScalingMode::ActualSize => i18n.msg_shared(DesktopKey::ToolbarScaleActual),
        DesktopScalingMode::Stretch => i18n.msg_shared(DesktopKey::ToolbarScaleStretch),
    }
}

/// Renders either the full `32px` session toolbar or a tiny top-right restore tab when collapsed.
pub fn render_desktop_toolbar(
    props: &DesktopToolbarProps<'_>,
    on_action: &DesktopActionCallback,
) -> AnyElement {
    let theme = props.theme;
    let comp = &theme.components;
    let i18n = props.i18n;
    let motion = props.motion;

    if props.toolbar_collapsed {
        let expand_cb = Rc::clone(on_action);
        return div()
            .absolute()
            .top(px(6.0))
            .right(px(8.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new(
                    ("desktop-tb-expand", props.session_id.as_u64()),
                    IconName::ChevronDown,
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(DesktopKey::ToolbarExpand))
                .motion(motion)
                .on_click(move |w, cx| expand_cb(DesktopUiAction::ToggleToolbarCollapsed, w, cx)),
            )
            .into_any_element();
    }

    let dot_color = status_dot_color(props.state, theme);
    let icon_el = props.target.icon_path.as_deref().map_or_else(
        || {
            render_icon(
                IconName::for_transport(&props.target.transport_id),
                ICON_SM,
                theme.accent,
            )
        },
        |p| render_icon_path(p.to_string(), ICON_SM, theme.accent),
    );

    let (fw, fh) = props.fb_dims;
    let res_chip = (fw > 0 && fh > 0).then(|| {
        Badge::new(format!("{fw}×{fh}"), comp)
            .tone(Tone::Neutral)
            .into_any_element()
    });

    let hud_text = if props.live.show_telemetry_hud {
        format_telemetry_hud(props.telemetry)
    } else {
        String::new()
    };

    let mut left = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot_color))
        .child(icon_el)
        .child(
            div()
                .min_w(px(0.0))
                .max_w(px(220.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(props.target.display_label()),
        );
    if let Some(chip) = res_chip {
        left = left.child(chip);
    }
    if !hud_text.is_empty() {
        left = left.child(
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.control_bg)
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(hud_text),
        );
    }

    let sid_u64 = props.session_id.as_u64();

    // Scale cycle button
    let mut next_scale_live = props.live.clone();
    next_scale_live.scaling_mode = next_scaling_mode(props.live.scaling_mode);
    let scale_cb = Rc::clone(on_action);
    let scale_btn = Button::new(
        ("desktop-tb-scale", sid_u64),
        scaling_label(props.live.scaling_mode, i18n),
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .size(ControlSize::Xs)
    .motion(motion)
    .on_click(move |w, cx| {
        scale_cb(
            DesktopUiAction::UpdateLiveSettings(next_scale_live.clone()),
            w,
            cx,
        );
    });

    // View-only toggle
    let mut toggle_vo = props.live.clone();
    toggle_vo.view_only = !props.live.view_only;
    let vo_cb = Rc::clone(on_action);
    let vo_btn = IconButton::new(
        ("desktop-tb-vo", sid_u64),
        if props.live.view_only {
            IconName::EyeOff
        } else {
            IconName::Eye
        },
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .box_size(24.0)
    .icon_size(ICON_SM)
    .active(props.live.view_only)
    .tooltip(i18n.msg_shared(DesktopKey::ToolbarViewOnly))
    .motion(motion)
    .on_click(move |w, cx| {
        vo_cb(
            DesktopUiAction::UpdateLiveSettings(toggle_vo.clone()),
            w,
            cx,
        );
    });

    // Capture keys toggle
    let mut toggle_cap = props.live.clone();
    toggle_cap.capture_all_keys = !props.live.capture_all_keys;
    let cap_cb = Rc::clone(on_action);
    let cap_btn = IconButton::new(("desktop-tb-cap", sid_u64), IconName::Keyboard, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .active(props.live.capture_all_keys)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarCaptureKeys))
        .motion(motion)
        .on_click(move |w, cx| {
            cap_cb(
                DesktopUiAction::UpdateLiveSettings(toggle_cap.clone()),
                w,
                cx,
            );
        });

    // Special keys dropdown toggle
    let sk_cb = Rc::clone(on_action);
    let sk_btn = Button::new(
        ("desktop-tb-keys", sid_u64),
        i18n.msg_shared(DesktopKey::ToolbarSpecialKeys),
        comp,
    )
    .variant(if props.special_keys_open {
        ButtonVariant::Subtle
    } else {
        ButtonVariant::Ghost
    })
    .size(ControlSize::Xs)
    .motion(motion)
    .on_click(move |w, cx| sk_cb(DesktopUiAction::ToggleSpecialKeysMenu, w, cx));

    // Clipboard paste-as-text / send clipboard
    let clip_cb = Rc::clone(on_action);
    let clip_btn = IconButton::new(("desktop-tb-clip", sid_u64), IconName::ClipboardPaste, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarClipboardType))
        .motion(motion)
        .on_click(move |w, cx| clip_cb(DesktopUiAction::TypeClipboard, w, cx));

    // Force refresh
    let refresh_cb = Rc::clone(on_action);
    let refresh_btn = IconButton::new(("desktop-tb-refresh", sid_u64), IconName::RefreshCw, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarRefresh))
        .motion(motion)
        .on_click(move |w, cx| refresh_cb(DesktopUiAction::ForceFullRefresh, w, cx));

    // Reconnect
    let reconnect_cb = Rc::clone(on_action);
    let reconnect_btn = IconButton::new(("desktop-tb-reconn", sid_u64), IconName::RotateCcw, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarReconnect))
        .motion(motion)
        .on_click(move |w, cx| reconnect_cb(DesktopUiAction::Reconnect, w, cx));

    // Live Settings Drawer toggle
    let drawer_cb = Rc::clone(on_action);
    let drawer_btn = IconButton::new(("desktop-tb-drawer", sid_u64), IconName::Sliders, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .active(props.settings_open)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarLiveSettings))
        .motion(motion)
        .on_click(move |w, cx| drawer_cb(DesktopUiAction::ToggleSettingsDrawer, w, cx));

    // Collapse toolbar button
    let collapse_cb = Rc::clone(on_action);
    let collapse_btn = IconButton::new(("desktop-tb-hide", sid_u64), IconName::ChevronUp, comp)
        .variant(ButtonVariant::Ghost)
        .box_size(24.0)
        .icon_size(ICON_SM)
        .tooltip(i18n.msg_shared(DesktopKey::ToolbarCollapse))
        .motion(motion)
        .on_click(move |w, cx| collapse_cb(DesktopUiAction::ToggleToolbarCollapsed, w, cx));

    let right = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .child(scale_btn)
        .child(vo_btn)
        .child(cap_btn)
        .child(sk_btn)
        .child(clip_btn)
        .child(refresh_btn)
        .child(reconnect_btn)
        .child(drawer_btn)
        .child(collapse_btn);

    div()
        .w_full()
        .h(px(DESKTOP_TOOLBAR_HEIGHT))
        .flex_shrink_0()
        .px(px(10.0))
        .bg(theme.elevated)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(left)
        .child(right)
        .into_any_element()
}

/// Renders the compact floating special-keys strip directly below the toolbar when toggled open.
pub fn render_special_keys_bar(
    session_id: SessionId,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &DesktopActionCallback,
) -> AnyElement {
    let comp = &theme.components;
    let combos: [(&str, DesktopSpecialKeyCombo); 6] = [
        ("Ctrl+Alt+Del", DesktopSpecialKeyCombo::CtrlAltDel),
        ("Ctrl+Alt+End", DesktopSpecialKeyCombo::CtrlAltEnd),
        ("Win+L", DesktopSpecialKeyCombo::WinL),
        ("Super", DesktopSpecialKeyCombo::SuperKey),
        ("Alt+Tab", DesktopSpecialKeyCombo::AltTab),
        ("PrtSc", DesktopSpecialKeyCombo::PrintScreen),
    ];
    let mut row = div()
        .absolute()
        .top(px(DESKTOP_TOOLBAR_HEIGHT + 4.0))
        .right(px(10.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(theme.modal_bg)
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(comp.popover_shadow(&motion))
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(4.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    for (idx, (label, combo)) in combos.into_iter().enumerate() {
        let cb = Rc::clone(on_action);
        row = row.child(
            Button::new(
                ("desktop-sk-btn", session_id.as_u64() ^ (idx as u64)),
                label,
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |w, cx| cb(DesktopUiAction::SendSpecialCombo(combo), w, cx)),
        );
    }

    row.into_any_element()
}

/// Renders the quiet centered connection / error / reconnect overlay when not streaming frames.
pub fn render_connection_overlay(
    props: &DesktopToolbarProps<'_>,
    has_frame: bool,
    on_action: &DesktopActionCallback,
) -> Option<AnyElement> {
    let session_id = props.session_id;
    let target = props.target;
    let state = props.state;
    let theme = props.theme;
    let motion = props.motion;
    let i18n = props.i18n;
    if matches!(state, ConnectionState::Connected) && has_frame {
        return None;
    }

    let comp = &theme.components;
    let (title, detail, show_reconnect) = match state {
        ConnectionState::Connecting => (
            i18n.msg_shared(DesktopKey::StatusConnecting),
            target.subtitle.clone().unwrap_or_default(),
            false,
        ),
        ConnectionState::Authenticating => (
            i18n.msg_shared(DesktopKey::StatusAuthenticating),
            target.subtitle.clone().unwrap_or_default(),
            false,
        ),
        ConnectionState::Connected => (
            i18n.msg_shared(DesktopKey::WaitingFirstFrame),
            target.subtitle.clone().unwrap_or_default(),
            false,
        ),
        ConnectionState::Reconnecting { attempt } => (
            i18n.fmt_shared(DesktopKey::status_reconnecting(*attempt)),
            target.subtitle.clone().unwrap_or_default(),
            true,
        ),
        ConnectionState::Disconnected { reason } => (
            i18n.msg_shared(DesktopKey::StatusDisconnected),
            reason.clone().unwrap_or_default(),
            true,
        ),
        ConnectionState::Failed { error } => (
            i18n.msg_shared(DesktopKey::StatusFailed),
            error.clone(),
            true,
        ),
    };

    let mut card_body = div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .child(render_icon(
            IconName::for_transport(&target.transport_id),
            22.0,
            theme.accent,
        ))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(title),
        );

    if !detail.is_empty() {
        card_body = card_body.child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text_muted)
                .child(detail),
        );
    }

    if show_reconnect {
        let cb = Rc::clone(on_action);
        card_body = card_body.child(
            div().pt(px(4.0)).child(
                Button::new(
                    ("desktop-ov-reconn", session_id.as_u64()),
                    i18n.msg_shared(DesktopKey::ToolbarReconnect),
                    comp,
                )
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(move |w, cx| cb(DesktopUiAction::Reconnect, w, cx)),
            ),
        );
    }

    let overlay = div()
        .absolute()
        .inset_0()
        .bg(theme.modal_scrim.alpha(0.35))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div().w(px(340.0)).max_w(px(380.0)).child(
                Card::new(comp)
                    .padding(18.0)
                    .motion(motion)
                    .child(card_body),
            ),
        );

    Some(overlay.into_any_element())
}

/// Renders the right-docked `304px` Live Settings Drawer containing universal live desktop
/// controls PLUS any protocol-specific live controls injected by the active VNC/RDP plugin.
pub fn render_live_settings_drawer(
    props: &DesktopToolbarProps<'_>,
    protocol_controls: Vec<AnyElement>,
    sink: &HostActionSink,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let theme = props.theme;
    let comp = &theme.components;
    let i18n = props.i18n;
    let motion = props.motion;
    let live = props.live;
    let sid = props.session_id;
    let sid_u64 = sid.as_u64();

    let emit_live = |next: DesktopLiveSettings, sink: &HostActionSink| {
        let s = sink.clone();
        move |w: &mut Window, cx: &mut App| {
            s(
                HostAction::UpdateDesktopLiveSettings {
                    session_id: sid,
                    settings: next.clone(),
                },
                w,
                cx,
            );
        }
    };

    // Header
    let header = div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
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
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::DrawerTitle)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child(i18n.msg_shared(DesktopKey::DrawerSubtitle)),
                ),
        )
        .child(
            IconButton::new(("desktop-drawer-close", sid_u64), IconName::Close, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .motion(motion)
                .on_click(on_close),
        );

    // 1. Display & Scaling section
    let scale_idx = match live.scaling_mode {
        DesktopScalingMode::Fit => 0,
        DesktopScalingMode::ActualSize => 1,
        DesktopScalingMode::Stretch => 2,
    };
    let live_s0 = DesktopLiveSettings {
        scaling_mode: DesktopScalingMode::Fit,
        ..live.clone()
    };
    let live_s1 = DesktopLiveSettings {
        scaling_mode: DesktopScalingMode::ActualSize,
        ..live.clone()
    };
    let live_s2 = DesktopLiveSettings {
        scaling_mode: DesktopScalingMode::Stretch,
        ..live.clone()
    };
    let scaling_seg = SegmentedControl::new(
        ("desktop-scale-seg", sid_u64),
        vec![
            SegmentedItem::new(i18n.msg_shared(DesktopKey::ToolbarScaleFit))
                .on_select(emit_live(live_s0, sink)),
            SegmentedItem::new(i18n.msg_shared(DesktopKey::ToolbarScaleActual))
                .on_select(emit_live(live_s1, sink)),
            SegmentedItem::new(i18n.msg_shared(DesktopKey::ToolbarScaleStretch))
                .on_select(emit_live(live_s2, sink)),
        ],
        scale_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .full_width(true)
    .motion(motion);

    let cursor_idx = match live.cursor_mode {
        DesktopCursorMode::Local => 0,
        DesktopCursorMode::Remote => 1,
        DesktopCursorMode::Dot => 2,
    };
    let live_c0 = DesktopLiveSettings {
        cursor_mode: DesktopCursorMode::Local,
        ..live.clone()
    };
    let live_c1 = DesktopLiveSettings {
        cursor_mode: DesktopCursorMode::Remote,
        ..live.clone()
    };
    let live_c2 = DesktopLiveSettings {
        cursor_mode: DesktopCursorMode::Dot,
        ..live.clone()
    };
    let cursor_seg = SegmentedControl::new(
        ("desktop-cursor-seg", sid_u64),
        vec![
            SegmentedItem::new(i18n.msg_shared(DesktopKey::CursorLocal))
                .on_select(emit_live(live_c0, sink)),
            SegmentedItem::new(i18n.msg_shared(DesktopKey::CursorRemote))
                .on_select(emit_live(live_c1, sink)),
            SegmentedItem::new(i18n.msg_shared(DesktopKey::CursorDot))
                .on_select(emit_live(live_c2, sink)),
        ],
        cursor_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .full_width(true)
    .motion(motion);

    let live_dyn_resize = DesktopLiveSettings {
        dynamic_resize: !live.dynamic_resize,
        ..live.clone()
    };
    let mut display_group = SettingsGroup::new(comp)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::LabelScalingMode)),
                )
                .child(scaling_seg),
        )
        .child(
            SettingRow::new(
                ("desktop-row-dyn-resize", sid_u64),
                i18n.msg_shared(DesktopKey::LabelDynamicResize),
                comp,
            )
            .subtitle(i18n.msg_shared(DesktopKey::LabelDynamicResizeDesc))
            .control(
                Switch::new(("desktop-dyn-resize", sid_u64), live.dynamic_resize, comp)
                    .size(ControlSize::Sm)
                    .disabled(!props.caps.contains(DesktopCapabilities::DYNAMIC_RESIZE))
                    .motion(motion)
                    .on_toggle(emit_live(live_dyn_resize, sink)),
            ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::LabelCursorMode)),
                )
                .child(cursor_seg),
        );

    // 2. Performance & Quality section
    let fps_options: [(u16, SharedString); 5] = [
        (15, SharedString::new_static("15")),
        (30, SharedString::new_static("30")),
        (60, SharedString::new_static("60")),
        (120, SharedString::new_static("120")),
        (0, i18n.msg_shared(DesktopKey::FpsUnlimited)),
    ];
    let fps_idx = fps_options
        .iter()
        .position(|(v, _)| *v == live.target_fps)
        .unwrap_or(2);
    let fps_items = fps_options
        .into_iter()
        .map(|(fps, lbl)| {
            let next = DesktopLiveSettings {
                target_fps: fps,
                ..live.clone()
            };
            SegmentedItem::new(lbl).on_select(emit_live(next, sink))
        })
        .collect();
    let fps_seg = SegmentedControl::new(("desktop-fps-seg", sid_u64), fps_items, fps_idx, comp)
        .size(ControlSize::Xs)
        .full_width(true)
        .motion(motion);

    let qual_options: [(DesktopQualityPreset, DesktopKey); 5] = [
        (DesktopQualityPreset::Auto, DesktopKey::QualityAuto),
        (DesktopQualityPreset::Lossless, DesktopKey::QualityLossless),
        (DesktopQualityPreset::High, DesktopKey::QualityHigh),
        (DesktopQualityPreset::Balanced, DesktopKey::QualityBalanced),
        (DesktopQualityPreset::LowBandwidth, DesktopKey::QualityLow),
    ];
    let qual_idx = qual_options
        .iter()
        .position(|(p, _)| *p == live.quality_preset)
        .unwrap_or(0);
    let qual_items = qual_options
        .into_iter()
        .map(|(preset, key)| {
            let next = DesktopLiveSettings {
                quality_preset: preset,
                ..live.clone()
            };
            SegmentedItem::new(i18n.msg_shared(key)).on_select(emit_live(next, sink))
        })
        .collect();
    let qual_seg = SegmentedControl::new(("desktop-qual-seg", sid_u64), qual_items, qual_idx, comp)
        .size(ControlSize::Xs)
        .full_width(true)
        .motion(motion);

    let live_hud = DesktopLiveSettings {
        show_telemetry_hud: !live.show_telemetry_hud,
        ..live.clone()
    };
    let mut perf_group = SettingsGroup::new(comp)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::LabelTargetFps)),
                )
                .child(fps_seg),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::LabelQualityPreset)),
                )
                .child(qual_seg),
        );

    if props.caps.contains(DesktopCapabilities::LIVE_QUALITY) {
        let comp_steps: [u8; 4] = [0, 3, 6, 9];
        let comp_idx = comp_steps
            .iter()
            .enumerate()
            .min_by_key(|&(_, v)| v.abs_diff(live.compression_level))
            .map_or(2, |(i, _)| i);
        let comp_items = comp_steps
            .into_iter()
            .map(|lvl| {
                let next = DesktopLiveSettings {
                    compression_level: lvl,
                    ..live.clone()
                };
                SegmentedItem::new(format!("{lvl}")).on_select(emit_live(next, sink))
            })
            .collect();
        let jpeg_steps: [u8; 4] = [2, 5, 7, 9];
        let jpeg_idx = jpeg_steps
            .iter()
            .enumerate()
            .min_by_key(|&(_, v)| v.abs_diff(live.jpeg_quality))
            .map_or(2, |(i, _)| i);
        let jpeg_items = jpeg_steps
            .into_iter()
            .map(|q| {
                let next = DesktopLiveSettings {
                    jpeg_quality: q,
                    ..live.clone()
                };
                SegmentedItem::new(format!("{q}")).on_select(emit_live(next, sink))
            })
            .collect();

        perf_group = perf_group
            .child(
                SettingRow::new(
                    ("desktop-row-comp", sid_u64),
                    i18n.msg_shared(DesktopKey::LabelCompression),
                    comp,
                )
                .control(
                    SegmentedControl::new(
                        ("desktop-comp-seg", sid_u64),
                        comp_items,
                        comp_idx,
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .motion(motion),
                ),
            )
            .child(
                SettingRow::new(
                    ("desktop-row-jpeg", sid_u64),
                    i18n.msg_shared(DesktopKey::LabelJpegQuality),
                    comp,
                )
                .control(
                    SegmentedControl::new(
                        ("desktop-jpeg-seg", sid_u64),
                        jpeg_items,
                        jpeg_idx,
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .motion(motion),
                ),
            );
    }

    perf_group = perf_group.child(
        SettingRow::new(
            ("desktop-row-hud", sid_u64),
            i18n.msg_shared(DesktopKey::LabelTelemetryHud),
            comp,
        )
        .control(
            Switch::new(("desktop-hud-sw", sid_u64), live.show_telemetry_hud, comp)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_toggle(emit_live(live_hud, sink)),
        ),
    );

    // 3. Input & Clipboard section
    let clip_options: [(DesktopClipboardMode, DesktopKey); 4] = [
        (
            DesktopClipboardMode::Bidirectional,
            DesktopKey::ClipBidirectional,
        ),
        (
            DesktopClipboardMode::LocalToRemote,
            DesktopKey::ClipSendOnly,
        ),
        (
            DesktopClipboardMode::RemoteToLocal,
            DesktopKey::ClipRecvOnly,
        ),
        (DesktopClipboardMode::Disabled, DesktopKey::ClipOff),
    ];
    let clip_idx = clip_options
        .iter()
        .position(|(m, _)| *m == live.clipboard_mode)
        .unwrap_or(0);
    let clip_items = clip_options
        .into_iter()
        .map(|(mode, key)| {
            let next = DesktopLiveSettings {
                clipboard_mode: mode,
                ..live.clone()
            };
            SegmentedItem::new(i18n.msg_shared(key)).on_select(emit_live(next, sink))
        })
        .collect();
    let clip_seg = SegmentedControl::new(("desktop-clip-seg", sid_u64), clip_items, clip_idx, comp)
        .size(ControlSize::Xs)
        .full_width(true)
        .motion(motion);

    let scroll_options: [u16; 4] = [50, 100, 150, 200];
    let scroll_idx = scroll_options
        .iter()
        .enumerate()
        .min_by_key(|&(_, v)| v.abs_diff(live.scroll_speed_percent))
        .map_or(1, |(i, _)| i);
    let scroll_items = scroll_options
        .into_iter()
        .map(|pct| {
            let next = DesktopLiveSettings {
                scroll_speed_percent: pct,
                ..live.clone()
            };
            SegmentedItem::new(format!("{pct}%")).on_select(emit_live(next, sink))
        })
        .collect();

    let live_vo = DesktopLiveSettings {
        view_only: !live.view_only,
        ..live.clone()
    };
    let live_cap = DesktopLiveSettings {
        capture_all_keys: !live.capture_all_keys,
        ..live.clone()
    };

    let input_group = SettingsGroup::new(comp)
        .child(
            SettingRow::new(
                ("desktop-row-vo", sid_u64),
                i18n.msg_shared(DesktopKey::LabelViewOnly),
                comp,
            )
            .control(
                Switch::new(("desktop-vo-sw", sid_u64), live.view_only, comp)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(emit_live(live_vo, sink)),
            ),
        )
        .child(
            SettingRow::new(
                ("desktop-row-cap", sid_u64),
                i18n.msg_shared(DesktopKey::LabelCaptureKeys),
                comp,
            )
            .control(
                Switch::new(("desktop-cap-sw", sid_u64), live.capture_all_keys, comp)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(emit_live(live_cap, sink)),
            ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .child(i18n.msg_shared(DesktopKey::LabelClipboard)),
                )
                .child(clip_seg),
        )
        .child(
            SettingRow::new(
                ("desktop-row-scr", sid_u64),
                i18n.msg_shared(DesktopKey::LabelScrollSpeed),
                comp,
            )
            .control(
                SegmentedControl::new(("desktop-scr-seg", sid_u64), scroll_items, scroll_idx, comp)
                    .size(ControlSize::Xs)
                    .motion(motion),
            ),
        );

    // Security / Telemetry summary badge
    let sec_badge = if props.telemetry.security_label.is_empty() {
        None
    } else {
        Some(
            Badge::new(props.telemetry.security_label.clone(), comp)
                .tone(if props.telemetry.encrypted {
                    Tone::Success
                } else {
                    Tone::Warning
                })
                .into_any_element(),
        )
    };
    if let Some(badge) = sec_badge {
        display_group = display_group.child(badge);
    }

    let mut body = div()
        .id(("desktop-drawer-scroll", sid_u64))
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(
            i18n.msg_shared(DesktopKey::SectionDisplay),
            comp,
        ))
        .child(display_group)
        .child(SectionHeader::new(
            i18n.msg_shared(DesktopKey::SectionPerformance),
            comp,
        ))
        .child(perf_group)
        .child(SectionHeader::new(
            i18n.msg_shared(DesktopKey::SectionInput),
            comp,
        ))
        .child(input_group);

    if !protocol_controls.is_empty() {
        body = body
            .child(Divider::horizontal(comp))
            .child(SectionHeader::new(
                i18n.msg_shared(DesktopKey::SectionProtocol),
                comp,
            ))
            .children(protocol_controls);
    }

    div()
        .absolute()
        .top(px(if props.toolbar_collapsed {
            0.0
        } else {
            DESKTOP_TOOLBAR_HEIGHT
        }))
        .right_0()
        .bottom_0()
        .w(px(DESKTOP_DRAWER_WIDTH))
        .border_l_1()
        .border_color(theme.overlay_border)
        .when(!comp.acrylic_blur, |d| d.bg(theme.modal_bg))
        .shadow(comp.popover_shadow(&motion))
        .flex()
        .flex_col()
        .overflow_hidden()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::FloatingModal,
            theme.modal_bg,
            comp,
        ))
        .child(header)
        .child(body.smooth_scroll())
        .into_any_element()
}
