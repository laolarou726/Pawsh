//! Headless GPUI layout regression suite for the UI layout/padding/alignment audit.
//!
//! Verifies:
//! 1. Core `Terminal` settings (`font_display`, `behavior`, `terminal_emulation_section`,
//!    `history_section`), `SFTP` settings (`SettingRow::footer` preset chips + CJK/EN subtitle
//!    wrapping), and `SSH` settings (compact `ssh-pref-latency-interval` segmented control)
//!    wrap cleanly without horizontal overflow or vertical 1-char label squishing across all
//!    4 themes, Comfortable/Compact densities, `1.0x`/`1.25x` UI scale, and `en`/`zh-CN`.
//! 2. Every active built-in non-AI plugin settings tab renders inside an `overflow_y_scroll()`
//!    Preferences viewport without horizontal overflow, and the `Themes` gallery
//!    (`VirtualList` with `ListSizingBehavior::Infer` + `max_h`) never inflates phantom blank
//!    height inside the outer scroll container.

use gpui_kit::{
    AppContext as _, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, StatefulInteractiveElement, Styled, TestAppContext, Window, canvas, div, px, size,
};
use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::core_settings::terminal_tab::{
    CoreTerminalCallback, CoreTerminalUiState, render_terminal_tab,
};
use pawsh_app::i18n::init_app_i18n;
use pawsh_config::{LogConfig, TerminalSettings, UiSettings};
use pawsh_core::{
    I18nSnapshot, Locale, RgbColor, SurfaceStyle, TabId, ThemePalette, ThemeTone, WindowId,
    global_i18n,
};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{CommandRegistry, PluginDescriptor, PluginState, ServiceRegistry};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::{
    ResolvedTheme, UiExtensionRegistry, UiScale, WorkspaceRenderView, host_action_sink,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

fn make_all_themes() -> Vec<(&'static str, Arc<ResolvedTheme>)> {
    vec![
        (
            "dark-acrylic",
            Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_default(),
                &SurfaceStyle::acrylic_default(),
            )),
        ),
        (
            "light-opaque",
            Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_light_default(),
                &SurfaceStyle::core_opaque(),
            )),
        ),
        (
            "hc-dark",
            Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_high_contrast_dark(),
                &SurfaceStyle::acrylic_default(),
            )),
        ),
        (
            "hc-light",
            Arc::new(ResolvedTheme::resolve(
                &ThemePalette::core_high_contrast_light(),
                &SurfaceStyle::core_opaque(),
            )),
        ),
    ]
}

fn make_i18n(locale: Locale) -> Arc<I18nSnapshot> {
    init_app_i18n(Some(locale));
    global_i18n().snapshot()
}

