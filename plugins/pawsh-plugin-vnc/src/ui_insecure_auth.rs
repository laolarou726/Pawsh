//! Z5 cleartext-authentication warning modal (`OVERLAY_VNC_INSECURE_AUTH`) and its keyboard
//! handler for `"pawsh.vnc"`.
//!
//! Rendered whenever a VNC server only offers unencrypted authentication (`VncAuth` or
//! `VeNCrypt Plain` over plaintext TCP) and the target profile has `allow_insecure_auth == false`.
//! Respects [`pawsh_ui::DensityMetrics`], [`pawsh_ui::ui_rem`], all High-Contrast themes,
//! keyboard accessibility (`Tab` / `Shift+Tab` / `←` / `→` / `Enter` / `Space` / `Esc`), and
//! live plugin hot-disable.

use crate::i18n::VncKey;
use crate::plugin::VncInsecureAuthPromptRequest;
use crate::rfb::auth::InsecureAuthDecision;
use crate::ui_plugin::VncUiMsg;
use crate::{OVERLAY_VNC_INSECURE_AUTH, PLUGIN_ID};
use gpui_kit::{AnyElement, FontWeight, IntoElement, Keystroke, ParentElement, Styled, div};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{Badge, Banner, Button, ButtonVariant, Card, ControlSize, Modal, Tone};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

/// Action index order inside the cleartext-auth modal footer (default `0` = Cancel, fail-safe).
pub(crate) const INSECURE_AUTH_BTN_CANCEL: usize = 0;
pub(crate) const INSECURE_AUTH_BTN_ONCE: usize = 1;
pub(crate) const INSECURE_AUTH_BTN_ALLOW: usize = 2;
const INSECURE_AUTH_BTN_COUNT: usize = 3;

/// Maps keyboard input while [`OVERLAY_VNC_INSECURE_AUTH`] is active.
///
/// Default focus starts on Cancel (`0`) so accidental `Enter` / `Space` never sends a cleartext
/// password. `Tab`/`Right` and `Shift+Tab`/`Left` move focus cleanly across all 3 actions.
pub(crate) fn handle_insecure_auth_key_down(
    keystroke: &Keystroke,
    focused_idx: &mut usize,
) -> Option<VncUiMsg> {
    let mods = keystroke.modifiers;
    let has_shortcut_mod = mods.control || mods.alt || mods.platform || mods.function;
    match keystroke.key.as_str() {
        "escape" => Some(VncUiMsg::ResolveInsecureAuthPrompt(
            InsecureAuthDecision::Cancel,
        )),
        "tab" if !has_shortcut_mod => {
            *focused_idx = if mods.shift {
                (*focused_idx + INSECURE_AUTH_BTN_COUNT - 1) % INSECURE_AUTH_BTN_COUNT
            } else {
                (*focused_idx + 1) % INSECURE_AUTH_BTN_COUNT
            };
            None
        }
        "right" if !has_shortcut_mod && !mods.shift => {
            *focused_idx = (*focused_idx + 1) % INSECURE_AUTH_BTN_COUNT;
            None
        }
        "left" if !has_shortcut_mod && !mods.shift => {
            *focused_idx = (*focused_idx + INSECURE_AUTH_BTN_COUNT - 1) % INSECURE_AUTH_BTN_COUNT;
            None
        }
        "enter" | "space" if !has_shortcut_mod && !mods.shift => {
            let decision = match *focused_idx {
                INSECURE_AUTH_BTN_ONCE => InsecureAuthDecision::ConnectOnce,
                INSECURE_AUTH_BTN_ALLOW => InsecureAuthDecision::ConnectAndAllowProfile,
                _ => InsecureAuthDecision::Cancel,
            };
            Some(VncUiMsg::ResolveInsecureAuthPrompt(decision))
        }
        _ => None,
    }
}