fn temp_config_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ui-layout-polish-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn core_terminal_sftp_and_ssh_settings_wrap_and_align_cleanly(cx: &mut TestAppContext) {
        #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
        use pawsh_core::PluginId;

        struct SettingsAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            content_w: f32,
            #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
            commands: CommandRegistry,
            #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
            services: ServiceRegistry,
            profiles: LocalProfileCatalog,
            log_dir: PathBuf,
            terminal_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            #[cfg(feature = "plugin-sftp")]
            sftp_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            #[cfg(feature = "plugin-ssh")]
            ssh_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for SettingsAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
                let sink = host_action_sink(|_, _, _| {});
                let on_term: CoreTerminalCallback = Rc::new(|_, _, _| {});
                let mut term_cfg = TerminalSettings {
                    word_separators: " -/:;()[]{}".to_string(),
                    minimum_contrast: 4.5,
                    ..TerminalSettings::default()
                };
                term_cfg.paste_safety.confirm_multiline = true;
                let term_ui = CoreTerminalUiState::default();
                let ui_cfg = UiSettings::default();
                let log_cfg = LogConfig::default();

                #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: ui_cfg.active_sessions_display,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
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
                    viewport_size: size(px(self.content_w + 260.0), px(900.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let probe = |slot: Rc<RefCell<Option<Bounds<Pixels>>>>,
                             el: gpui_kit::AnyElement| {
                    div()
                        .relative()
                        .w(px(self.content_w))
                        .min_w(px(0.0))
                        .child(el)
                        .child(
                            canvas(
                                move |bounds, _, _| *slot.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                };

                #[allow(
                    unused_mut,
                    reason = "mutated only when plugin-sftp or plugin-ssh features are enabled"
                )]
                let mut col = div()
                    .w(px(self.content_w))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(probe(
                        Rc::clone(&self.terminal_bounds),
                        render_terminal_tab(
                            &term_ui,
                            &self.profiles,
                            &term_cfg,
                            &ui_cfg,
                            &log_cfg,
                            &self.log_dir,
                            &i18n,
                            &self.theme,
                            &motion,
                            &on_term,
                        ),
                    ));

                #[cfg(feature = "plugin-sftp")]
                {
                    let cfg = pawsh_plugin_sftp::SftpConfig::default();
                    col = col.child(probe(
                        Rc::clone(&self.sftp_bounds),
                        pawsh_plugin_sftp::settings_tab::render_settings_tab(&cfg, &view, &sink),
                    ));
                }

                #[cfg(feature = "plugin-ssh")]
                {
                    let latency = pawsh_plugin_ssh::SshLatencySettings {
                        enabled: true,
                        ..pawsh_plugin_ssh::SshLatencySettings::default()
                    };
                    let reconnect = pawsh_plugin_ssh::pawsh_ssh::ReconnectPolicy::default();
                    let vault =
                        pawsh_plugin_ssh::pawsh_ssh::VaultStatus::static_default_for_platform();
                    let sync_cfg = pawsh_plugin_ssh::SshConfigSyncSettings::default();
                    let sync_status = pawsh_plugin_ssh::SshConfigSyncStatus::default();
                    col = col.child(probe(
                        Rc::clone(&self.ssh_bounds),
                        pawsh_plugin_ssh::settings_tab::render_ssh_settings_tab(
                            pawsh_plugin_ssh::SshCredentialSettings::default(),
                            &vault,
                            &[],
                            &reconnect,
                            latency,
                            &sync_cfg,
                            &sync_status,
                            &view,
                            &sink,
                        ),
                    ));
                }

                div().w(px(self.content_w)).child(col)
            }
        }

        #[cfg(feature = "plugin-sftp")]
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_sftp::PLUGIN_ID),
            pawsh_plugin_sftp::SFTP_BUNDLES,
        );
        #[cfg(feature = "plugin-ssh")]
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );

        let log_dir = temp_config_dir("term-sftp-ssh");
        for (theme_name, base_theme) in make_all_themes() {
            for compact in [false, true] {
                for ui_scale in [1.0_f32, 1.25_f32] {
                    let theme =
                        Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                    for locale in [Locale::En, Locale::ZhCn] {
                        let measure = |cx: &mut TestAppContext, content_w: f32| {
                            let terminal_bounds = Rc::new(RefCell::new(None));
                            #[cfg(feature = "plugin-sftp")]
                            let sftp_bounds = Rc::new(RefCell::new(None));
                            #[cfg(feature = "plugin-ssh")]
                            let ssh_bounds = Rc::new(RefCell::new(None));

                            let win = cx.open_window(size(px(content_w + 40.0), px(4000.0)), {
                                let theme = Arc::clone(&theme);
                                let log_dir = log_dir.clone();
                                let tb = Rc::clone(&terminal_bounds);
                                #[cfg(feature = "plugin-sftp")]
                                let sfb = Rc::clone(&sftp_bounds);
                                #[cfg(feature = "plugin-ssh")]
                                let sshb = Rc::clone(&ssh_bounds);
                                move |_, _| SettingsAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    content_w,
                                    #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
                                    commands: CommandRegistry::new(),
                                    #[cfg(any(feature = "plugin-sftp", feature = "plugin-ssh"))]
                                    services: ServiceRegistry::new(),
                                    profiles: LocalProfileCatalog::default(),
                                    log_dir,
                                    terminal_bounds: tb,
                                    #[cfg(feature = "plugin-sftp")]
                                    sftp_bounds: sfb,
                                    #[cfg(feature = "plugin-ssh")]
                                    ssh_bounds: sshb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw audited settings sections");

                            let tb = terminal_bounds.borrow().expect("terminal bounds");
                            assert!(
                                f32::from(tb.size.width) <= content_w + 1.0
                                    && f32::from(tb.size.height) >= 800.0,
                                "[terminal {theme_name} compact={compact} scale={ui_scale} {locale:?} w={content_w}] bounds={:?}",
                                tb.size
                            );

                            #[cfg(feature = "plugin-ssh")]
                            {
                                let b = ssh_bounds.borrow().expect("ssh bounds");
                                assert!(
                                    f32::from(b.size.width) <= content_w + 1.0
                                        && f32::from(b.size.height) >= 300.0
                                        && f32::from(b.size.height) <= 2200.0 * ui_scale,
                                    "[ssh {theme_name} compact={compact} scale={ui_scale} {locale:?} w={content_w}] bounds={:?}",
                                    b.size
                                );
                            }

                            #[cfg(feature = "plugin-sftp")]
                            {
                                let b = sftp_bounds.borrow().expect("sftp bounds");
                                assert!(
                                    f32::from(b.size.width) <= content_w + 1.0
                                        && f32::from(b.size.height) >= 240.0,
                                    "[sftp {theme_name} compact={compact} scale={ui_scale} {locale:?} w={content_w}] bounds={:?}",
                                    b.size
                                );
                                f32::from(b.size.height)
                            }
                            #[cfg(not(feature = "plugin-sftp"))]
                            {
                                0.0_f32
                            }
                        };

                        let narrow_sftp_h = measure(cx, 380.0);
                        let wide_sftp_h = measure(cx, 620.0);
                        #[cfg(feature = "plugin-sftp")]
                        assert!(
                            narrow_sftp_h + 0.5 >= wide_sftp_h,
                            "[sftp {theme_name} compact={compact} scale={ui_scale} {locale:?}] narrow SFTP card should fit or wrap subtitles without clipping: narrow={narrow_sftp_h:.1} wide={wide_sftp_h:.1}"
                        );
                        #[cfg(not(feature = "plugin-sftp"))]
                        let _ = (narrow_sftp_h, wide_sftp_h);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&log_dir);
    }

    #[gpui_kit::test]
    fn audited_plugin_settings_tabs_fit_and_themes_gallery_never_inflates_blank_space(
        cx: &mut TestAppContext,
    ) {
        struct PluginTabScrollHarness {
            tab_id: String,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            content_w: f32,
            ui_ext: Rc<RefCell<UiExtensionRegistry>>,
            plugin_descriptors: Vec<PluginDescriptor>,
            term_cfg: TerminalSettings,
            ui_cfg: UiSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            tab_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PluginTabScrollHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &self.term_cfg,
                    active_sessions_display: self.ui_cfg.active_sessions_display,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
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
                    viewport_size: size(px(self.content_w + 260.0), px(760.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(self.tab_id.as_str()),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &self.plugin_descriptors,
                    services: &self.services,
                };

                let rendered = self
                    .ui_ext
                    .borrow()
                    .render_settings_tab(&self.tab_id, &view, &sink)
                    .expect("registered plugin settings tab must render");
                let tb = Rc::clone(&self.tab_bounds);

                // Mirror the exact Preferences modal right-pane scroll viewport:
                // an outer `overflow_y_scroll()` container holding the full-width tab content.
                div()
                    .id("prefs-audit-scroll-viewport")
                    .w(px(self.content_w))
                    .h(px(720.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .min_w(px(0.0))
                            .child(rendered)
                            .child(
                                canvas(
                                    move |bounds, _, _| *tb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        let cfg_dir = temp_config_dir("plugin-tabs");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&cfg_dir);
        if domain_plugins.is_empty() {
            let _ = std::fs::remove_dir_all(&cfg_dir);
            return;
        }
        let plugin_ids: Vec<_> = domain_plugins.iter().map(|p| p.manifest().id).collect();
        let plugin_descriptors: Vec<PluginDescriptor> = domain_plugins
            .iter()
            .map(|p| PluginDescriptor {
                manifest: p.manifest(),
                state: PluginState::Active,
                enabled: true,
                fault_reason: None,
            })
            .collect();
        let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
        {
            let mut reg = ui_ext.borrow_mut();
            for p in ui_plugins {
                reg.register(p);
            }
        }

        let themes = make_all_themes();
        let tab_bounds = Rc::new(RefCell::new(None));
        let win = cx.open_window(size(px(660.0), px(760.0)), {
            let ui_ext = Rc::clone(&ui_ext);
            let tb = Rc::clone(&tab_bounds);
            let default_theme = Arc::clone(&themes[0].1);
            let cfg_dir = cfg_dir.clone();
            move |window, cx| {
                let mut reg = ui_ext.borrow_mut();
                for pid in &plugin_ids {
                    let _ = reg.activate(pid, None, &cfg_dir, window, cx);
                }
                drop(reg);
                PluginTabScrollHarness {
                    tab_id: "themes".to_string(),
                    locale: Locale::En,
                    theme: default_theme,
                    ui_scale: 1.0,
                    content_w: 620.0,
                    ui_ext,
                    plugin_descriptors,
                    term_cfg: TerminalSettings::default(),
                    ui_cfg: UiSettings::default(),
                    commands: CommandRegistry::new(),
                    services: ServiceRegistry::new(),
                    tab_bounds: tb,
                }
            }
        });

        let tab_ids: Vec<String> = ui_ext
            .borrow()
            .settings_tabs()
            .iter()
            .map(|t| t.id.clone())
            .filter(|id| id != "ai")
            .collect();
        assert!(
            tab_ids.len() >= 10,
            "expected at least 10 built-in plugin settings tabs, got {}",
            tab_ids.len()
        );

        let dark_base = Arc::clone(&themes[0].1);
        let light_base = Arc::clone(&themes[1].1);
        for (theme_name, base_theme) in [("dark-acrylic", dark_base), ("light-opaque", light_base)]
        {
            for compact in [false, true] {
                for ui_scale in [1.0_f32, 1.25_f32] {
                    let theme =
                        Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                    for locale in [Locale::En, Locale::ZhCn] {
                        for content_w in [420.0_f32, 620.0_f32] {
                            for tab_id in &tab_ids {
                                *tab_bounds.borrow_mut() = None;
                                win.update(cx, |view, window, cx| {
                                    view.tab_id = tab_id.clone();
                                    view.locale = locale;
                                    view.theme = Arc::clone(&theme);
                                    view.ui_scale = ui_scale;
                                    view.content_w = content_w;
                                    cx.notify();
                                    window.refresh();
                                })
                                .expect("update plugin tab harness");
                                cx.run_until_parked();
                                cx.update_window(win.into(), |_, window, cx| {
                                    window.draw(cx).clear(cx);
                                })
                                .expect("draw plugin settings tab");

                                let b = tab_bounds.borrow().unwrap_or_else(|| {
                                    panic!("missing bounds for plugin tab `{tab_id}`")
                                });
                                let w = f32::from(b.size.width);
                                let h = f32::from(b.size.height);
                                assert!(
                                    w <= content_w + 1.0 && h >= 60.0,
                                    "[tab={tab_id} {theme_name} compact={compact} scale={ui_scale} {locale:?} w={content_w}] unexpected bounds {w:.1}x{h:.1}"
                                );
                                if tab_id == "themes" {
                                    assert!(
                                        h <= 2200.0 * ui_scale,
                                        "[tab=themes {theme_name} compact={compact} scale={ui_scale} {locale:?} w={content_w}] Themes tab height inflated ({h:.1}px) — possible Taffy VirtualList blank block"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }
}