/// Renders the explicit bilingual cleartext-authentication warning modal.
pub(crate) fn render_insecure_auth_modal(
    req: &VncInsecureAuthPromptRequest,
    focused_idx: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let muted_ink = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let once_sink = Rc::clone(sink);
    let allow_sink = Rc::clone(sink);

    let title = view.msg(VncKey::InsecureAuthTitle);
    let banner_msg = view.fmt(VncKey::insecure_auth_banner(
        &req.endpoint,
        &req.scheme_label,
    ));
    let cancel_label = view.msg(CoreKey::CommonCancel);
    let once_label = view.msg(VncKey::InsecureAuthBtnOnce);
    let allow_label = view.msg(VncKey::InsecureAuthBtnAllowProfile);

    let details_card = Card::new(ct).padding(dm.card_pad).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(dm.row_gap_stacked))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(dm.input_gap))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_ink)
                            .child(view.msg(VncKey::InsecureAuthServerLabel)),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text)
                            .child(req.endpoint.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(dm.input_gap))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_ink)
                            .child(view.msg(VncKey::InsecureAuthSchemeLabel)),
                    )
                    .child(
                        Badge::new(req.scheme_label.clone(), ct)
                            .tone(Tone::Warning)
                            .icon(IconName::ShieldAlert)
                            .size(ControlSize::Xs),
                    ),
            ),
    );

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(dm.input_gap))
        .child(
            Button::new("vnc-insecure-cancel", cancel_label.clone(), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .focus_ring(focused_idx == INSECURE_AUTH_BTN_CANCEL)
                .a11y_label(cancel_label)
                .motion(motion)
                .on_click(move |w, cx| {
                    cancel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::ResolveInsecureAuthPrompt(InsecureAuthDecision::Cancel),
                        ),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            Button::new("vnc-insecure-once", once_label.clone(), ct)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .focus_ring(focused_idx == INSECURE_AUTH_BTN_ONCE)
                .a11y_label(once_label)
                .motion(motion)
                .on_click(move |w, cx| {
                    once_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::ResolveInsecureAuthPrompt(InsecureAuthDecision::ConnectOnce),
                        ),
                        w,
                        cx,
                    );
                }),
        )
        .child(
            Button::new("vnc-insecure-allow", allow_label.clone(), ct)
                .variant(ButtonVariant::Danger)
                .size(ControlSize::Sm)
                .icon(IconName::ShieldAlert)
                .focus_ring(focused_idx == INSECURE_AUTH_BTN_ALLOW)
                .a11y_label(allow_label)
                .motion(motion)
                .on_click(move |w, cx| {
                    allow_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::ResolveInsecureAuthPrompt(
                                InsecureAuthDecision::ConnectAndAllowProfile,
                            ),
                        ),
                        w,
                        cx,
                    );
                }),
        );

    Modal::new(OVERLAY_VNC_INSECURE_AUTH, ct)
        .width(540.0)
        .max_height(520.0)
        .scrollable(true)
        .icon(IconName::ShieldAlert)
        .title(title.clone())
        .a11y_label(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    VncUiMsg::ResolveInsecureAuthPrompt(InsecureAuthDecision::Cancel),
                ),
                w,
                cx,
            );
        })
        .footer(footer)
        .child(
            Banner::new("vnc-insecure-auth-banner", banner_msg, ct)
                .tone(Tone::Warning)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        )
        .child(details_card)
        .child(
            div()
                .w_full()
                .text_size(ui_rem(11.5))
                .text_color(muted_ink)
                .child(view.msg(VncKey::InsecureAuthAdvice)),
        )
        .child(
            div()
                .w_full()
                .text_size(ui_rem(10.5))
                .text_color(muted_ink)
                .child(view.msg(VncKey::InsecureAuthKeyboardHint)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VncProfile;
    use crate::plugin::{insecure_auth_dismissed_plugin_event, insecure_auth_prompt_plugin_event};
    use crate::ui_plugin::VncUiPlugin;
    use gpui_kit::{AppContext, Modifiers, Render, Window, px, size};
    use pawsh_core::{
        I18nRegistry, Locale, PluginId, SessionId, SurfaceStyle, TabId, ThemePalette, ThemeTone,
        WindowId,
    };
    use pawsh_plugin_api::{
        CommandRegistry, HostEvent, OverlayId, PluginHost, PluginsConfig, ServiceRegistry,
    };
    use pawsh_ui::{
        ActiveSessionsDisplay, ChromeLayoutState, DensityMode, MotionPolicy, ResolvedTheme,
        TerminalSettings, UiPlugin, UiScale, host_action_sink,
    };
    use std::path::Path;
    use std::sync::Arc;

    struct EmptyView;
    impl Render for EmptyView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            div()
        }
    }

    fn make_key(key: &str, shift: bool, control: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                shift,
                control,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    #[gpui_kit::test]
    fn insecure_auth_modal_renders_across_locales_densities_hc_themes_and_hot_disables(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        struct ModalHarness {
            ui: VncUiPlugin,
            theme: Arc<ResolvedTheme>,
            locale: Locale,
            ui_scale: f32,
            overlay_id: &'static str,
        }

        impl Render for ModalHarness {
            fn render(
                &mut self,
                window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let reg = I18nRegistry::with_core_bundles(self.locale);
                reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
                let i18n = reg.snapshot();
                let terminal_settings = TerminalSettings::default();
                let commands = CommandRegistry::new();
                let services = ServiceRegistry::new();
                let motion = MotionPolicy::instant();
                let overlay = OverlayId::new(self.overlay_id);
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &terminal_settings,
                    active_sessions_display: ActiveSessionsDisplay::default(),
                    chrome_layout: ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(800.0), px(600.0)),
                    active_overlay: Some(&overlay),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let sink = host_action_sink(|_, _, _| {});
                let el = self
                    .ui
                    .render_overlay(&overlay, &view, &sink)
                    .unwrap_or_else(|| div().into_any_element());
                div().w(px(800.0)).h(px(600.0)).child(el)
            }
        }

        let palettes = [
            ThemePalette::core_default(),
            ThemePalette::core_light_default(),
            ThemePalette::core_high_contrast_dark(),
            ThemePalette::core_high_contrast_light(),
        ];

        for locale in [Locale::En, Locale::ZhCn] {
            for palette in &palettes {
                for compact in [false, true] {
                    for scale in [1.0_f32, 1.5_f32] {
                        let mut theme =
                            ResolvedTheme::resolve(palette, &SurfaceStyle::acrylic_default());
                        theme.components = theme
                            .components
                            .with_density(DensityMode::from_compact(compact));
                        theme.components.ui_scale = scale;
                        let theme = Arc::new(theme);

                        let (_domain, mut ui) = crate::create_plugin_pair();
                        let profile = VncProfile::new("10.0.0.5", 5900);
                        let session_id = SessionId::new();
                        let (req, _rx) = ui.shared().read().broker.open_insecure_auth_prompt(
                            session_id,
                            profile,
                            "10.0.0.5:5900".to_string(),
                            "VNC Auth".to_string(),
                            60,
                        );
                        let ev = HostEvent::SessionTransportEvent(
                            insecure_auth_prompt_plugin_event(req),
                        );

                        let win = cx.open_window(size(px(800.0), px(600.0)), |window, cx| {
                            let actions = ui.handle_event(&ev, window, cx);
                            assert!(actions.iter().any(|a| matches!(
                                a,
                                HostAction::OpenOverlay(id)
                                    if id.as_str() == OVERLAY_VNC_INSECURE_AUTH
                            )));
                            ModalHarness {
                                ui,
                                theme: Arc::clone(&theme),
                                locale,
                                ui_scale: scale,
                                overlay_id: OVERLAY_VNC_INSECURE_AUTH,
                            }
                        });
                        cx.run_until_parked();
                        win.update(cx, |_, _, _| {}).unwrap();
                    }
                }
            }
        }

        // Also render the VNC Connect modal with "Allow insecure auth" toggled ON at 1.5x HC Dark.
        {
            let (_domain, mut ui) = crate::create_plugin_pair();
            let _ = ui.handle_ui_msg(VncUiMsg::OpenConnectDialog);
            let _ = ui.handle_ui_msg(VncUiMsg::ToggleDraftAllowInsecureAuth);
            let mut theme = ResolvedTheme::resolve(
                &ThemePalette::core_high_contrast_dark(),
                &SurfaceStyle::core_opaque(),
            );
            theme.components = theme.components.with_density(DensityMode::Compact);
            theme.components.ui_scale = 1.5;
            let theme = Arc::new(theme);
            let win = cx.open_window(size(px(800.0), px(600.0)), |_, _| ModalHarness {
                ui,
                theme: Arc::clone(&theme),
                locale: Locale::ZhCn,
                ui_scale: 1.5,
                overlay_id: crate::OVERLAY_VNC_CONNECT,
            });
            cx.run_until_parked();
            win.update(cx, |_, _, _| {}).unwrap();
        }

        // Verify keyboard navigation, timeout dismissal, profile opt-in persistence, and hot-disable cleanup.
        let (domain, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(domain.shared_state());
        let mut host = PluginHost::new();
        let plugin_id = host.register(Box::new(domain)).unwrap();
        host.activate_plugin(&plugin_id, &PluginsConfig::default(), Path::new("."))
            .unwrap();

        let saved_profile = VncProfile::new("10.20.30.40", 5901);
        let profile_id = saved_profile.id.clone();
        shared.write().upsert_host(saved_profile.clone());

        let (req, mut rx) = ui.shared().read().broker.open_insecure_auth_prompt(
            SessionId::new(),
            saved_profile,
            "10.20.30.40:5901".to_string(),
            "VeNCrypt Plain".to_string(),
            60,
        );
        let ev = HostEvent::SessionTransportEvent(insecure_auth_prompt_plugin_event(req));
        let overlay = OverlayId::new(OVERLAY_VNC_INSECURE_AUTH);

        let win = cx.open_window(size(px(640.0), px(480.0)), |_, _| EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            let theme = ResolvedTheme::core_high_contrast_dark_default();
            let i18n = I18nRegistry::with_core_bundles(Locale::En).snapshot();
            let terminal_settings = TerminalSettings::default();
            let commands = CommandRegistry::new();
            let services = ServiceRegistry::new();
            let motion = MotionPolicy::instant();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &terminal_settings,
                active_sessions_display: ActiveSessionsDisplay::default(),
                chrome_layout: ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: size(px(640.0), px(480.0)),
                active_overlay: Some(&overlay),
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };

            let _ = ui.handle_event(&ev, window, cx);
            assert!(ui.wants_input(&view));
            let sink = host_action_sink(|_, _, _| {});
            assert!(ui.render_overlay(&overlay, &view, &sink).is_some());

            // Ctrl+Enter must NOT confirm/resolve the modal.
            let ctrl_enter = ui
                .handle_key_down(&make_key("enter", false, true), &view, window, cx)
                .expect("ctrl+enter consumed");
            assert!(ctrl_enter.is_empty());

            // Verify Left/Right/Shift+Tab cycling wraps cleanly back to Cancel (0), then Tab twice -> Allow (2).
            let _ = ui.handle_key_down(&make_key("right", false, false), &view, window, cx);
            let _ = ui.handle_key_down(&make_key("left", false, false), &view, window, cx);
            let _ = ui.handle_key_down(&make_key("tab", true, false), &view, window, cx);
            let _ = ui.handle_key_down(&make_key("tab", false, false), &view, window, cx);
            // Now at 0 (Cancel); Tab twice -> ConnectOnce (1) -> ConnectAndAllowProfile (2), then Enter!
            let _ = ui.handle_key_down(&make_key("tab", false, false), &view, window, cx);
            let _ = ui.handle_key_down(&make_key("tab", false, false), &view, window, cx);
            let actions = ui
                .handle_key_down(&make_key("enter", false, false), &view, window, cx)
                .expect("enter handled");
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
            );
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            );
            assert_eq!(
                rx.try_recv().ok(),
                Some(InsecureAuthDecision::ConnectAndAllowProfile)
            );
            let persisted = shared
                .read()
                .config
                .hosts
                .iter()
                .find(|h| h.id == profile_id)
                .expect("saved host present")
                .allow_insecure_auth;
            assert!(persisted);

            // Prompt dismissal event (e.g. worker timeout) closes the overlay cleanly!
            let dismiss_sid = SessionId::new();
            let (req_timeout, _rx_timeout) = ui.shared().read().broker.open_insecure_auth_prompt(
                dismiss_sid,
                VncProfile::new("10.0.0.88", 5900),
                "10.0.0.88:5900".to_string(),
                "VNC Auth".to_string(),
                60,
            );
            let timeout_pid = req_timeout.prompt_id;
            let _ = ui.handle_event(
                &HostEvent::SessionTransportEvent(insecure_auth_prompt_plugin_event(req_timeout)),
                window,
                cx,
            );
            assert!(ui.render_overlay(&overlay, &view, &sink).is_some());
            let dismiss_actions = ui.handle_event(
                &HostEvent::SessionTransportEvent(insecure_auth_dismissed_plugin_event(
                    dismiss_sid,
                    timeout_pid,
                )),
                window,
                cx,
            );
            assert!(
                dismiss_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            );
            assert!(ui.render_overlay(&overlay, &view, &sink).is_none());

            // Live hot-disable: reopen a new prompt, deactivate domain + UI, verify overlay disappears
            // and pending oneshot cancels cleanly!
            let (req2, mut rx2) = ui.shared().read().broker.open_insecure_auth_prompt(
                SessionId::new(),
                VncProfile::new("10.0.0.99", 5900),
                "10.0.0.99:5900".to_string(),
                "VNC Auth".to_string(),
                60,
            );
            let _ = ui.handle_event(
                &HostEvent::SessionTransportEvent(insecure_auth_prompt_plugin_event(req2)),
                window,
                cx,
            );
            assert!(ui.render_overlay(&overlay, &view, &sink).is_some());

            host.deactivate_plugin(&plugin_id).unwrap();
            let _ = ui.on_deactivate(window, cx);
            assert!(ui.render_overlay(&overlay, &view, &sink).is_none());
            assert!(matches!(
                rx2.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed)
            ));
        })
        .unwrap();
    }
}
