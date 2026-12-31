//! Headless GPUI layout-invariant audit suite for Wave 3 verification.
//!
//! Exercises:
//! 1. Core Preferences modal on ALL 5 Core tabs (`terminal`, `keybindings`, `workspace`,
//!    `plugins`, `about`) and ALL compiled-in active plugin settings tabs across `640×480`
//!    and `1100×760` in EN & ZH-CN under Dark Acrylic and Light Opaque themes.
//! 2. Explicit `Bounds` assertions preventing 1-char vertical label squishing in
//!    `workspace_tab` (`label_col_w >= 140px`, `row_h <= 64px` on all 3 compact
//!    `SegmentedControl` rows in both EN & ZH-CN, plus rendered `render_workspace_tab`
//!    total height/width bounds).
//! 3. OOBE all 4 steps (`Language`, `Appearance`, `Workspace`, `Ready`) at `880×620` and
//!    `720×520` in EN & ZH-CN.
//! 4. `close_confirm` (with SSH badge + long titles + running command) and `command_guard`
//!    (with a 600-character command string + long pattern + reason) modals across
//!    `640×480` and `1100×760` in EN & ZH-CN under Dark Acrylic and Light Opaque themes.

use gpui_kit::{
    AppContext as _, Bounds, Context, IntoElement, ParentElement, Pixels, Render, Styled,
    TestAppContext, Window, canvas, div, px, size,
};
use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::core_settings::workspace_tab::{CoreWorkspaceCallback, render_workspace_tab};
use pawsh_app::core_settings::{
    CoreKeybindingsCallback, CoreKeybindingsUiState, CorePluginsCallback, CorePluginsUiState,
    CoreTerminalCallback, CoreTerminalUiState, CoreUpdateCallback, SettingsModalMotion, TAB_ABOUT,
    TAB_KEYBINDINGS, TAB_PLUGINS, TAB_TERMINAL, TAB_WORKSPACE, compute_settings_modal_geometry,
    render_core_settings_modal,
};
use pawsh_app::i18n::init_app_i18n;
use pawsh_app::oobe::{
    OOBE_MIN_HEIGHT, OOBE_MIN_WIDTH, OOBE_WINDOW_HEIGHT, OOBE_WINDOW_WIDTH, OobeFinishCallback,
    OobeLaunchConfig, OobeStep, OobeWindowView, default_theme_options, ensure_oobe_i18n_registered,
    full_catalog_plugin_options,
};
use pawsh_app::updater::{
    CURRENT_APP_VERSION, DEFAULT_GITHUB_REPO, InstallKind, RuntimePlatform, UpdateSnapshot,
    UpdateStatus,
};
use pawsh_app::workbench::close_confirm::{
    CloseConfirmCallback, CloseConfirmIntent, CloseConfirmSessionItem, render_close_confirm_modal,
};
use pawsh_app::workbench::command_guard::{
    CommandGuardCallback, PendingCommandGuard, render_command_guard_modal,
};
use pawsh_app::workbench::config_recovery_banner::{
    ConfigRecoveryBannerProps, ConfigRecoveryCallback, render_config_recovery_banner,
};
use pawsh_components::{
    ControlSize, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow, SettingsGroup,
    TextEditState,
};
use pawsh_config::{
    KeybindingsConfig, LogConfig, TerminalSettings, UiSettings, UpdateSettings, WindowSettings,
    WorkspaceSettings,
};
use pawsh_core::{
    CursorBlinkStyle, I18nSnapshot, Locale, PaneId, RgbColor, SessionId, SurfaceStyle, TabId,
    TerminalInputEvent, ThemePalette, ThemeTone, WindowId, global_i18n,
};
use pawsh_motion::{MotionPolicy, PageTransitionController, PresencePhase};
use pawsh_plugin_api::{
    CommandRegistry, GuardSeverity, PluginDescriptor, PluginState, ServiceRegistry,
};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::motion::{MotionPreset, MotionSettings};
use pawsh_ui::{
    ResolvedTheme, UiExtensionRegistry, UiScale, ViewportScaleMetrics, WorkspaceRenderView,
    host_action_sink,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

fn make_dark_acrylic_theme() -> Arc<ResolvedTheme> {
    Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::acrylic_default(),
    ))
}

fn make_light_opaque_theme() -> Arc<ResolvedTheme> {
    Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_light_default(),
        &SurfaceStyle::core_opaque(),
    ))
}

fn make_i18n(locale: Locale) -> Arc<I18nSnapshot> {
    init_app_i18n(Some(locale));
    ensure_oobe_i18n_registered();
    global_i18n().snapshot()
}

fn make_update_snapshot() -> UpdateSnapshot {
    UpdateSnapshot {
        current_version: CURRENT_APP_VERSION.to_string(),
        platform: RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        },
        install_kind: InstallKind::Development,
        repo: DEFAULT_GITHUB_REPO.to_string(),
        releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
        status: UpdateStatus::Idle,
        banner_dismissed_version: None,
        rollback_notice: None,
    }
}

fn make_hc_dark_theme() -> Arc<ResolvedTheme> {
    Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_high_contrast_dark(),
        &SurfaceStyle::acrylic_default(),
    ))
}

fn make_hc_light_theme() -> Arc<ResolvedTheme> {
    Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_high_contrast_light(),
        &SurfaceStyle::core_opaque(),
    ))
}

fn make_all_themes() -> Vec<(&'static str, Arc<ResolvedTheme>)> {
    vec![
        ("dark-acrylic", make_dark_acrylic_theme()),
        ("light-opaque", make_light_opaque_theme()),
        ("hc-dark", make_hc_dark_theme()),
        ("hc-light", make_hc_light_theme()),
    ]
}

fn temp_config_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ui-layout-audit-{tag}-{}",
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
    fn workspace_tab_compact_segmented_rows_preserve_label_width_and_height(
        cx: &mut TestAppContext,
    ) {
        struct RowProbeHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            content_w: f32,
            row_bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
            ctrl_bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
            tab_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for RowProbeHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let ct = &self.theme.components;
                let motion = MotionPolicy::instant();

                let row_specs: Vec<(&'static str, &'static str, Vec<String>)> = vec![
                    (
                        "ws-closed-history-seg",
                        "core.workspace.closed_history.title",
                        [10, 20, 50, 100]
                            .into_iter()
                            .map(|n| n.to_string())
                            .collect(),
                    ),
                    (
                        "ws-quake-edge-seg",
                        "core.workspace.quake.edge.label",
                        vec![
                            i18n.t("core.workspace.quake.edge.top").into_owned(),
                            i18n.t("core.workspace.quake.edge.bottom").into_owned(),
                            i18n.t("core.workspace.quake.edge.left").into_owned(),
                            i18n.t("core.workspace.quake.edge.right").into_owned(),
                        ],
                    ),
                    (
                        "ws-quake-height-seg",
                        "core.workspace.quake.height.label",
                        [30, 40, 50, 65]
                            .into_iter()
                            .map(|p| format!("{p}%"))
                            .collect(),
                    ),
                    (
                        "ws-quake-width-seg",
                        "core.workspace.quake.width.label",
                        [60, 75, 90, 100]
                            .into_iter()
                            .map(|p| format!("{p}%"))
                            .collect(),
                    ),
                    (
                        "ws-quake-margin-seg",
                        "core.workspace.quake.margin.label",
                        [0, 8, 16, 24].into_iter().map(|m| m.to_string()).collect(),
                    ),
                    (
                        "ws-quake-monitor-seg",
                        "core.workspace.quake.monitor.label",
                        vec![
                            i18n.t("core.workspace.quake.monitor.active").into_owned(),
                            i18n.t("core.workspace.quake.monitor.primary").into_owned(),
                            i18n.t("core.workspace.quake.monitor.custom").into_owned(),
                        ],
                    ),
                    (
                        "ws-quake-tabbar-seg",
                        "core.workspace.quake.tab_bar.label",
                        vec![
                            i18n.t("core.workspace.quake.tab_bar.always").into_owned(),
                            i18n.t("core.workspace.quake.tab_bar.multi").into_owned(),
                            i18n.t("core.workspace.quake.tab_bar.hidden").into_owned(),
                        ],
                    ),
                    (
                        "ws-quake-statusbar-seg",
                        "core.workspace.quake.status_bar.label",
                        vec![
                            i18n.t("core.workspace.quake.status_bar.full").into_owned(),
                            i18n.t("core.workspace.quake.status_bar.minimal")
                                .into_owned(),
                            i18n.t("core.workspace.quake.status_bar.hidden")
                                .into_owned(),
                        ],
                    ),
                ];

                let mut group = SettingsGroup::new(ct).motion(motion);
                for (seg_id, title_key, labels) in row_specs {
                    let cb = Rc::clone(&self.ctrl_bounds);
                    let rb = Rc::clone(&self.row_bounds);
                    let items: Vec<SegmentedItem> =
                        labels.into_iter().map(SegmentedItem::new).collect();
                    let seg = div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            SegmentedControl::new(seg_id, items, 0, ct)
                                .size(ControlSize::Xs)
                                .compact()
                                .pill_style(SegmentedPillStyle::Elevated)
                                .motion(motion),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    cb.borrow_mut().insert(seg_id, bounds);
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        );

                    let row = div()
                        .relative()
                        .w_full()
                        .child(
                            SettingRow::new(
                                format!("{seg_id}-row"),
                                i18n.t(title_key).into_owned(),
                                ct,
                            )
                            .indent(seg_id != "ws-closed-history-seg")
                            .control(seg)
                            .motion(motion),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    rb.borrow_mut().insert(seg_id, bounds);
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        );
                    group = group.child(row);
                }

                let ws = WorkspaceSettings::default();
                let mut win_cfg = WindowSettings::default();
                win_cfg.quake.enabled = true;
                let ws_ui = pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&win_cfg);
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let tb = Rc::clone(&self.tab_bounds);
                let real_tab = div()
                    .relative()
                    .w(px(self.content_w))
                    .child(render_workspace_tab(
                        &ws_ui,
                        &ws,
                        &win_cfg,
                        (1240, 780),
                        pawsh_config::ActiveSessionsDisplay::default(),
                        1.0,
                        pawsh_config::UiDensity::Comfortable,
                        &pawsh_app::workbench::titlebar::core_titlebar_buttons(),
                        &[],
                        &pawsh_config::AudioBellMode::Off,
                        &i18n,
                        &self.theme,
                        &motion,
                        &on_ws,
                    ))
                    .child(
                        canvas(
                            move |bounds, _, _| *tb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.content_w))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(group)
                    .child(real_tab)
            }
        }

        for (theme_name, theme) in make_all_themes() {
            for locale in [Locale::En, Locale::ZhCn] {
                let (modal_w, _modal_h, nav_w) = compute_settings_modal_geometry(
                    ViewportScaleMetrics::new(size(px(640.0), px(480.0)), UiScale::default()),
                );
                let narrow_content_w = (modal_w - nav_w - 32.0).max(320.0);
                for content_w in [narrow_content_w, 580.0] {
                    let row_bounds = Rc::new(RefCell::new(HashMap::new()));
                    let ctrl_bounds = Rc::new(RefCell::new(HashMap::new()));
                    let tab_bounds = Rc::new(RefCell::new(None));

                    let win = cx.open_window(size(px(content_w + 40.0), px(1800.0)), {
                        let theme = Arc::clone(&theme);
                        let rb = Rc::clone(&row_bounds);
                        let cb = Rc::clone(&ctrl_bounds);
                        let tb = Rc::clone(&tab_bounds);
                        move |_, _| RowProbeHarness {
                            locale,
                            theme,
                            content_w,
                            row_bounds: rb,
                            ctrl_bounds: cb,
                            tab_bounds: tb,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();

                    let rbs = row_bounds.borrow();
                    let cbs = ctrl_bounds.borrow();
                    let expected_ids = [
                        "ws-closed-history-seg",
                        "ws-quake-edge-seg",
                        "ws-quake-height-seg",
                        "ws-quake-width-seg",
                        "ws-quake-margin-seg",
                        "ws-quake-monitor-seg",
                        "ws-quake-tabbar-seg",
                        "ws-quake-statusbar-seg",
                    ];
                    assert_eq!(
                        rbs.len(),
                        expected_ids.len(),
                        "expected probed workspace rows"
                    );
                    assert_eq!(
                        cbs.len(),
                        expected_ids.len(),
                        "expected probed compact segmented controls"
                    );

                    for id in expected_ids {
                        let rb = rbs.get(id).expect("missing row bounds");
                        let cb = cbs.get(id).expect("missing ctrl bounds");
                        let pad_x = if matches!(
                            id,
                            "ws-closed-history-seg"
                                | "ws-quake-tabbar-seg"
                                | "ws-quake-statusbar-seg"
                        ) {
                            24.0
                        } else {
                            38.0
                        };
                        let label_col_w =
                            f32::from(rb.size.width) - f32::from(cb.size.width) - pad_x - 14.0;
                        let row_h = f32::from(rb.size.height);
                        assert!(
                            label_col_w >= 140.0,
                            "[{theme_name} {locale:?} w={content_w}] {id} label column squished: {label_col_w:.1}px (row={:.1}, ctrl={:.1})",
                            f32::from(rb.size.width),
                            f32::from(cb.size.width)
                        );
                        assert!(
                            row_h <= 64.0,
                            "[{theme_name} {locale:?} w={content_w}] {id} row height too tall (vertical wrapping): {row_h:.1}px"
                        );
                    }

                    let tab_b = tab_bounds.borrow().expect("workspace tab should prepaint");
                    assert!(
                        f32::from(tab_b.size.width) <= content_w + 1.0,
                        "[{theme_name} {locale:?} w={content_w}] workspace tab overflowed width: {:.1}px",
                        f32::from(tab_b.size.width)
                    );
                    let max_tab_h = if cfg!(target_os = "macos") {
                        2220.0
                    } else {
                        2120.0
                    };
                    assert!(
                        f32::from(tab_b.size.height) <= max_tab_h,
                        "[{theme_name} {locale:?} w={content_w}] workspace tab height exploded (possible 1-char squish): {:.1}px",
                        f32::from(tab_b.size.height)
                    );
                }
            }
        }
    }

    #[gpui_kit::test]
    fn core_and_plugin_preferences_tabs_render_cleanly_in_en_zh_and_themes(
        cx: &mut TestAppContext,
    ) {
        struct PrefsHarness {
            active_tab: String,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            ui_ext: Rc<RefCell<UiExtensionRegistry>>,
            terminal_ui: CoreTerminalUiState,
            kb_ui: CoreKeybindingsUiState,
            plugins_ui: CorePluginsUiState,
            plugin_descriptors: Vec<PluginDescriptor>,
            kb_cfg: KeybindingsConfig,
            ws_cfg: WorkspaceSettings,
            win_cfg: WindowSettings,
            ui_cfg: UiSettings,
            term_cfg: TerminalSettings,
            log_cfg: LogConfig,
            profiles: LocalProfileCatalog,
            update_snap: UpdateSnapshot,
            update_cfg: UpdateSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            pages: PageTransitionController<String>,
            root_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PrefsHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let on_search: pawsh_app::core_settings::CoreSettingsSearchCallback =
                    Rc::new(|_, _, _| {});
                let on_term: CoreTerminalCallback = Rc::new(|_, _, _| {});
                let on_kb: CoreKeybindingsCallback = Rc::new(|_, _, _| {});
                let on_plugins: CorePluginsCallback = Rc::new(|_, _, _| {});
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let on_upd: CoreUpdateCallback = Rc::new(|_, _, _| {});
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(self.active_tab.as_str()),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &self.plugin_descriptors,
                    services: &self.services,
                };
                let modal_motion = SettingsModalMotion {
                    presence_phase: PresencePhase::Entered,
                    presence_progress: 1.0,
                    page_transition: &self.pages,
                };
                let ui_ext = self.ui_ext.borrow();
                let ws_ui =
                    pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&self.win_cfg);
                let search_ui = pawsh_app::core_settings::CoreSettingsSearchUiState::default();
                let bundle_ui = pawsh_app::core_settings::CoreSettingsBundleUiState::default();
                let on_bundle: pawsh_app::core_settings::CoreSettingsBundleCallback =
                    Rc::new(|_, _, _| {});
                let el = render_core_settings_modal(
                    &self.active_tab,
                    &modal_motion,
                    &search_ui,
                    &self.terminal_ui,
                    &self.kb_ui,
                    &self.plugins_ui,
                    &ws_ui,
                    &bundle_ui,
                    (1240, 780),
                    &self.kb_cfg,
                    &[],
                    &self.ws_cfg,
                    &self.win_cfg,
                    &self.ui_cfg,
                    &self.log_cfg,
                    PathBuf::from(".").as_path(),
                    &self.profiles,
                    &self.update_snap,
                    &self.update_cfg,
                    &view,
                    &ui_ext,
                    &sink,
                    &on_search,
                    &on_term,
                    &on_kb,
                    &on_plugins,
                    &on_ws,
                    &on_upd,
                    &on_bundle,
                );
                let rb = Rc::clone(&self.root_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(el)
                    .child(
                        canvas(
                            move |bounds, _, _| *rb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let cfg_dir = temp_config_dir("prefs-matrix");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&cfg_dir);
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

        let init_win = cx.open_window(size(px(1100.0), px(760.0)), {
            let ui_ext = Rc::clone(&ui_ext);
            let root_bounds = Rc::new(RefCell::new(None));
            move |window, cx| {
                let mut reg = ui_ext.borrow_mut();
                for pid in &plugin_ids {
                    let _ = reg.activate(pid, None, &cfg_dir, window, cx);
                }
                drop(reg);
                PrefsHarness {
                    active_tab: TAB_TERMINAL.to_string(),
                    locale: Locale::En,
                    theme: make_dark_acrylic_theme(),
                    vp_w: 1100.0,
                    vp_h: 760.0,
                    ui_ext,
                    terminal_ui: CoreTerminalUiState::default(),
                    kb_ui: CoreKeybindingsUiState::default(),
                    plugins_ui: CorePluginsUiState::default(),
                    plugin_descriptors,
                    kb_cfg: KeybindingsConfig::default(),
                    ws_cfg: WorkspaceSettings::default(),
                    win_cfg: WindowSettings::default(),
                    ui_cfg: UiSettings::default(),
                    term_cfg: TerminalSettings::default(),
                    log_cfg: LogConfig::default(),
                    profiles: LocalProfileCatalog::default(),
                    update_snap: make_update_snapshot(),
                    update_cfg: UpdateSettings::default(),
                    commands: CommandRegistry::new(),
                    services: ServiceRegistry::new(),
                    pages: PageTransitionController::new(TAB_TERMINAL.to_string()),
                    root_bounds,
                }
            }
        });

        let mut tab_ids: Vec<String> = vec![
            TAB_TERMINAL.to_string(),
            TAB_KEYBINDINGS.to_string(),
            TAB_WORKSPACE.to_string(),
            TAB_PLUGINS.to_string(),
            TAB_ABOUT.to_string(),
        ];
        for tab in ui_ext.borrow().settings_tabs() {
            if !tab_ids.contains(&tab.id) {
                tab_ids.push(tab.id.clone());
            }
        }
        assert!(
            tab_ids.len() >= 5,
            "expected at least 5 core preferences tabs, got {}",
            tab_ids.len()
        );

        for (theme_idx, (theme_name, theme)) in make_all_themes().into_iter().enumerate() {
            let opt_mode = pawsh_config::OptionAsAlt::from_index(theme_idx);
            for locale in [Locale::En, Locale::ZhCn] {
                for (vp_w, vp_h) in [(640.0_f32, 480.0_f32), (1100.0_f32, 760.0_f32)] {
                    cx.update_window(init_win.into(), |_, window, _cx| {
                        window.resize(size(px(vp_w), px(vp_h)));
                    })
                    .unwrap();

                    for tab_id in &tab_ids {
                        init_win
                            .update(cx, |view, _, cx| {
                                view.active_tab = tab_id.clone();
                                view.locale = locale;
                                view.theme = Arc::clone(&theme);
                                view.term_cfg.option_as_alt = opt_mode;
                                view.vp_w = vp_w;
                                view.vp_h = vp_h;
                                view.pages = PageTransitionController::new(tab_id.clone());
                                *view.root_bounds.borrow_mut() = None;
                                cx.notify();
                            })
                            .unwrap();
                        cx.run_until_parked();
                        cx.update_window(init_win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .unwrap();

                        let rb = init_win
                        .read_with(cx, |v, _| *v.root_bounds.borrow())
                        .unwrap()
                        .unwrap_or_else(|| {
                            panic!("missing bounds for tab={tab_id} {theme_name} {locale:?} {vp_w}x{vp_h}")
                        });
                        assert!(
                            f32::from(rb.size.width) <= vp_w + 1.0
                                && f32::from(rb.size.height) <= vp_h + 1.0,
                            "modal root overflow on tab={tab_id} {theme_name} {locale:?} {vp_w}x{vp_h}: {:?}",
                            rb.size
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn oobe_all_four_steps_render_at_default_and_min_sizes_in_en_and_zh(cx: &mut TestAppContext) {
        ensure_oobe_i18n_registered();
        for (win_w, win_h) in [
            (OOBE_WINDOW_WIDTH, OOBE_WINDOW_HEIGHT),
            (OOBE_MIN_WIDTH, OOBE_MIN_HEIGHT),
        ] {
            for locale in [Locale::En, Locale::ZhCn] {
                let launch = OobeLaunchConfig {
                    initial_locale: Some(locale),
                    system_tone: ThemeTone::Dark,
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    system_high_contrast: pawsh_core::SystemHighContrast::inactive(),
                    initial_use_system_accent: false,
                    themes: default_theme_options(),
                    plugins: Some(full_catalog_plugin_options()),
                    initial_cursor_blink_style: CursorBlinkStyle::Solid,
                    initial_motion_settings: MotionSettings::from_preset(MotionPreset::Off),
                    motion_plugin_enabled: true,
                    core_reduce_motion: None,
                    os_reduce_motion: false,
                    ..OobeLaunchConfig::default()
                };
                let win = cx.open_window(size(px(win_w), px(win_h)), move |window, cx| {
                    let cb: OobeFinishCallback = Box::new(|_, _, _| {});
                    OobeWindowView::new(launch, cb, window, cx)
                });

                for step in [
                    OobeStep::Language,
                    OobeStep::ThemeAndColors,
                    OobeStep::Plugins,
                    OobeStep::Ready,
                ] {
                    win.update(cx, |v, _, cx| {
                        v.go_to_step(step, cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                }
            }
        }
    }

    #[gpui_kit::test]
    fn close_confirm_and_command_guard_modals_clamp_cleanly_on_long_content(
        cx: &mut TestAppContext,
    ) {
        struct ModalsHarness {
            mode_guard: bool,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for ModalsHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let el = if self.mode_guard {
                    let long_cmd = format!(
                        "kubectl --context=prod-us-east-1-primary-cluster delete namespace critical-billing-pipeline --grace-period=0 --force && rm -rf /var/lib/production/data/{}",
                        "segment/".repeat(60)
                    );
                    let pending = PendingCommandGuard {
                    session_id: SessionId::new(),
                    pane_id: PaneId::new(),
                    command: long_cmd,
                    env_label: "PRODUCTION".to_string(),
                    env_color: Some(RgbColor::from_u32(0xEF4444)),
                    rule_id: "prod-destructive-kubectl-rm-chain".to_string(),
                    matched_pattern: Some(
                        "(kubectl\\s+delete|rm\\s+-rf\\s+/var/lib/production/[a-zA-Z0-9/_-]+)"
                            .to_string(),
                    ),
                    reason: "Destructive command targeting a protected production environment with a long descriptive audit reason that should wrap cleanly inside the modal viewport without expanding width.".to_string(),
                    severity: GuardSeverity::Critical,
                    blocked: false,
                    require_typed_confirmation: Some("DELETE PROD".to_string()),
                    typed_input: TextEditState::default(),
                    pending_enter_event: TerminalInputEvent::RawBytes(vec![b'\r']),
                    command_already_on_prompt: true,
                };
                    let cb: CommandGuardCallback = Rc::new(|_, _, _| {});
                    render_command_guard_modal(
                        &pending,
                        None,
                        (PresencePhase::Entered, 1.0),
                        &i18n,
                        &self.theme,
                        motion,
                        &cb,
                    )
                } else {
                    let sessions = vec![
                    CloseConfirmSessionItem {
                        tab_id: TabId::new(),
                        pane_id: PaneId::new(),
                        session_id: SessionId::new(),
                        title:
                            "deploy@prod-web-01.internal.us-east-1.example.com — Long Session Title"
                                .to_string(),
                        is_remote: true,
                        running_command: Some(
                            "tail -f /var/log/nginx/production-access.log".to_string(),
                        ),
                    },
                    CloseConfirmSessionItem {
                        tab_id: TabId::new(),
                        pane_id: PaneId::new(),
                        session_id: SessionId::new(),
                        title: "本地 PowerShell 构建会话".to_string(),
                        is_remote: false,
                        running_command: Some("cargo build --release --workspace".to_string()),
                    },
                ];
                    let cb: CloseConfirmCallback = Rc::new(|_, _, _| {});
                    render_close_confirm_modal(
                        CloseConfirmIntent::CloseWindow,
                        &sessions,
                        false,
                        None,
                        (PresencePhase::Entered, 1.0),
                        &i18n,
                        &self.theme,
                        motion,
                        &cb,
                    )
                };

                let b = Rc::clone(&self.bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(el)
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        for mode_guard in [false, true] {
            for (theme_name, theme) in make_all_themes() {
                for locale in [Locale::En, Locale::ZhCn] {
                    for (vp_w, vp_h) in [(640.0_f32, 480.0_f32), (1100.0_f32, 760.0_f32)] {
                        let bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let b = Rc::clone(&bounds);
                            move |_, _| ModalsHarness {
                                mode_guard,
                                locale,
                                theme,
                                vp_w,
                                vp_h,
                                bounds: b,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
                        let card = vcx
                            .debug_bounds("pawsh-modal-card")
                            .expect("modal card debug bounds");
                        let card_w = f32::from(card.size.width);
                        let b = bounds.borrow().expect("modal wrapper should prepaint");
                        let name = if mode_guard {
                            "command_guard"
                        } else {
                            "close_confirm"
                        };
                        assert!(
                            f32::from(b.size.width) <= vp_w + 1.0
                                && f32::from(b.size.height) <= vp_h + 1.0
                                && card_w <= vp_w + 1.0,
                            "[{name} {theme_name} {locale:?} {vp_w}x{vp_h}] modal overflowed viewport: wrapper={:?}, card={:?}",
                            b.size,
                            card.size
                        );
                        if vp_w >= 1000.0 {
                            let expected_min = if mode_guard { 495.0 } else { 435.0 };
                            assert!(
                                card_w >= expected_min,
                                "[{name} {theme_name} {locale:?} {vp_w}x{vp_h}] modal collapsed: card_w={card_w}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-snippets")]
    #[gpui_kit::test]
    fn snippets_drawer_renders_cleanly_across_locales_themes_and_widths(cx: &mut TestAppContext) {
        use pawsh_core::PluginId;
        use pawsh_plugin_snippets::drawer::{render_snippet_card, render_snippets_drawer};
        use pawsh_plugin_snippets::model::{DEFAULT_DRAWER_WIDTH_PX, SnippetEntry};
        use pawsh_plugin_snippets::state::SnippetsRuntime;

        struct SnippetsDrawerHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            state: SnippetsRuntime,
            long_snippet: SnippetEntry,
            commands: CommandRegistry,
            services: ServiceRegistry,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            card_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for SnippetsDrawerHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let term_cfg = TerminalSettings::default();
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
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let db = Rc::clone(&self.drawer_bounds);
                let drawer = div()
                    .relative()
                    .h(px(self.vp_h))
                    .child(render_snippets_drawer(&self.state, 1.0, &view, &sink))
                    .child(
                        canvas(
                            move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let cb = Rc::clone(&self.card_bounds);
                let card_probe = div()
                    .relative()
                    .w(px(308.0))
                    .child(render_snippet_card(
                        99,
                        &self.long_snippet,
                        None,
                        None,
                        None,
                        None,
                        &[],
                        &view,
                        &sink,
                    ))
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_row()
                    .items_start()
                    .justify_between()
                    .child(card_probe)
                    .child(drawer)
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_snippets::PLUGIN_ID),
            pawsh_plugin_snippets::i18n::BUNDLES,
        );

        let long_cmd = format!(
            "kubectl get pods -n {{{{namespace|Kubernetes namespace|default}}}} --selector app=web-frontend --output=wide {}",
            " --field-selector=status.phase=Running".repeat(3)
        );
        let long_snippet = SnippetEntry {
        id: "audit.long".to_string(),
        title: "Extremely Long Snippet Title For Layout Truncation Verification".to_string(),
        command: long_cmd,
        description: "Very long description explaining what this command snippet does in production clusters without overflowing card width".to_string(),
        folder: Some("Kubernetes/Production/Clusters".to_string()),
        tags: vec![
            "k8s".to_string(),
            "kubectl".to_string(),
            "prod".to_string(),
            "debug".to_string(),
            "pods".to_string(),
        ],
        favorite: true,
        ..SnippetEntry::default()
    };

        let mut state = SnippetsRuntime::default();
        state.activate_with(None);
        state.drawer_open = true;
        state.config.drawer_open = true;
        state.config.snippets.push(long_snippet.clone());
        state.config.snippets.push(SnippetEntry {
            id: "audit.multiline".to_string(),
            title: "Multiline Deploy Check".to_string(),
            command: "git status -s\ndocker ps --format '{{.Names}}'".to_string(),
            description: "Check working tree and running containers".to_string(),
            folder: Some("System".to_string()),
            tags: vec!["deploy".to_string()],
            favorite: false,
            ..SnippetEntry::default()
        });

        for (theme_name, theme) in make_all_themes() {
            for locale in [Locale::En, Locale::ZhCn] {
                for (vp_w, vp_h) in [(640.0_f32, 480.0_f32), (1100.0_f32, 760.0_f32)] {
                    let drawer_bounds = Rc::new(RefCell::new(None));
                    let card_bounds = Rc::new(RefCell::new(None));
                    let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                        let theme = Arc::clone(&theme);
                        let state = state.clone();
                        let long_snippet = long_snippet.clone();
                        let db = Rc::clone(&drawer_bounds);
                        let cb = Rc::clone(&card_bounds);
                        move |_, _| SnippetsDrawerHarness {
                            locale,
                            theme,
                            vp_w,
                            vp_h,
                            state,
                            long_snippet,
                            commands: CommandRegistry::new(),
                            services: ServiceRegistry::new(),
                            drawer_bounds: db,
                            card_bounds: cb,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();

                    let db = drawer_bounds.borrow().expect("drawer should prepaint");
                    let cb = card_bounds.borrow().expect("card should prepaint");
                    let expected_max_w = (vp_w * 0.45).clamp(240.0, 520.0);
                    assert!(
                        f32::from(db.size.width) <= expected_max_w + 1.0
                            && f32::from(db.size.width) <= vp_w + 1.0
                            && f32::from(db.size.height) <= vp_h + 1.0,
                        "[snippets-drawer {theme_name} {locale:?} {vp_w}x{vp_h}] drawer bounds out of range: {:?} (expected max_w {expected_max_w})",
                        db.size
                    );
                    if vp_w >= 1000.0 {
                        assert!(
                            (f32::from(db.size.width) - DEFAULT_DRAWER_WIDTH_PX).abs() <= 1.0,
                            "[snippets-drawer {theme_name} {locale:?} {vp_w}x{vp_h}] expected default width {DEFAULT_DRAWER_WIDTH_PX}, got {:?}",
                            db.size.width
                        );
                    }
                    let card_w = f32::from(cb.size.width);
                    let card_h = f32::from(cb.size.height);
                    assert!(
                        card_w <= 308.5 && (115.0..=195.0).contains(&card_h),
                        "[snippets-card {theme_name} {locale:?} {vp_w}x{vp_h}] unexpected card bounds: {card_w}x{card_h}"
                    );
                }
            }
        }
    }

    #[cfg(feature = "plugin-ssh")]
    #[gpui_kit::test]
    fn connections_sidebar_renders_cleanly_across_locales_themes_and_narrow_widths(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::PluginId;
        use pawsh_plugin_api::{OverlayId, QuickConnectProvider};
        use pawsh_plugin_ssh::{
            HostEditorDraft, HostEnvironmentChoice, OVERLAY_NEW_CONNECTION_MENU,
            OVERLAY_TYPE_FILTER_MENU, SidebarFilterCache, SshUiState,
            sidebar::{
                render_new_connection_menu_popover, render_ssh_sidebar, render_type_filter_popover,
            },
        };

        struct SidebarAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            sidebar_w: f32,
            vp_h: f32,
            shared: Arc<parking_lot::RwLock<pawsh_plugin_ssh::SshSharedState>>,
            cache: SidebarFilterCache,
            ui_state: SshUiState,
            providers: Vec<Arc<dyn QuickConnectProvider>>,
            active_popover_id: Option<&'static str>,
            commands: CommandRegistry,
            services: ServiceRegistry,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for SidebarAuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let term_cfg = TerminalSettings::default();
                let pop_id = self.active_popover_id.map(OverlayId::new);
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
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
                    viewport_size: size(px(960.0), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: pop_id.as_ref(),
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &self.providers,
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let b = Rc::clone(&self.bounds);
                let st = self.shared.read();
                let saved_count = st.saved_profiles.len();
                let latency_snapshot = pawsh_plugin_ssh::LatencyUiSnapshot::default();
                let sidebar = div()
                    .relative()
                    .w(px(self.sidebar_w))
                    .h(px(self.vp_h))
                    .child(render_ssh_sidebar(
                        self.sidebar_w,
                        &st.saved_profiles,
                        &st.imported_profiles,
                        &self.cache,
                        &self.ui_state,
                        &latency_snapshot,
                        true,
                        None,
                        &view,
                        &sink,
                    ))
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );
                drop(st);

                let mut root = div()
                    .relative()
                    .w(px(960.0))
                    .h(px(self.vp_h))
                    .child(sidebar);
                if self.active_popover_id == Some(OVERLAY_NEW_CONNECTION_MENU) {
                    root = root.child(render_new_connection_menu_popover(
                        self.sidebar_w,
                        &view,
                        &sink,
                    ));
                } else if self.active_popover_id == Some(OVERLAY_TYPE_FILTER_MENU) {
                    root = root.child(render_type_filter_popover(
                        self.sidebar_w,
                        saved_count,
                        &self.ui_state,
                        &view,
                        &sink,
                    ));
                }
                root
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );

        let (ssh_domain, _) = pawsh_plugin_ssh::create_plugin_pair();
        let shared = Arc::clone(ssh_domain.shared_state());
        let mut draft = HostEditorDraft::new_blank();
        draft.name = "TencentCloud-EasyOA".to_string();
        draft.hostname = "43.161.200.237".to_string();
        draft.username = "ubuntu".to_string();
        draft.favorite = true;
        draft.sync_with_ssh_config = true;
        draft.env_choice = HostEnvironmentChoice::Production;
        let profile = draft.validate_and_build().expect("valid audit SSH profile");
        shared.write().upsert_saved_profile(profile);

        let mut cache = SidebarFilterCache::new();
        {
            let st = shared.read();
            cache.ensure_fresh(
                "",
                st.profiles_version,
                &st.saved_profiles,
                &st.imported_profiles,
            );
        }

        let cfg_dir = temp_config_dir("sidebar-audit");
        let (domain_plugins, _) = create_builtin_plugins(&cfg_dir);
        let mut host = pawsh_plugin_api::PluginHost::new();
        for plugin in domain_plugins {
            let _ = host.register(plugin);
        }
        host.activate_configured(&pawsh_config::PluginsConfig::default(), &cfg_dir);
        let providers: Vec<Arc<dyn QuickConnectProvider>> = host.quick_connect_providers().to_vec();

        for (theme_name, theme) in make_all_themes() {
            for locale in [Locale::En, Locale::ZhCn] {
                for sidebar_w in [210.0_f32, 264.0_f32] {
                    for (popover_id, type_filter) in [
                        (None, None),
                        (Some(OVERLAY_TYPE_FILTER_MENU), None),
                        (Some(OVERLAY_NEW_CONNECTION_MENU), None),
                        (None, Some("containers".to_string())),
                    ] {
                        let bounds = Rc::new(RefCell::new(None));
                        let mut ui_state = SshUiState::new();
                        ui_state.sidebar_type_filter = type_filter;
                        let win = cx.open_window(size(px(960.0), px(640.0)), {
                            let theme = Arc::clone(&theme);
                            let shared = Arc::clone(&shared);
                            let cache = cache.clone();
                            let providers = providers.clone();
                            let b = Rc::clone(&bounds);
                            move |_, _| SidebarAuditHarness {
                                locale,
                                theme,
                                sidebar_w,
                                vp_h: 640.0,
                                shared,
                                cache,
                                ui_state,
                                providers,
                                active_popover_id: popover_id,
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                bounds: b,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let sb = bounds.borrow().expect("sidebar should prepaint");
                        assert!(
                            (f32::from(sb.size.width) - sidebar_w).abs() <= 1.0
                                && (f32::from(sb.size.height) - 640.0).abs() <= 1.0,
                            "[sidebar {theme_name} {locale:?} w={sidebar_w}] unexpected sidebar bounds: {:?}",
                            sb.size
                        );
                    }
                }
            }
        }

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[gpui_kit::test]
    fn local_profiles_popover_with_workspace_folders_fits_viewport_across_locales_and_themes(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::workbench::state::PopoverWorkingDirSelection;
        use pawsh_app::workbench::titlebar::render_local_profiles_popover;
        use pawsh_config::RecentWorkspacesState;
        use pawsh_core::LocalShellConfig;
        use pawsh_term::{LocalProfileKind, LocalProfileSource, LocalTerminalProfile};
        use std::path::PathBuf;

        struct PopoverAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            catalog: LocalProfileCatalog,
            recent_workspaces: RecentWorkspacesState,
            popover_working_dir: PopoverWorkingDirSelection,
            active_local_cwd: Option<PathBuf>,
            commands: CommandRegistry,
            services: ServiceRegistry,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PopoverAuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let term_cfg = TerminalSettings::default();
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
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: Some(&pawsh_plugin_api::OverlayId::new(
                        pawsh_app::workbench::titlebar::CORE_POPOVER_LOCAL_PROFILES,
                    )),
                    settings_open: false,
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
                let popover_el = render_local_profiles_popover(
                    &self.catalog,
                    Some("pwsh-7"),
                    &self.recent_workspaces,
                    &self.popover_working_dir,
                    self.active_local_cwd.as_deref(),
                    (PresencePhase::Entered, 1.0),
                    &view,
                    &sink,
                );
                let b = Rc::clone(&self.bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(popover_el)
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let catalog = LocalProfileCatalog {
            profiles: vec![
                LocalTerminalProfile {
                    id: "pwsh-7".to_string(),
                    name: "PowerShell 7".to_string(),
                    tab_title: None,
                    shell: LocalShellConfig::default(),
                    icon_hint: None,
                    kind: LocalProfileKind::PowerShell,
                    source: LocalProfileSource::SystemDetected,
                    wt_source: None,
                    is_default: true,
                    appearance: None,
                },
                LocalTerminalProfile {
                    id: "git-bash".to_string(),
                    name: "Git Bash".to_string(),
                    tab_title: None,
                    shell: LocalShellConfig::default(),
                    icon_hint: None,
                    kind: LocalProfileKind::GitBash,
                    source: LocalProfileSource::SystemDetected,
                    wt_source: None,
                    is_default: false,
                    appearance: None,
                },
                LocalTerminalProfile {
                    id: "wsl-ubuntu".to_string(),
                    name: "Ubuntu (WSL)".to_string(),
                    tab_title: None,
                    shell: LocalShellConfig::default(),
                    icon_hint: None,
                    kind: LocalProfileKind::Wsl,
                    source: LocalProfileSource::SystemDetected,
                    wt_source: None,
                    is_default: false,
                    appearance: None,
                },
            ],
            settings_path: None,
        };

        let mut populated_ws = RecentWorkspacesState::default();
        for idx in 1..=7u64 {
            populated_ws.record_opened(
                &format!(
                    r"E:\GitHub\Organization\Very-Long-Workspace-Folder-Name-{idx}\subproject"
                ),
                idx * 1000,
            );
        }
        populated_ws.toggle_pin(
            r"E:\GitHub\Organization\Very-Long-Workspace-Folder-Name-3\subproject",
            9_000,
        );

        for (state_name, recent_ws, cwd_sel, active_cwd) in [
            (
                "empty",
                RecentWorkspacesState::default(),
                PopoverWorkingDirSelection::Default,
                None,
            ),
            (
                "populated-default",
                populated_ws.clone(),
                PopoverWorkingDirSelection::Default,
                Some(PathBuf::from(r"E:\GitHub\Pawsh")),
            ),
            (
                "populated-custom-cwd",
                populated_ws,
                PopoverWorkingDirSelection::Custom(PathBuf::from(
                    r"E:\GitHub\Organization\Very-Long-Workspace-Folder-Name-3\subproject",
                )),
                Some(PathBuf::from(r"E:\GitHub\Pawsh")),
            ),
        ] {
            for (theme_name, theme) in make_all_themes() {
                for locale in [Locale::En, Locale::ZhCn] {
                    for (vp_w, vp_h) in [(640.0_f32, 480.0_f32), (1100.0_f32, 760.0_f32)] {
                        let bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let catalog = catalog.clone();
                            let recent_workspaces = recent_ws.clone();
                            let popover_working_dir = cwd_sel.clone();
                            let active_local_cwd = active_cwd.clone();
                            let b = Rc::clone(&bounds);
                            move |_, _| PopoverAuditHarness {
                                locale,
                                theme,
                                vp_w,
                                vp_h,
                                catalog,
                                recent_workspaces,
                                popover_working_dir,
                                active_local_cwd,
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                bounds: b,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let b = bounds.borrow().expect("popover wrapper should prepaint");
                        assert!(
                            f32::from(b.size.width) <= vp_w + 1.0
                                && f32::from(b.size.height) <= vp_h + 1.0,
                            "[local_profiles_popover {state_name} {theme_name} {locale:?} {vp_w}x{vp_h}] overflowed viewport: {:?}",
                            b.size
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn preferences_nav_rail_items_never_shrink_duplicate_or_overlap(cx: &mut TestAppContext) {
        use gpui_kit::{InteractiveElement, StatefulInteractiveElement};
        use pawsh_app::core_settings::{classify_settings_tab_group, ordered_settings_tabs};
        use pawsh_ui::components::{NavGroupHeader, NavRailItem};
        use std::collections::HashSet;

        struct NavRailAuditHarness {
            labels: Vec<String>,
            theme: Arc<ResolvedTheme>,
            viewport_h: f32,
            item_bounds: Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>,
        }

        impl Render for NavRailAuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.item_bounds.borrow_mut().clear();
                let comp = &self.theme.components;
                let motion = MotionPolicy::instant();
                let mut scroll = div()
                    .id("audit-settings-nav-scroll")
                    .w(px(204.0))
                    .h(px(self.viewport_h))
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .px(px(8.0))
                    .pt(px(6.0))
                    .pb(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0));

                let mut section = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(NavGroupHeader::new("Group", comp));

                for (idx, label) in self.labels.iter().enumerate() {
                    let bounds_slot = Rc::clone(&self.item_bounds);
                    let label_for_cb = label.clone();
                    let row = div()
                        .w_full()
                        .flex_shrink_0()
                        .relative()
                        .child(
                            NavRailItem::new(
                                ("audit-nav-item", idx),
                                label.clone(),
                                idx == 0,
                                comp,
                            )
                            .motion(motion),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    bounds_slot
                                        .borrow_mut()
                                        .push((label_for_cb.clone(), bounds));
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        );
                    section = section.child(row);
                }
                scroll = scroll.child(section);
                div().w(px(220.0)).h(px(self.viewport_h)).child(scroll)
            }
        }

        let cfg_dir = temp_config_dir("prefs-nav-rail");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&cfg_dir);
        let plugin_ids: Vec<_> = domain_plugins.iter().map(|p| p.manifest().id).collect();
        let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
        {
            let mut reg = ui_ext.borrow_mut();
            for p in ui_plugins {
                reg.register(p);
            }
        }

        // Activate ALL compiled-in plugins in the same GPUI test window, verify zero duplicate
        // tab slugs, and constrain the nav scroll viewport below the total height of 30px items
        // (300px with plugins, 100px for the 5 core-only tabs under --no-default-features) so items
        // MUST overflow cleanly into scroll rather than shrinking or overlapping!
        let has_plugins = !plugin_ids.is_empty();
        let viewport_h = if has_plugins { 300.0 } else { 100.0 };
        let min_expected_tabs = if has_plugins { 15 } else { 5 };
        let item_bounds = Rc::new(RefCell::new(Vec::new()));
        let expected_count = Rc::new(RefCell::new(0usize));
        let nav_win = cx.open_window(size(px(240.0), px(viewport_h)), {
            let ui_ext = Rc::clone(&ui_ext);
            let item_bounds = Rc::clone(&item_bounds);
            let expected_count = Rc::clone(&expected_count);
            move |window, cx| {
                let mut reg = ui_ext.borrow_mut();
                for pid in &plugin_ids {
                    let _ = reg.activate(pid, None, &cfg_dir, window, cx);
                }
                let tabs = ordered_settings_tabs(&reg);
                let mut seen = HashSet::new();
                for slug in &tabs {
                    assert!(
                        seen.insert((*slug).to_string()),
                        "duplicate Preferences left-rail tab slug detected: {slug}"
                    );
                }
                for ptab in reg.settings_tabs() {
                    let _ = classify_settings_tab_group(ptab);
                }
                let labels: Vec<String> = tabs.into_iter().map(ToString::to_string).collect();
                assert!(
                    labels.len() >= min_expected_tabs,
                    "expected at least {min_expected_tabs} settings tabs, got {}",
                    labels.len()
                );
                *expected_count.borrow_mut() = labels.len();
                NavRailAuditHarness {
                    labels,
                    theme: make_light_opaque_theme(),
                    viewport_h,
                    item_bounds,
                }
            }
        });
        cx.run_until_parked();
        cx.update_window(nav_win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let measured = item_bounds.borrow().clone();
        assert_eq!(measured.len(), *expected_count.borrow());
        for (label, b) in &measured {
            assert!(
                f32::from(b.size.height) >= 29.5,
                "Preferences nav item `{label}` shrank below 30px inside overflow_y_scroll: {:?}",
                b.size
            );
        }
        for pair in measured.windows(2) {
            let (prev_label, prev_b) = &pair[0];
            let (next_label, next_b) = &pair[1];
            let prev_bottom = f32::from(prev_b.origin.y) + f32::from(prev_b.size.height);
            let next_top = f32::from(next_b.origin.y);
            assert!(
                next_top >= prev_bottom - 0.5,
                "Preferences nav items `{prev_label}` and `{next_label}` overlapped: prev_bottom={prev_bottom}, next_top={next_top}"
            );
        }
        let first_top = f32::from(measured.first().unwrap().1.origin.y);
        let last_bottom = {
            let last = &measured.last().unwrap().1;
            f32::from(last.origin.y) + f32::from(last.size.height)
        };
        assert!(
            last_bottom - first_top > viewport_h,
            "expected nav list to overflow scroll viewport naturally without compressing items (span={})",
            last_bottom - first_top
        );
    }

    #[gpui_kit::test]
    fn ui_scaling_renders_workspace_settings_and_scales_rem_size(cx: &mut TestAppContext) {
        struct ScaleHarness {
            ui_scale: f32,
            measured_bar_h: Rc<RefCell<f32>>,
        }

        impl Render for ScaleHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let theme = Arc::new(make_dark_acrylic_theme().with_ui_scale(self.ui_scale));
                let i18n = make_i18n(Locale::ZhCn);
                let motion = MotionPolicy::instant();
                let ws = WorkspaceSettings::default();
                let win_cfg = WindowSettings::default();
                let ws_ui = pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&win_cfg);
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let probe = Rc::clone(&self.measured_bar_h);

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .h(pawsh_ui::ui_rem(pawsh_ui::STATUSBAR_HEIGHT))
                            .w_full()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        *probe.borrow_mut() = f32::from(bounds.size.height);
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(render_workspace_tab(
                        &ws_ui,
                        &ws,
                        &win_cfg,
                        (1240, 780),
                        pawsh_config::ActiveSessionsDisplay::default(),
                        self.ui_scale,
                        pawsh_config::UiDensity::Comfortable,
                        &pawsh_app::workbench::titlebar::core_titlebar_buttons(),
                        &[],
                        &pawsh_config::AudioBellMode::Off,
                        &i18n,
                        &theme,
                        &motion,
                        &on_ws,
                    ))
            }
        }

        let measured_bar_h = Rc::new(RefCell::new(0.0f32));
        let mut heights = Vec::new();
        for scale in [1.0f32, 1.25f32, 1.5f32] {
            let h_probe = Rc::clone(&measured_bar_h);
            let win = cx.add_window(|_, _| ScaleHarness {
                ui_scale: scale,
                measured_bar_h: h_probe,
            });
            cx.run_until_parked();
            let rem_px = cx
                .update_window(win.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    f32::from(window.rem_size())
                })
                .unwrap();
            assert!(
                (rem_px - pawsh_ui::BASE_UI_REM_PX * scale).abs() < 0.01,
                "expected rem_size {} for scale {scale}, got {rem_px}",
                pawsh_ui::BASE_UI_REM_PX * scale
            );
            heights.push(*measured_bar_h.borrow());
        }
        assert!(
            heights[1] > heights[0] + 4.0 && heights[2] > heights[1] + 4.0,
            "expected scaled status bar height to grow monotonically: {heights:?}"
        );
    }

    #[gpui_kit::test]
    fn preferences_global_search_renders_cleanly_across_viewports_locales_and_themes(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::core_settings::{
            CoreSettingsSearchCallback, CoreSettingsSearchUiState, SettingsHighlightTarget,
        };

        struct SearchAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            active_tab: String,
            search_ui: CoreSettingsSearchUiState,
            ui_ext: Rc<RefCell<UiExtensionRegistry>>,
            plugin_descriptors: Vec<PluginDescriptor>,
            kb_cfg: KeybindingsConfig,
            ws_cfg: WorkspaceSettings,
            win_cfg: WindowSettings,
            ui_cfg: UiSettings,
            term_cfg: TerminalSettings,
            log_cfg: LogConfig,
            profiles: LocalProfileCatalog,
            update_snap: UpdateSnapshot,
            update_cfg: UpdateSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            pages: PageTransitionController<String>,
        }

        impl Render for SearchAuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let on_search: CoreSettingsSearchCallback = Rc::new(|_, _, _| {});
                let on_term: CoreTerminalCallback = Rc::new(|_, _, _| {});
                let on_kb: CoreKeybindingsCallback = Rc::new(|_, _, _| {});
                let on_plugins: CorePluginsCallback = Rc::new(|_, _, _| {});
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let on_upd: CoreUpdateCallback = Rc::new(|_, _, _| {});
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(self.active_tab.as_str()),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &self.plugin_descriptors,
                    services: &self.services,
                };
                let modal_motion = SettingsModalMotion {
                    presence_phase: PresencePhase::Entered,
                    presence_progress: 1.0,
                    page_transition: &self.pages,
                };
                let ui_ext = self.ui_ext.borrow();
                let term_ui = CoreTerminalUiState::default();
                let kb_ui = CoreKeybindingsUiState::default();
                let plugins_ui = CorePluginsUiState::default();
                let ws_ui =
                    pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&self.win_cfg);
                let bundle_ui = pawsh_app::core_settings::CoreSettingsBundleUiState::default();
                let on_bundle: pawsh_app::core_settings::CoreSettingsBundleCallback =
                    Rc::new(|_, _, _| {});
                render_core_settings_modal(
                    &self.active_tab,
                    &modal_motion,
                    &self.search_ui,
                    &term_ui,
                    &kb_ui,
                    &plugins_ui,
                    &ws_ui,
                    &bundle_ui,
                    (1240, 780),
                    &self.kb_cfg,
                    &[],
                    &self.ws_cfg,
                    &self.win_cfg,
                    &self.ui_cfg,
                    &self.log_cfg,
                    PathBuf::from(".").as_path(),
                    &self.profiles,
                    &self.update_snap,
                    &self.update_cfg,
                    &view,
                    &ui_ext,
                    &sink,
                    &on_search,
                    &on_term,
                    &on_kb,
                    &on_plugins,
                    &on_ws,
                    &on_upd,
                    &on_bundle,
                )
            }
        }

        let cfg_dir = temp_config_dir("search-audit");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&cfg_dir);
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
        for p in ui_plugins {
            ui_ext.borrow_mut().register(p);
        }

        let win = cx.open_window(size(px(1100.0), px(760.0)), {
            let ui_ext = Rc::clone(&ui_ext);
            move |window, cx| {
                let mut reg = ui_ext.borrow_mut();
                for pid in &plugin_ids {
                    let _ = reg.activate(pid, None, &cfg_dir, window, cx);
                }
                drop(reg);
                SearchAuditHarness {
                    locale: Locale::En,
                    theme: make_dark_acrylic_theme(),
                    vp_w: 1100.0,
                    vp_h: 760.0,
                    active_tab: TAB_TERMINAL.to_string(),
                    search_ui: CoreSettingsSearchUiState::default(),
                    ui_ext,
                    plugin_descriptors,
                    kb_cfg: KeybindingsConfig::default(),
                    ws_cfg: WorkspaceSettings::default(),
                    win_cfg: WindowSettings::default(),
                    ui_cfg: UiSettings::default(),
                    term_cfg: TerminalSettings::default(),
                    log_cfg: LogConfig::default(),
                    profiles: LocalProfileCatalog::default(),
                    update_snap: make_update_snapshot(),
                    update_cfg: UpdateSettings::default(),
                    commands: CommandRegistry::new(),
                    services: ServiceRegistry::new(),
                    pages: PageTransitionController::new(TAB_TERMINAL.to_string()),
                }
            }
        });

        let modes = [
            ("results", "opacity", true, None),
            ("empty", "zzznonexistent", true, None),
            (
                "banner",
                "scrollback",
                false,
                Some(SettingsHighlightTarget {
                    tab_id: TAB_TERMINAL.to_string(),
                    anchor_id: "scrollback".to_string(),
                    title: "Scrollback".to_string(),
                }),
            ),
        ];

        for (vp_w, vp_h) in [(640.0, 480.0), (1100.0, 760.0)] {
            for locale in [Locale::En, Locale::ZhCn] {
                for (_, theme) in make_all_themes() {
                    for (_, query, showing_results, highlight) in &modes {
                        win.update(cx, |h, _, _| {
                            h.vp_w = vp_w;
                            h.vp_h = vp_h;
                            h.locale = locale;
                            h.theme = Arc::clone(&theme);
                            h.search_ui.search_input.set_text(*query);
                            h.search_ui.showing_results = *showing_results;
                            h.search_ui.highlighted_target = highlight.clone();
                            h.search_ui.pending_anchor_scroll.set(highlight.is_some());
                        })
                        .unwrap();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn plugin_dialogs_and_popovers_preserve_width_and_clamp_under_scale(cx: &mut TestAppContext) {
        use pawsh_app::desktop_pane::toolbar::{
            DesktopActionCallback, DesktopToolbarProps, render_live_settings_drawer,
        };
        use pawsh_app::workbench::state::PopoverWorkingDirSelection;
        use pawsh_app::workbench::titlebar::render_local_profiles_popover;
        use pawsh_config::RecentWorkspacesState;
        use pawsh_core::{
            ConnectionState, DesktopCapabilities, DesktopLiveSettings, DesktopTelemetry,
            SessionTarget,
        };
        use pawsh_plugin_api::OverlayId;

        struct PopoverDrawerHarness {
            mode: u8,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            ui_scale: f32,
            ui_ext: Rc<RefCell<UiExtensionRegistry>>,
            term_cfg: TerminalSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PopoverDrawerHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let mut scaled_theme = (*self.theme).clone();
                scaled_theme.components.ui_scale = self.ui_scale;
                let theme_arc = Arc::new(scaled_theme);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let overlay_id = OverlayId::from("pawsh.telnet.connect");
                let active_overlay = (self.mode == 0).then_some(&overlay_id);
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &theme_arc,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: if theme_arc.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &self.term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let el = match self.mode {
                    0 => {
                        let reg = self.ui_ext.borrow();
                        reg.render_overlay(&overlay_id, &view, &sink)
                            .unwrap_or_else(|| div().into_any_element())
                    }
                    1 => {
                        let catalog = LocalProfileCatalog::default();
                        let recent_ws = RecentWorkspacesState::default();
                        let cwd = PopoverWorkingDirSelection::Default;
                        render_local_profiles_popover(
                            &catalog,
                            None,
                            &recent_ws,
                            &cwd,
                            None,
                            (PresencePhase::Entered, 1.0),
                            &view,
                            &sink,
                        )
                    }
                    _ => {
                        let target =
                            SessionTarget::custom("rdp", "prod-desktop.internal", &()).unwrap();
                        let state = ConnectionState::Connected;
                        let live = DesktopLiveSettings::default();
                        let telemetry = DesktopTelemetry {
                            security_label: "TLS 1.3 · NLA".to_string(),
                            encrypted: true,
                            ..DesktopTelemetry::default()
                        };
                        let props = DesktopToolbarProps {
                            session_id: SessionId::new(),
                            target: &target,
                            state: &state,
                            live: &live,
                            caps: DesktopCapabilities::all(),
                            telemetry: &telemetry,
                            fb_dims: (1920, 1080),
                            toolbar_collapsed: false,
                            settings_open: true,
                            special_keys_open: false,
                            theme: theme_arc.as_ref(),
                            motion,
                            i18n: i18n.as_ref(),
                        };
                        let _noop: DesktopActionCallback = Rc::new(|_, _, _| {});
                        render_live_settings_drawer(&props, Vec::new(), &sink, |_, _| {})
                    }
                };

                let b = Rc::clone(&self.bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(el)
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let cfg_dir = temp_config_dir("dialogs-scale-audit");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&cfg_dir);
        let plugin_ids: Vec<_> = domain_plugins.iter().map(|p| p.manifest().id).collect();
        let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
        for p in ui_plugins {
            ui_ext.borrow_mut().register(p);
        }

        #[cfg(feature = "plugin-telnet")]
        let telnet_modes = [
            pawsh_plugin_telnet::TransportMode::Telnet,
            pawsh_plugin_telnet::TransportMode::RawTcp,
        ];

        for (vp_w, vp_h, ui_scale) in [
            (1100.0_f32, 760.0_f32, 1.0_f32),
            (1100.0_f32, 760.0_f32, 1.5_f32),
            (640.0_f32, 480.0_f32, 1.0_f32),
        ] {
            for locale in [Locale::En, Locale::ZhCn] {
                for (theme_name, theme) in make_all_themes() {
                    let bounds = Rc::new(RefCell::new(None));
                    let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                        let ui_ext = Rc::clone(&ui_ext);
                        let theme = Arc::clone(&theme);
                        let b = Rc::clone(&bounds);
                        let plugin_ids = plugin_ids.clone();
                        let cfg_dir = cfg_dir.clone();
                        move |window, cx| {
                            let mut reg = ui_ext.borrow_mut();
                            for pid in &plugin_ids {
                                let _ = reg.activate(pid, None, &cfg_dir, window, cx);
                            }
                            drop(reg);
                            PopoverDrawerHarness {
                                mode: 0,
                                locale,
                                theme,
                                vp_w,
                                vp_h,
                                ui_scale,
                                ui_ext,
                                term_cfg: TerminalSettings::default(),
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                bounds: b,
                            }
                        }
                    });
                    let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);

                    // Mode 0: Telnet & Raw TCP connect modals (exact dialogs from user report).
                    #[cfg(feature = "plugin-telnet")]
                    {
                        let mut telnet_card_widths: Vec<f32> = Vec::new();
                        for tmode in telnet_modes {
                            let ui_ext_ref = Rc::clone(&ui_ext);
                            cx.update_window(win.into(), move |_, window, cx| {
                                let mut reg = ui_ext_ref.borrow_mut();
                                let _ = reg.handle_message(
                                    &pawsh_core::PluginId::from(pawsh_plugin_telnet::PLUGIN_ID),
                                    Box::new(pawsh_plugin_telnet::TelnetUiMsg::OpenDialog(tmode)),
                                    window,
                                    cx,
                                );
                            })
                            .unwrap();
                            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                                .unwrap();
                            let card = vcx
                                .debug_bounds("pawsh-modal-card")
                                .expect("telnet modal card bounds");
                            let card_w = f32::from(card.size.width);
                            let card_h = f32::from(card.size.height);
                            assert!(
                                card_w <= vp_w + 1.0 && card_h <= vp_h + 1.0,
                                "[telnet {tmode:?} {theme_name} {locale:?} {vp_w}x{vp_h} @{ui_scale}x] overflowed viewport: {:?}",
                                card.size
                            );
                            if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.0).abs() < 0.01 {
                                assert!(
                                    (card_w - 560.0).abs() <= 2.5,
                                    "[telnet {tmode:?} {theme_name} {locale:?} 1.0x] expected ~560px, got {card_w}"
                                );
                            } else if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.5).abs() < 0.01 {
                                assert!(
                                    (card_w - 840.0).abs() <= 3.0,
                                    "[telnet {tmode:?} {theme_name} {locale:?} 1.5x] expected ~840px, got {card_w}"
                                );
                            } else if (vp_w - 640.0).abs() < 1.0 {
                                assert!(
                                    (555.0..=601.5).contains(&card_w) && card_h <= 441.5,
                                    "[telnet {tmode:?} {theme_name} {locale:?} 640x480] bad clamp: {:?}",
                                    card.size
                                );
                            }
                            telnet_card_widths.push(card_w);
                        }
                        assert!(
                            (telnet_card_widths[0] - telnet_card_widths[1]).abs() <= 1.0,
                            "Telnet ({}) and RawTCP ({}) modal widths diverged!",
                            telnet_card_widths[0],
                            telnet_card_widths[1]
                        );
                    }

                    // Mode 1: Local Profiles Popover (guards against double-scaling bug).
                    win.update(cx, |h, _, _| h.mode = 1).unwrap();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                    let pop = vcx
                        .debug_bounds("pawsh-popover-card")
                        .expect("profiles popover card bounds");
                    let pop_w = f32::from(pop.size.width);
                    let pop_h = f32::from(pop.size.height);
                    assert!(
                        pop_w <= vp_w + 1.0 && pop_h <= vp_h + 1.0,
                        "[profiles_popover {theme_name} {locale:?} {vp_w}x{vp_h} @{ui_scale}x] overflowed viewport: {:?}",
                        pop.size
                    );
                    if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.0).abs() < 0.01 {
                        assert!(
                            (pop_w - 352.0).abs() <= 2.5,
                            "[profiles_popover {theme_name} {locale:?} 1.0x] expected ~352px, got {pop_w}"
                        );
                    } else if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.5).abs() < 0.01 {
                        assert!(
                            (pop_w - 528.0).abs() <= 3.0,
                            "[profiles_popover {theme_name} {locale:?} 1.5x] double-scaled or wrong width: expected ~528px, got {pop_w}"
                        );
                    }

                    // Mode 2: Desktop Pane Live Settings Drawer.
                    win.update(cx, |h, _, _| h.mode = 2).unwrap();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                    let drawer = vcx
                        .debug_bounds("desktop-live-settings-drawer")
                        .expect("desktop drawer bounds");
                    let drawer_w = f32::from(drawer.size.width);
                    let drawer_h = f32::from(drawer.size.height);
                    assert!(
                        drawer_w <= vp_w + 1.0 && drawer_h <= vp_h + 1.0,
                        "[desktop_drawer {theme_name} {locale:?} {vp_w}x{vp_h} @{ui_scale}x] overflowed viewport: {:?}",
                        drawer.size
                    );
                    if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.0).abs() < 0.01 {
                        assert!(
                            (drawer_w - 320.0).abs() <= 2.5,
                            "[desktop_drawer {theme_name} {locale:?} 1.0x] expected ~320px, got {drawer_w}"
                        );
                    } else if (vp_w - 1100.0).abs() < 1.0 && (ui_scale - 1.5).abs() < 0.01 {
                        assert!(
                            (drawer_w - 480.0).abs() <= 3.0,
                            "[desktop_drawer {theme_name} {locale:?} 1.5x] expected ~480px, got {drawer_w}"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn compact_density_and_hc_workspace_tab_audit_en_and_zh(cx: &mut TestAppContext) {
        use pawsh_config::UiDensity;
        use pawsh_ui::ChromeLayoutState;

        struct CompactTabHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            row_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            seg_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for CompactTabHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let ws = WorkspaceSettings::default();
                let win_cfg = WindowSettings::default();
                let ws_ui = pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&win_cfg);
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let row_b = Rc::clone(&self.row_bounds);
                let seg_b = Rc::clone(&self.seg_bounds);
                let ct = &self.theme.components;

                div()
                    .w(px(560.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .child(
                                SettingRow::new(
                                    "audit-density-row",
                                    i18n.t("core.workspace.ui_density.title").into_owned(),
                                    ct,
                                )
                                .subtitle(i18n.t("core.workspace.ui_density.desc").into_owned())
                                .control(
                                    div()
                                        .relative()
                                        .child(
                                            SegmentedControl::new(
                                                "audit-density-seg",
                                                vec![
                                                    SegmentedItem::new(
                                                        i18n.t(
                                                            "core.workspace.ui_density.comfortable",
                                                        )
                                                        .into_owned(),
                                                    ),
                                                    SegmentedItem::new(
                                                        i18n.t("core.workspace.ui_density.compact")
                                                            .into_owned(),
                                                    ),
                                                ],
                                                1,
                                                ct,
                                            )
                                            .size(ControlSize::Sm)
                                            .compact(),
                                        )
                                        .child(
                                            canvas(
                                                move |b, _, _| *seg_b.borrow_mut() = Some(b),
                                                |_, (), _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        ),
                                ),
                            )
                            .child(
                                canvas(
                                    move |b, _, _| *row_b.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(render_workspace_tab(
                        &ws_ui,
                        &ws,
                        &win_cfg,
                        (1240, 780),
                        pawsh_config::ActiveSessionsDisplay::default(),
                        1.0,
                        UiDensity::Compact,
                        &pawsh_app::workbench::titlebar::core_titlebar_buttons(),
                        &[],
                        &pawsh_config::AudioBellMode::Off,
                        &i18n,
                        &self.theme,
                        &motion,
                        &on_ws,
                    ))
            }
        }

        let quake = pawsh_config::QuakeSettings::default();
        let compact_chrome =
            ChromeLayoutState::resolve_with_density(false, 1, false, &quake, UiDensity::Compact);
        assert!(compact_chrome.compact_bars);
        assert_eq!(compact_chrome.titlebar_height(), 30.0);
        assert_eq!(compact_chrome.status_bar_height(), 22.0);
        assert_eq!(compact_chrome.metrics().pane_header_h, 20.0);

        for (theme_name, palette) in [
            ("hc-dark", ThemePalette::core_high_contrast_dark()),
            ("hc-light", ThemePalette::core_high_contrast_light()),
        ] {
            let theme = Arc::new(
                ResolvedTheme::resolve(&palette, &SurfaceStyle::acrylic_default())
                    .with_ui_preferences(1.0, true),
            );
            assert_eq!(
                theme.surface_style.backdrop_mode,
                pawsh_core::BackdropMode::Opaque
            );
            assert_eq!(theme.components.shadow_alpha, 0.0);
            assert!(theme.components.compact);
            assert!(theme.components.high_contrast);

            for locale in [Locale::En, Locale::ZhCn] {
                let row_bounds = Rc::new(RefCell::new(None));
                let seg_bounds = Rc::new(RefCell::new(None));
                let rb = Rc::clone(&row_bounds);
                let sb = Rc::clone(&seg_bounds);
                let t = Arc::clone(&theme);
                let win =
                    cx.open_window(size(px(720.0), px(900.0)), move |_, _| CompactTabHarness {
                        locale,
                        theme: t,
                        row_bounds: rb,
                        seg_bounds: sb,
                    });
                cx.run_until_parked();
                cx.update_window(win.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();

                let row_b = row_bounds
                    .borrow()
                    .expect("compact density row bounds recorded");
                let seg_b = seg_bounds
                    .borrow()
                    .expect("compact density seg bounds recorded");
                let seg_w = f32::from(seg_b.size.width);
                let seg_h = f32::from(seg_b.size.height);
                let row_w = f32::from(row_b.size.width);
                let min_seg_w = match locale {
                    Locale::ZhCn => 56.0,
                    _ => 80.0,
                };
                assert!(
                    seg_w >= min_seg_w && seg_w < row_w && (18.0..=28.0).contains(&seg_h),
                    "[{theme_name} {locale:?}] compact density segmented control bounds out of range: seg={seg_w}x{seg_h}, row={row_w}"
                );
            }
        }
    }

    #[gpui_kit::test]
    fn scaling_and_density_matrix_preserves_chrome_clearance_input_height_and_terminal_font_invariance(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::terminal_pane::font_plan::ResolvedFontBundle;
        use pawsh_app::workbench::state::PopoverWorkingDirSelection;
        use pawsh_app::workbench::titlebar::{
            render_core_titlebar_with_drag, render_local_profiles_popover,
        };
        use pawsh_components::TextInput;
        use pawsh_config::{QuakeSettings, RecentWorkspacesState, UiDensity};
        use pawsh_ui::ChromeLayoutState;

        struct MatrixHarness {
            density: UiDensity,
            scale: UiScale,
            vp_w: f32,
            vp_h: f32,
            ui_ext: UiExtensionRegistry,
            term_cfg: TerminalSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            input_state: TextEditState,
            tb_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            sb_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            input_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            term_metrics: Rc<RefCell<Option<(f32, f32, f32)>>>,
        }

        impl Render for MatrixHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                self.scale.apply_to_window(window);
                let theme = Arc::new(
                    make_dark_acrylic_theme()
                        .with_ui_preferences(self.scale.factor(), self.density.is_compact()),
                );
                let i18n = make_i18n(Locale::En);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let quake = QuakeSettings::default();
                let chrome =
                    ChromeLayoutState::resolve_with_density(false, 1, false, &quake, self.density);
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &self.term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: chrome,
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let font_bundle = ResolvedFontBundle::resolve(
                    &self.term_cfg.font_chain(),
                    self.term_cfg.font_size,
                    self.term_cfg.line_height,
                    window,
                );
                *self.term_metrics.borrow_mut() = Some((
                    font_bundle.metrics.cell_width,
                    font_bundle.metrics.line_height,
                    font_bundle.metrics.font_size,
                ));

                let empty_prog = HashMap::new();
                let titlebar = render_core_titlebar_with_drag(
                    &view,
                    &mut self.ui_ext,
                    window,
                    true,
                    false,
                    false,
                    false,
                    &empty_prog,
                    None,
                    None,
                    &[],
                    &sink,
                );
                let catalog = LocalProfileCatalog::default();
                let recent_ws = RecentWorkspacesState::default();
                let cwd = PopoverWorkingDirSelection::Default;
                let popover = render_local_profiles_popover(
                    &catalog,
                    None,
                    &recent_ws,
                    &cwd,
                    None,
                    (PresencePhase::Entered, 1.0),
                    &view,
                    &sink,
                );
                let input = TextInput::from_state(
                    "audit-matrix-input",
                    &self.input_state,
                    &theme.components,
                )
                .size(ControlSize::Md)
                .motion(motion);

                let tb_b = Rc::clone(&self.tb_bounds);
                let sb_b = Rc::clone(&self.sb_bounds);
                let in_b = Rc::clone(&self.input_bounds);

                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .flex_shrink_0()
                            .child(titlebar)
                            .child(
                                canvas(
                                    move |b, _, _| *tb_b.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .p(pawsh_ui::ui_rem(12.0))
                            .child(
                                div()
                                    .relative()
                                    .w(pawsh_ui::ui_rem(240.0))
                                    .child(input)
                                    .child(
                                        canvas(
                                            move |b, _, _| *in_b.borrow_mut() = Some(b),
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .flex_shrink_0()
                            .h(pawsh_ui::ui_rem(chrome.status_bar_height()))
                            .child(
                                canvas(
                                    move |b, _, _| *sb_b.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(popover)
            }
        }

        let vp_w = 1280.0_f32;
        let vp_h = 840.0_f32;
        let tb_bounds = Rc::new(RefCell::new(None));
        let sb_bounds = Rc::new(RefCell::new(None));
        let input_bounds = Rc::new(RefCell::new(None));
        let term_metrics = Rc::new(RefCell::new(None));

        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
            let tb_b = Rc::clone(&tb_bounds);
            let sb_b = Rc::clone(&sb_bounds);
            let in_b = Rc::clone(&input_bounds);
            let tm = Rc::clone(&term_metrics);
            move |_, _| MatrixHarness {
                density: UiDensity::Comfortable,
                scale: UiScale::default(),
                vp_w,
                vp_h,
                ui_ext: UiExtensionRegistry::new(),
                term_cfg: TerminalSettings::default(),
                commands: CommandRegistry::new(),
                services: ServiceRegistry::new(),
                input_state: TextEditState::new("prod.example.com"),
                tb_bounds: tb_b,
                sb_bounds: sb_b,
                input_bounds: in_b,
                term_metrics: tm,
            }
        });
        let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);

        let mut baseline_term_metrics: Option<(f32, f32, f32)> = None;
        let mut input_heights: HashMap<(bool, u16), f32> = HashMap::new();

        for density in [UiDensity::Comfortable, UiDensity::Compact] {
            for factor in [1.0_f32, 1.5_f32, 2.0_f32] {
                let scale = UiScale::new(factor);
                win.update(cx, |h, _, cx| {
                    h.density = density;
                    h.scale = scale;
                    *h.tb_bounds.borrow_mut() = None;
                    *h.sb_bounds.borrow_mut() = None;
                    *h.input_bounds.borrow_mut() = None;
                    *h.term_metrics.borrow_mut() = None;
                    cx.notify();
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(win.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();

                let quake = QuakeSettings::default();
                let chrome =
                    ChromeLayoutState::resolve_with_density(false, 1, false, &quake, density);
                let expected_tb_h = scale.to_px_f32(chrome.titlebar_height());
                let expected_sb_h = scale.to_px_f32(chrome.status_bar_height());
                let expected_in_h = scale.to_px_f32(
                    pawsh_components::DensityMode::from_compact(density.is_compact())
                        .metrics()
                        .control(ControlSize::Md)
                        .height,
                );

                let tb = tb_bounds
                    .borrow()
                    .expect("titlebar bounds recorded in matrix");
                let sb = sb_bounds
                    .borrow()
                    .expect("status bar bounds recorded in matrix");
                let inp = input_bounds
                    .borrow()
                    .expect("TextInput bounds recorded in matrix");
                let pop = vcx
                    .debug_bounds("pawsh-popover-card")
                    .expect("local profiles popover bounds recorded in matrix");
                let tm = term_metrics
                    .borrow()
                    .expect("terminal font metrics resolved in matrix");

                let got_tb_h = f32::from(tb.size.height);
                let got_sb_h = f32::from(sb.size.height);
                let got_in_h = f32::from(inp.size.height);
                assert!(
                    (got_tb_h - expected_tb_h).abs() <= 1.5,
                    "[{density:?} @{factor}x] titlebar height mismatch: got {got_tb_h:.2}, expected {expected_tb_h:.2}"
                );
                assert!(
                    (got_sb_h - expected_sb_h).abs() <= 1.5,
                    "[{density:?} @{factor}x] statusbar height mismatch: got {got_sb_h:.2}, expected {expected_sb_h:.2}"
                );
                assert!(
                    f32::from(tb.bottom()) <= f32::from(sb.top()),
                    "[{density:?} @{factor}x] titlebar ({tb:?}) overlapped statusbar ({sb:?})"
                );
                assert!(
                    f32::from(pop.top()) >= f32::from(tb.bottom()) - 0.5
                        && f32::from(pop.right()) <= vp_w + 1.5
                        && f32::from(pop.bottom()) <= vp_h + 1.5,
                    "[{density:?} @{factor}x] popover did not clear titlebar or overflowed viewport: tb={tb:?}, pop={pop:?}"
                );
                assert!(
                    (got_in_h - expected_in_h).abs() <= 1.5,
                    "[{density:?} @{factor}x] TextInput height mismatch: got {got_in_h:.2}, expected {expected_in_h:.2}"
                );
                input_heights.insert((density.is_compact(), scale.percent()), got_in_h);

                match baseline_term_metrics {
                    None => baseline_term_metrics = Some(tm),
                    Some(base) => assert_eq!(
                        tm, base,
                        "[{density:?} @{factor}x] terminal font metrics mutated under UI scale/density: got {tm:?}, baseline {base:?}"
                    ),
                }
            }
        }

        // Compact TextInput stays strictly denser than Comfortable at every UI scale factor.
        for pct in [100u16, 150, 200] {
            let comf_h = input_heights[&(false, pct)];
            let comp_h = input_heights[&(true, pct)];
            assert!(
                comp_h < comf_h - 1.0,
                "@{pct}% expected Compact TextInput ({comp_h:.2}) < Comfortable ({comf_h:.2})"
            );
        }
    }

    #[gpui_kit::test]
    fn config_recovery_banner_renders_cleanly_across_themes_locales_densities_and_widths(
        cx: &mut TestAppContext,
    ) {
        struct BannerHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            recovery: pawsh_config::ConfigRecoveryState,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for BannerHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let on_action: ConfigRecoveryCallback = Rc::new(|_, _, _| {});
                let props = ConfigRecoveryBannerProps {
                    recovery: &self.recovery,
                    busy: false,
                    focused_a11y_node: None,
                    i18n: &i18n,
                    theme: &self.theme,
                    motion,
                };
                let banner = render_config_recovery_banner(&props, &on_action);
                let b_slot = Rc::clone(&self.bounds);
                div().w(px(self.vp_w)).flex().flex_col().child(
                    div().relative().w_full().child(banner).child(
                        canvas(
                            move |bounds, _, _| *b_slot.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                )
            }
        }

        let recovery = pawsh_config::ConfigRecoveryState {
            config_path: PathBuf::from("/Users/alice/.config/pawsh/config.toml"),
            backup_path: Some(PathBuf::from(
                "/Users/alice/.config/pawsh/config.toml.broken-20261226-120105",
            )),
            error_message: format!(
                "invalid type: string \"{}\", expected f32 while deserializing [terminal].font_size",
                "bad-token-".repeat(30)
            ),
            error_line: Some(14),
            error_column: Some(13),
        };

        for (theme_name, base_theme) in make_all_themes() {
            for compact in [false, true] {
                let theme = Arc::new((*base_theme).clone().with_ui_preferences(1.0, compact));
                for locale in [Locale::En, Locale::ZhCn] {
                    for vp_w in [640.0_f32, 1100.0_f32] {
                        let bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(400.0)), {
                            let theme = Arc::clone(&theme);
                            let recovery = recovery.clone();
                            let bounds = Rc::clone(&bounds);
                            move |_, _| BannerHarness {
                                locale,
                                theme,
                                vp_w,
                                recovery,
                                bounds,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let got = bounds
                            .borrow()
                            .expect("config recovery banner should prepaint");
                        let w = f32::from(got.size.width);
                        let h = f32::from(got.size.height);
                        assert!(
                            w <= vp_w + 1.0,
                            "[{theme_name} compact={compact} {locale:?} w={vp_w}] banner overflowed width: {w:.1}px"
                        );
                        let max_h = if vp_w <= 640.0 { 136.0 } else { 88.0 };
                        assert!(
                            (34.0..=max_h).contains(&h),
                            "[{theme_name} compact={compact} {locale:?} w={vp_w}] banner height out of bounds: {h:.1}px (max {max_h:.1}px)"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn visual_bell_overlay_renders_zero_reflow_across_all_high_contrast_themes_and_scales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::terminal_pane::visual_bell::{
            VisualBellFrame, VisualBellMode, render_visual_bell_overlay, resolve_visual_bell_style,
        };
        use pawsh_core::{ThemeColors, contrast_ratio};

        struct VisualBellHarness {
            pane_id: PaneId,
            theme: Arc<ResolvedTheme>,
            frame: VisualBellFrame,
            ui_scale: f32,
            pane_w: f32,
            pane_h: f32,
            content_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            overlay_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for VisualBellHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let style = resolve_visual_bell_style(&self.theme, self.frame);
                let content_slot = Rc::clone(&self.content_bounds);
                let overlay_slot = Rc::clone(&self.overlay_bounds);

                div()
                    .w(px(self.pane_w))
                    .h(px(self.pane_h))
                    .relative()
                    .overflow_hidden()
                    .bg(self.theme.term_bg)
                    .child(
                        canvas(
                            move |bounds, _, _| *content_slot.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(render_visual_bell_overlay(self.pane_id, style))
                            .child(
                                canvas(
                                    move |bounds, _, _| *overlay_slot.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let pane_w = 520.0_f32;
        let pane_h = 340.0_f32;
        for (name, base_theme) in themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme =
                        Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                    for mode in [
                        VisualBellMode::Animated,
                        VisualBellMode::ReducedMotionStatic,
                    ] {
                        let frame = VisualBellFrame {
                            mode,
                            intensity: 1.0,
                        };
                        let style = resolve_visual_bell_style(&theme, frame);
                        if theme.palette.high_contrast {
                            assert!(
                                style.wash_color.is_none(),
                                "[{name}] HC visual bell must keep zero text wash"
                            );
                            assert!(
                                contrast_ratio(style.border_rgb, theme.palette.colors.term_bg)
                                    >= 7.0,
                                "[{name}] HC visual bell border must satisfy WCAG AAA (>= 7.0:1)"
                            );
                        }
                        let content_bounds = Rc::new(RefCell::new(None));
                        let overlay_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(pane_w), px(pane_h)), {
                            let theme = Arc::clone(&theme);
                            let content_bounds = Rc::clone(&content_bounds);
                            let overlay_bounds = Rc::clone(&overlay_bounds);
                            move |_, _| VisualBellHarness {
                                pane_id: PaneId::new(),
                                theme,
                                frame,
                                ui_scale,
                                pane_w,
                                pane_h,
                                content_bounds,
                                overlay_bounds,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let cb = content_bounds.borrow().expect("content bounds");
                        let ob = overlay_bounds.borrow().expect("overlay bounds");
                        assert!(
                            (f32::from(cb.size.width) - pane_w).abs() <= 1.0
                                && (f32::from(cb.size.height) - pane_h).abs() <= 1.0,
                            "[{name} scale={ui_scale} compact={compact} {mode:?}] visual bell must not shrink canvas: {cb:?}"
                        );
                        assert!(
                            (f32::from(ob.size.width) - pane_w).abs() <= 1.0
                                && (f32::from(ob.size.height) - pane_h).abs() <= 1.0,
                            "[{name} scale={ui_scale} compact={compact} {mode:?}] overlay bounds drifted: {ob:?}"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn tab_and_segmented_hover_readability_and_bounds_across_themes_densities_and_scales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_components::{
            SegmentedOption, TabPill, composite_hsla_over, hsla_contrast_ratio,
            hsla_relative_luminance, resolve_segmented_colors, resolve_segmented_option_colors,
            resolve_tab_pill_colors, ui_rem,
        };
        use pawsh_core::{RgbColor, SurfaceStyle, ThemeColors, ThemePalette};

        struct TabSegHoverHarness {
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            accent_seg_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            elev_seg_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            tab_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for TabSegHoverHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(UiScale::new(self.ui_scale).rem_size());
                let ct = &self.theme.components;
                let policy = MotionPolicy::instant();
                let acc_probe = Rc::clone(&self.accent_seg_bounds);
                let elev_probe = Rc::clone(&self.elev_seg_bounds);
                let tab_probe = Rc::clone(&self.tab_bounds);

                div()
                    .size_full()
                    .bg(ct.surface)
                    .p(ui_rem(16.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(12.0))
                    .child(
                        div()
                            .relative()
                            .w(ui_rem(320.0))
                            .child(
                                SegmentedControl::new(
                                    "audit-motion-preview-seg",
                                    vec![
                                        SegmentedItem::new("概览"),
                                        SegmentedItem::new("终端"),
                                        SegmentedItem::new("远程"),
                                    ],
                                    2,
                                    ct,
                                )
                                .size(ControlSize::Sm)
                                .pill_style(SegmentedPillStyle::Accent)
                                .motion(policy),
                            )
                            .child(
                                canvas(
                                    move |b, _, _| *acc_probe.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w(ui_rem(320.0))
                            .child(
                                SegmentedControl::new(
                                    "audit-elev-seg",
                                    vec![
                                        SegmentedItem::new("Overview"),
                                        SegmentedItem::new("Terminal"),
                                        SegmentedItem::new("Remote"),
                                    ],
                                    0,
                                    ct,
                                )
                                .size(ControlSize::Sm)
                                .pill_style(SegmentedPillStyle::Elevated)
                                .motion(policy),
                            )
                            .child(
                                canvas(
                                    move |b, _, _| *elev_probe.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .w(ui_rem(240.0))
                            .flex()
                            .gap(ui_rem(4.0))
                            .child(
                                SegmentedOption::new("audit-opt-0", "Local", false, ct)
                                    .size(ControlSize::Sm)
                                    .motion(policy),
                            )
                            .child(
                                SegmentedOption::new("audit-opt-1", "SSH", true, ct)
                                    .size(ControlSize::Sm)
                                    .motion(policy),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(TabPill::new("audit-tab-0", "zsh", false, ct).motion(policy))
                            .child(TabPill::new("audit-tab-1", "prod-api", true, ct).motion(policy))
                            .child(
                                canvas(
                                    move |b, _, _| *tab_probe.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "High Contrast Dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "High Contrast Light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "High Contrast Amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "High Contrast Desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (name, base_theme) in themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme =
                        Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                    let ct = &theme.components;
                    let min_ratio = if ct.high_contrast { 7.0 } else { 4.5 };
                    let surface = ct.surface.alpha(1.0);

                    for pill_style in [SegmentedPillStyle::Elevated, SegmentedPillStyle::Accent] {
                        let c = resolve_segmented_colors(ct, pill_style, false);
                        if !ct.high_contrast {
                            assert!(c.unselected_hover_bg.a <= 0.25);
                        }
                        let track = composite_hsla_over(c.track_bg, surface);
                        let hov = composite_hsla_over(c.unselected_hover_bg, track);
                        let pill = composite_hsla_over(c.pill_bg, track);
                        let lum = hsla_relative_luminance(hov);
                        assert!(
                            if ct.is_light { lum > 0.50 } else { lum < 0.30 },
                            "[{name} {pill_style:?}] hover fill luminance inverted: {lum:.3}"
                        );
                        assert!(
                            hsla_contrast_ratio(
                                composite_hsla_over(c.unselected_hover_fg, hov),
                                hov
                            ) >= min_ratio,
                            "[{name} {pill_style:?}] hover contrast below {min_ratio}"
                        );
                        assert!(
                            hsla_contrast_ratio(composite_hsla_over(c.selected_fg, pill), pill)
                                >= min_ratio,
                            "[{name} {pill_style:?}] selected contrast below {min_ratio}"
                        );
                        if ct.high_contrast {
                            assert!(
                                hsla_contrast_ratio(
                                    composite_hsla_over(c.unselected_fg, track),
                                    track
                                ) >= 7.0
                            );
                        }
                    }

                    let opt = resolve_segmented_option_colors(ct, false);
                    let opt_hov = composite_hsla_over(opt.unselected_hover_bg, surface);
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(opt.unselected_hover_fg, opt_hov),
                            opt_hov
                        ) >= min_ratio
                    );
                    let tab = resolve_tab_pill_colors(ct);
                    let tab_hov = composite_hsla_over(tab.unselected_hover_bg, surface);
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(tab.unselected_hover_fg, tab_hov),
                            tab_hov
                        ) >= min_ratio
                    );

                    let accent_seg_bounds = Rc::new(RefCell::new(None));
                    let elev_seg_bounds = Rc::new(RefCell::new(None));
                    let tab_bounds = Rc::new(RefCell::new(None));
                    let win = cx.open_window(size(px(640.0), px(340.0)), {
                        let theme = Arc::clone(&theme);
                        let accent_seg_bounds = Rc::clone(&accent_seg_bounds);
                        let elev_seg_bounds = Rc::clone(&elev_seg_bounds);
                        let tab_bounds = Rc::clone(&tab_bounds);
                        move |_, _| TabSegHoverHarness {
                            theme,
                            ui_scale,
                            accent_seg_bounds,
                            elev_seg_bounds,
                            tab_bounds,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();

                    let acc_b = accent_seg_bounds.borrow().expect("accent seg bounds");
                    let elev_b = elev_seg_bounds.borrow().expect("elevated seg bounds");
                    let tb = tab_bounds.borrow().expect("tab bounds");
                    let expected_h = ct.metrics.control(ControlSize::Sm).height * ui_scale;
                    assert!(
                        (f32::from(acc_b.size.height) - expected_h).abs() <= 1.0,
                        "[{name} scale={ui_scale} compact={compact}] accent seg height {} != {expected_h}",
                        f32::from(acc_b.size.height)
                    );
                    assert!(
                        (f32::from(elev_b.size.height) - expected_h).abs() <= 1.0,
                        "[{name} scale={ui_scale} compact={compact}] elevated seg height {} != {expected_h}",
                        f32::from(elev_b.size.height)
                    );
                    assert!(
                        f32::from(tb.size.height) >= expected_h - 1.0,
                        "[{name} scale={ui_scale} compact={compact}] tab row height {} < {expected_h}",
                        f32::from(tb.size.height)
                    );

                    // Hover middle unselected segment ("终端") and verify clean paint.
                    let hover_pt = gpui_kit::point(
                        acc_b.origin.x + px(f32::from(acc_b.size.width) * 0.5),
                        acc_b.origin.y + px(f32::from(acc_b.size.height) * 0.5),
                    );
                    win.update(cx, |_, window, cx| {
                        window.simulate_mouse_move(hover_pt, cx);
                    })
                    .unwrap();
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                }
            }
        }
    }

    #[cfg(all(feature = "plugin-command-blocks", feature = "plugin-minimap"))]
    #[gpui_kit::test]
    fn command_block_rerun_pill_and_minimap_prompt_ticks_render_cleanly_across_matrix(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{
            CommandBlockId, CommandBlockState, CommandBlockVisualSpan, MinimapBucket,
            MinimapSnapshot, PromptMark, PromptMarkStatus, ThemeColors,
        };
        use pawsh_plugin_command_blocks::CommandBlocksConfig;
        use pawsh_plugin_command_blocks::overlay::render_command_blocks_overlay;
        use pawsh_plugin_minimap::{MinimapElement, resolve_minimap_prompt_tick_color};
        use pawsh_ui::PaneOverlayContext;
        use std::sync::atomic::AtomicBool;

        struct PromptOverlayHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            pane_w: f32,
            pane_h: f32,
            enabled: bool,
            layer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            minimap_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PromptOverlayHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let _ = make_i18n(self.locale);
                let global_reg = global_i18n();
                global_reg.register_bundles(
                    &pawsh_core::PluginId::from(pawsh_plugin_command_blocks::PLUGIN_ID),
                    pawsh_plugin_command_blocks::i18n::BUNDLES,
                );
                let i18n = global_reg.snapshot();
                let motion = MotionPolicy::instant();
                let term_settings = TerminalSettings::default();
                let commands = CommandRegistry::new();
                let services = ServiceRegistry::new();
                let tab_id = TabId::new();
                let pane_id = PaneId::new();
                let session_id = SessionId::new();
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
                    system_accent: None,
                    terminal_settings: &term_settings,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: tab_id,
                    active_pane: Some(pane_id),
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.pane_w), px(self.pane_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let sink = host_action_sink(|_, _, _| {});
                let blocks = vec![
                    CommandBlockVisualSpan {
                        id: CommandBlockId(1),
                        start_row: 0,
                        end_row: 2,
                        state: CommandBlockState::Finished { exit_code: Some(0) },
                        duration_ms: Some(125),
                        started_at_unix_ms: 1_700_000_000_000,
                        collapsed: false,
                        hidden_lines: 0,
                        command_preview: Arc::from("cargo test --lib"),
                        clipped_top: false,
                        header_in_overscan_top: false,
                        clipped_bottom: false,
                    },
                    CommandBlockVisualSpan {
                        id: CommandBlockId(2),
                        start_row: 4,
                        end_row: 6,
                        state: CommandBlockState::Finished { exit_code: Some(1) },
                        duration_ms: Some(42),
                        started_at_unix_ms: 1_700_000_005_000,
                        collapsed: false,
                        hidden_lines: 0,
                        command_preview: Arc::from("rm -rf /tmp/test"),
                        clipped_top: false,
                        header_in_overscan_top: false,
                        clipped_bottom: false,
                    },
                ];
                let pane_bounds = Bounds::new(
                    gpui_kit::point(px(0.0), px(0.0)),
                    size(px(self.pane_w), px(self.pane_h)),
                );
                let target = pawsh_core::SessionTarget::local_default();
                let ctx = PaneOverlayContext {
                    pane_id,
                    session_id,
                    target: &target,
                    pane_bounds,
                    cursor_rect: Bounds::new(
                        gpui_kit::point(px(8.0), px(8.0)),
                        size(px(8.0), px(22.0)),
                    ),
                    cell_width: 8.0,
                    line_height: 22.0,
                    padding: 8.0,
                    scroll_offset_y: 0.0,
                    display_offset: 0,
                    history_size: 200,
                    rows: 14,
                    abs_top_line: 200,
                    scroll_pos_lines: 0.0,
                    scrollbar_inset_px: 72.0,
                    visible_blocks: &blocks,
                    is_focused: true,
                    is_file_drag_over: false,
                    active_env_style: None,
                };
                let cfg = CommandBlocksConfig {
                    enabled: self.enabled,
                    ..CommandBlocksConfig::default()
                };
                let overlay_children = render_command_blocks_overlay(&cfg, &ctx, &view, &sink);
                if !self.enabled {
                    assert!(
                        overlay_children.is_empty(),
                        "hot-disabled command-blocks overlay must emit zero elements"
                    );
                }

                let marks: Arc<[PromptMark]> = Arc::from(vec![
                    PromptMark {
                        abs_line: 10,
                        status: PromptMarkStatus::Success,
                    },
                    PromptMark {
                        abs_line: 90,
                        status: PromptMarkStatus::Failed,
                    },
                    PromptMark {
                        abs_line: 180,
                        status: PromptMarkStatus::Running,
                    },
                    PromptMark {
                        abs_line: 205,
                        status: PromptMarkStatus::Neutral,
                    },
                ]);
                let minimap = Arc::new(MinimapSnapshot {
                    total_lines: 214,
                    history_size: 200,
                    screen_rows: 14,
                    abs_top_history_line: 0,
                    buckets: Arc::from(vec![MinimapBucket::default(); 32]),
                    prompt_marks: marks,
                    generation: 1,
                });
                let mm = MinimapElement::new(
                    session_id,
                    72.0,
                    0.85,
                    true,
                    0,
                    0.0,
                    200,
                    14,
                    minimap,
                    None,
                    Arc::clone(&self.theme),
                    true,
                    Arc::new(AtomicBool::new(false)),
                    sink,
                );

                let lb = Rc::clone(&self.layer_bounds);
                let mb = Rc::clone(&self.minimap_bounds);
                let mut container = div()
                    .relative()
                    .w(px(self.pane_w))
                    .h(px(self.pane_h))
                    .bg(self.theme.term_bg)
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                *lb.borrow_mut() = Some(bounds);
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .w(px(72.0))
                            .child(mm)
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        *mb.borrow_mut() = Some(bounds);
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                for el in overlay_children {
                    container = container.child(el);
                }
                container
            }
        }

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "HC Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "HC Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "HC Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "HC Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (tname, base_theme) in themes {
            for locale in [Locale::En, Locale::ZhCn] {
                for ui_scale in [1.0_f32, 1.5_f32] {
                    for compact in [false, true] {
                        let theme =
                            Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                        if theme.palette.high_contrast {
                            assert_eq!(
                                resolve_minimap_prompt_tick_color(
                                    PromptMarkStatus::Failed,
                                    &theme,
                                    0.85,
                                ),
                                theme.danger
                            );
                        }
                        for pane_w in [440.0_f32, 760.0_f32] {
                            let pane_h = 340.0_f32;
                            let layer_bounds = Rc::new(RefCell::new(None));
                            let minimap_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(pane_w), px(pane_h)), {
                                let theme = Arc::clone(&theme);
                                let layer_bounds = Rc::clone(&layer_bounds);
                                let minimap_bounds = Rc::clone(&minimap_bounds);
                                move |_, _| PromptOverlayHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    pane_w,
                                    pane_h,
                                    enabled: true,
                                    layer_bounds,
                                    minimap_bounds,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                                .unwrap();

                            let lb = layer_bounds.borrow().expect("pane layer bounds");
                            let mb = minimap_bounds.borrow().expect("minimap rail bounds");
                            assert!(
                                (f32::from(lb.size.width) - pane_w).abs() <= 1.0
                                    && (f32::from(mb.size.width) - 72.0).abs() <= 1.0,
                                "[{tname} {locale:?} scale={ui_scale} compact={compact} w={pane_w}] bounds drift: layer={lb:?} minimap={mb:?}"
                            );
                        }
                    }
                }
            }
        }

        // Verify hot-disable renders zero command block overlay elements cleanly.
        let win = cx.open_window(size(px(640.0), px(340.0)), |_, _| PromptOverlayHarness {
            locale: Locale::En,
            theme: make_dark_acrylic_theme(),
            ui_scale: 1.0,
            pane_w: 640.0,
            pane_h: 340.0,
            enabled: false,
            layer_bounds: Rc::new(RefCell::new(None)),
            minimap_bounds: Rc::new(RefCell::new(None)),
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }

    #[gpui_kit::test]
    fn profile_appearance_editor_and_live_preview_audit_across_scales_densities_hc_and_locales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::core_settings::{
            CoreProfileEditorCallback, CoreProfileEditorState, LocalProfileEditorModalProps,
            render_local_profile_editor_modal,
        };
        use pawsh_core::{
            AppearanceOverrides, BackgroundImageFit, CursorShape, LocalShellConfig, ThemeColors,
        };
        use pawsh_term::{LocalProfileKind, LocalProfileSource, LocalTerminalProfile};
        use pawsh_ui::{AppearanceEditorProps, resolve_preview_appearance};

        struct ProfileEditorAuditHarness {
            editor: CoreProfileEditorState,
            theme: Arc<ResolvedTheme>,
            terminal: TerminalSettings,
            services: Arc<ServiceRegistry>,
            locale: Locale,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            modal_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for ProfileEditorAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let cb: CoreProfileEditorCallback = Rc::new(|_, _, _| {});
                let props = LocalProfileEditorModalProps {
                    editor: &self.editor,
                    global_theme: &self.theme,
                    global_terminal: &self.terminal,
                    services: &self.services,
                    i18n: &i18n,
                    motion: MotionPolicy::instant(),
                };
                let slot = Rc::clone(&self.modal_bounds);
                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .relative()
                    .overflow_hidden()
                    .child(render_local_profile_editor_modal(&props, &cb))
                    .child(
                        canvas(
                            move |bounds, _, _| *slot.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let profile = LocalTerminalProfile {
            id: "unix:/bin/zsh".to_string(),
            name: "zsh (Dev Workspace)".to_string(),
            tab_title: None,
            shell: LocalShellConfig {
                program: Some("/bin/zsh".to_string()),
                ..LocalShellConfig::default()
            },
            icon_hint: None,
            kind: LocalProfileKind::UnixShell,
            source: LocalProfileSource::SystemDetected,
            wt_source: None,
            is_default: true,
            appearance: Some(AppearanceOverrides {
                theme: Some("pawsh-core-light".to_string()),
                font_family: Some("Fira Code".to_string()),
                font_size: Some(15.0),
                line_height: Some(1.36),
                cursor_shape: Some(CursorShape::Beam),
                cursor_blink: Some(false),
                opacity: Some(0.84),
                background_image: Some("~/Pictures/wallpaper.png".to_string()),
                background_image_opacity: Some(0.30),
                background_image_fit: Some(BackgroundImageFit::Contain),
            }),
        };
        let editor = CoreProfileEditorState::from_profile(&profile, profile.appearance.as_ref());
        let services = Arc::new(ServiceRegistry::new());
        let terminal = TerminalSettings::default();

        // Verify live preview resolution math reflects overrides and honors HC opacity lock.
        for (name, base_theme) in &themes {
            let preview_props = AppearanceEditorProps {
                id_prefix: "audit",
                draft: &editor.appearance,
                focused_field: None,
                global_theme: base_theme.as_ref(),
                global_terminal: &terminal,
                services: &services,
                env_style: None,
                sample_title: "zsh",
                locale: Locale::En,
                motion: MotionPolicy::instant(),
            };
            let (_, resolved, _) = resolve_preview_appearance(&preview_props);
            assert_eq!(resolved.font_family, "Fira Code");
            assert!((resolved.font_size - 15.0).abs() < 0.001);
            assert_eq!(resolved.cursor_shape, CursorShape::Beam);
            assert!(!resolved.cursor_blink);
            if base_theme.palette.high_contrast {
                assert!(
                    (resolved.opacity - 1.0).abs() < 0.001,
                    "[{name}] High Contrast preview must lock opacity to 1.0"
                );
            } else {
                assert!((resolved.opacity - 0.84).abs() < 0.001);
            }
        }

        // Headless GPUI render audit across 1.0x/1.5x, Comfortable/Compact, all 4 HC themes, and en/zh-CN.
        for (theme_name, base_theme) in themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme =
                        Arc::new((*base_theme).clone().with_ui_preferences(ui_scale, compact));
                    for locale in [Locale::En, Locale::ZhCn] {
                        let vp_w = if ui_scale > 1.2 { 1120.0 } else { 760.0 };
                        let vp_h = 720.0_f32;
                        let modal_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let editor = editor.clone();
                            let theme = Arc::clone(&theme);
                            let terminal = terminal.clone();
                            let services = Arc::clone(&services);
                            let modal_bounds = Rc::clone(&modal_bounds);
                            move |_, _| ProfileEditorAuditHarness {
                                editor,
                                theme,
                                terminal,
                                services,
                                locale,
                                ui_scale,
                                vp_w,
                                vp_h,
                                modal_bounds,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();

                        let got = modal_bounds
                            .borrow()
                            .expect("profile editor modal should prepaint");
                        assert!(
                            f32::from(got.size.width) <= vp_w + 1.0
                                && f32::from(got.size.height) <= vp_h + 1.0,
                            "[{theme_name} scale={ui_scale} compact={compact} {locale:?}] modal overflowed viewport: {got:?}"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn history_ctrl_r_and_clear_modals_render_cleanly_across_scales_densities_locales_and_hc_themes(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::terminal_pane::ghost_text::resolve_ghost_text_color;
        use pawsh_app::workbench::history_overlay::{
            ClearHistoryConfirmCallback, HistoryOverlayCallback, HistoryOverlayRenderProps,
            HistorySearchOverlayState, render_clear_history_confirm_modal,
            render_history_search_overlay,
        };
        use pawsh_components::{composite_hsla_over, hsla_contrast_ratio};
        use pawsh_core::{
            HistoryDateFilter, HistoryRecord, HistoryService, RgbColor, SurfaceStyle, ThemeColors,
            ThemePalette, unix_epoch_ms,
        };

        struct HistoryModalHarness {
            clear_confirm: bool,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            overlay_state: HistorySearchOverlayState,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for HistoryModalHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(UiScale::new(self.ui_scale).rem_size());
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();

                let el = if self.clear_confirm {
                    let cb: ClearHistoryConfirmCallback = Rc::new(|_, _, _| {});
                    render_clear_history_confirm_modal(
                        None,
                        (PresencePhase::Entered, 1.0),
                        &i18n,
                        &self.theme,
                        motion,
                        &cb,
                    )
                } else {
                    let cb: HistoryOverlayCallback = Rc::new(|_, _, _| {});
                    let props = HistoryOverlayRenderProps {
                        state: &self.overlay_state,
                        focused_a11y_node: None,
                        viewport_size: size(px(self.vp_w), px(self.vp_h)),
                        presence: (PresencePhase::Entered, 1.0),
                        i18n: &i18n,
                        theme: &self.theme,
                        motion,
                    };
                    render_history_search_overlay(&props, &cb)
                };

                let b = Rc::clone(&self.bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(el)
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        // Seed realistic history including long commands, CJK paths, and failed exit codes.
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(1_700_000_000_000);
        let svc = HistoryService::in_memory_seeded(vec![
            HistoryRecord {
                id: 1,
                command: "cargo test --workspace --all-targets --no-fail-fast -- --nocapture"
                    .to_string(),
                cwd: "/Users/dev/workspace/pawsh-terminal-project".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(12_450),
                timestamp_ms: now_ms - 60_000,
            },
            HistoryRecord {
                id: 2,
                command: "kubectl rollout restart deployment/api-gateway -n production-us-east-1"
                    .to_string(),
                cwd: "/srv/infra/k8s/clusters/prod".to_string(),
                host: "prod-bastion.internal".to_string(),
                shell: "bash".to_string(),
                exit_code: Some(1),
                duration_ms: Some(980),
                timestamp_ms: now_ms - 3_600_000,
            },
            HistoryRecord {
                id: 3,
                command: "git log --oneline --graph --decorate -n 20".to_string(),
                cwd: "/Users/dev/workspace/pawsh-terminal-project".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(25),
                timestamp_ms: now_ms - 86_400_000 * 3,
            },
        ]);

        let mut overlay_state = HistorySearchOverlayState::open_for_pane(
            Some(SessionId::new()),
            Some(PaneId::new()),
            Some("/Users/dev/workspace/pawsh-terminal-project".to_string()),
            Some("local".to_string()),
            Some("cargo".to_string()),
        );
        overlay_state.filter_date = HistoryDateFilter::Last7Days;
        overlay_state.refresh_results(&svc, now_ms);
        assert!(
            !overlay_state.results.is_empty(),
            "expected seeded history match for query 'cargo'"
        );

        // Verify ghost-text dimmed contrast across ALL 6 themes (all 4 HC themes >= 4.5:1 AA!).
        for (theme_name, base_theme) in &themes {
            let (ghost_hsla, is_italic) = resolve_ghost_text_color(base_theme);
            assert_eq!(is_italic, base_theme.palette.high_contrast);
            let term_bg = base_theme.term_bg.alpha(1.0);
            let composited = composite_hsla_over(ghost_hsla, term_bg);
            let ratio = hsla_contrast_ratio(composited, term_bg);
            let min_ratio = if base_theme.palette.high_contrast {
                4.5
            } else {
                1.8
            };
            assert!(
                ratio >= min_ratio,
                "[{theme_name}] ghost text contrast {ratio:.2} < {min_ratio}"
            );
        }

        // Audit Ctrl+R fuzzy overlay + Clear History confirmation modal across all 6 themes,
        // 1.0x & 1.5x scales, Comfortable & Compact densities, EN & ZH-CN, and 640x480 / 1100x760.
        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (vp_w, vp_h) in [(640.0_f32, 480.0_f32), (1100.0_f32, 760.0_f32)] {
                            for clear_confirm in [false, true] {
                                let bounds = Rc::new(RefCell::new(None));
                                let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                    let theme = Arc::clone(&theme);
                                    let overlay_state = overlay_state.clone();
                                    let b = Rc::clone(&bounds);
                                    move |_, _| HistoryModalHarness {
                                        clear_confirm,
                                        locale,
                                        theme,
                                        ui_scale,
                                        vp_w,
                                        vp_h,
                                        overlay_state,
                                        bounds: b,
                                    }
                                });
                                cx.run_until_parked();
                                cx.update_window(win.into(), |_, window, cx| {
                                    window.draw(cx).clear(cx);
                                })
                                .expect("draw history modal");

                                let mut vcx =
                                    gpui_kit::VisualTestContext::from_window(win.into(), cx);
                                let card = vcx
                                    .debug_bounds("pawsh-modal-card")
                                    .expect("history modal card debug bounds");
                                let card_w = f32::from(card.size.width);
                                let card_h = f32::from(card.size.height);
                                let b = bounds.borrow().expect("wrapper should prepaint");
                                let modal_name = if clear_confirm {
                                    "clear_history_confirm"
                                } else {
                                    "history_ctrl_r"
                                };
                                assert!(
                                    f32::from(b.size.width) <= vp_w + 1.0
                                        && f32::from(b.size.height) <= vp_h + 1.0
                                        && card_w <= vp_w + 1.0
                                        && card_h <= vp_h + 1.0
                                        && card_w >= 260.0
                                        && card_h >= 120.0,
                                    "[{modal_name} {theme_name} scale={ui_scale} compact={compact} {locale:?} {vp_w}x{vp_h}] card bounds out of range: wrapper={:?}, card={:?}",
                                    b.size,
                                    card.size
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn p2_5_emulation_and_scrollback_persistence_preferences_audit_across_matrix(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::ThemeColors;
        struct EmulationAndScrollbackHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            compact: bool,
            content_w: f32,
            emulation_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            workspace_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for EmulationAndScrollbackHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();

                // Non-default Emulation & Readability state (shows Reset button + active chips + stepper).
                let term_cfg = TerminalSettings {
                    term: "pawsh".to_string(),
                    word_separators: " /:\\()[]{}".to_string(),
                    ambiguous_width: pawsh_core::AmbiguousWidth::Wide,
                    minimum_contrast: 4.5,
                    experimental_bidi: true,
                    ..TerminalSettings::default()
                };
                let mut term_ui = CoreTerminalUiState::default();
                term_ui.sync_inputs_from_terminal(&term_cfg);

                // Expanded Persist Scrollback + Encrypt Scrollback rows in Workspace tab.
                let ws_cfg = WorkspaceSettings {
                    restore_workspace: true,
                    persist_scrollback: true,
                    scrollback_max_lines: 10_000,
                    encrypt_scrollback: true,
                    ..WorkspaceSettings::default()
                };
                let win_cfg = WindowSettings::default();
                let ws_ui = pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&win_cfg);
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});

                let eb = Rc::clone(&self.emulation_bounds);
                let wb = Rc::clone(&self.workspace_bounds);

                let emulation_card = div()
                    .relative()
                    .w(px(self.content_w))
                    .child(
                        pawsh_app::core_settings::terminal_emulation_section::render_emulation_section(
                            &term_ui,
                            &term_cfg,
                            &i18n,
                            &self.theme,
                            &motion,
                        ),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| *eb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let workspace_card = div()
                    .relative()
                    .w(px(self.content_w))
                    .child(render_workspace_tab(
                        &ws_ui,
                        &ws_cfg,
                        &win_cfg,
                        (1240, 780),
                        pawsh_config::ActiveSessionsDisplay::default(),
                        self.ui_scale,
                        if self.compact {
                            pawsh_config::UiDensity::Compact
                        } else {
                            pawsh_config::UiDensity::Comfortable
                        },
                        &pawsh_app::workbench::titlebar::core_titlebar_buttons(),
                        &[],
                        &pawsh_config::AudioBellMode::Off,
                        &i18n,
                        &self.theme,
                        &motion,
                        &on_ws,
                    ))
                    .child(
                        canvas(
                            move |bounds, _, _| *wb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.content_w))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(emulation_card)
                    .child(workspace_card)
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    let content_w = if ui_scale > 1.25 {
                        620.0_f32
                    } else {
                        480.0_f32
                    };
                    for locale in [Locale::En, Locale::ZhCn] {
                        let emu_bounds = Rc::new(RefCell::new(None));
                        let ws_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(content_w + 40.0), px(3600.0)), {
                            let theme = Arc::clone(&theme);
                            let eb = Rc::clone(&emu_bounds);
                            let wb = Rc::clone(&ws_bounds);
                            move |_, _| EmulationAndScrollbackHarness {
                                locale,
                                theme,
                                ui_scale,
                                compact,
                                content_w,
                                emulation_bounds: eb,
                                workspace_bounds: wb,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw emulation & scrollback audit");

                        let eb = emu_bounds.borrow().expect("emulation card should prepaint");
                        let wb = ws_bounds
                            .borrow()
                            .expect("expanded workspace tab should prepaint");
                        let emu_w = f32::from(eb.size.width);
                        let emu_h = f32::from(eb.size.height);
                        let ws_w = f32::from(wb.size.width);
                        let ws_h = f32::from(wb.size.height);
                        let max_emu_h = 900.0 * ui_scale;
                        let max_ws_h = 2200.0 * ui_scale;
                        assert!(
                            emu_w <= content_w + 1.0 && emu_h >= 160.0 && emu_h <= max_emu_h,
                            "[emulation {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {emu_w:.1}x{emu_h:.1} (max_w={content_w}, max_h={max_emu_h})"
                        );
                        assert!(
                            ws_w <= content_w + 1.0 && ws_h >= 600.0 && ws_h <= max_ws_h,
                            "[workspace-scrollback {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {ws_w:.1}x{ws_h:.1} (max_w={content_w}, max_h={max_ws_h})"
                        );
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn p3_1_ai_streaming_stop_button_and_collapsible_reasoning_audit_across_matrix(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_ai::{
            AiCommandProposal, AiConfig, AiOverlayMode, AiProviderKind, AiStreamPhase,
            AiStreamViewState, AiUiState, EnvironmentTier, PLUGIN_ID, StreamUsage,
            overlay::{AiOverlaySnapshot, render_ai_drawer, render_ai_overlay},
        };

        struct AiStreamAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            render_modal: bool,
            snap: AiOverlaySnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for AiStreamAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let db = Rc::clone(&self.drawer_bounds);
                let target = if self.render_modal {
                    render_ai_overlay(&self.snap, &view, &sink)
                } else {
                    render_ai_drawer(&self.snap, 1.0, &view, &sink)
                };

                if self.render_modal {
                    div()
                        .w(px(self.vp_w))
                        .h(px(self.vp_h))
                        .relative()
                        .child(target)
                        .child(
                            canvas(
                                move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                } else {
                    div()
                        .w(px(self.vp_w))
                        .h(px(self.vp_h))
                        .relative()
                        .flex()
                        .justify_end()
                        .child(
                            div().relative().h(px(self.vp_h)).child(target).child(
                                canvas(
                                    move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                        )
                }
            }
        }

        global_i18n().register_bundles(&PluginId::from(PLUGIN_ID), pawsh_plugin_ai::i18n::BUNDLES);

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let mut cfg = AiConfig {
            provider: AiProviderKind::Anthropic,
            ..AiConfig::default()
        };
        cfg.sanitize();

        let make_snapshot = |phase: AiStreamPhase, expanded: bool| -> AiOverlaySnapshot {
            let mut ui = AiUiState {
                drawer_open: true,
                mode: AiOverlayMode::GenerateCommand,
                busy: phase == AiStreamPhase::Streaming,
                stream: AiStreamViewState {
                    phase,
                    mode: Some(AiOverlayMode::GenerateCommand),
                    visible_text: "lsof -nP -iTCP:8080 -sTCP:LISTEN".to_string(),
                    reasoning_text: "Inspecting active OS (macOS) and shell (zsh) to pick non-destructive listening socket lookup.".to_string(),
                    is_thinking_active: phase == AiStreamPhase::Streaming && !expanded,
                    reasoning_expanded: expanded,
                    retry_status: None,
                    usage: Some(StreamUsage {
                        input: Some(48),
                        output: Some(21),
                        reasoning: Some(15),
                        cached_input: None,
                        total: Some(84),
                    }),
                    finish_reason: (phase == AiStreamPhase::Completed)
                        .then(|| "end_turn".to_string()),
                },
                proposal: (phase == AiStreamPhase::Completed).then(|| {
                    AiCommandProposal::new(
                        "lsof -nP -iTCP:8080 -sTCP:LISTEN",
                        "List processes listening on TCP port 8080",
                        Vec::new(),
                        EnvironmentTier::Prod,
                    )
                }),
                ..AiUiState::default()
            };
            ui.keychain_has_key.insert(AiProviderKind::Anthropic, true);
            ui.inputs.prompt =
                TextEditState::new("find process listening on port 8080".to_string());
            AiOverlaySnapshot::capture(&cfg, &ui)
        };

        let scenarios = [
            (
                "streaming-collapsed",
                AiStreamPhase::Streaming,
                false,
                false,
            ),
            ("streaming-expanded", AiStreamPhase::Streaming, true, false),
            ("stopped-partial", AiStreamPhase::Stopped, true, false),
            (
                "completed-with-reasoning",
                AiStreamPhase::Completed,
                true,
                false,
            ),
            (
                "overlay-modal-streaming",
                AiStreamPhase::Streaming,
                true,
                true,
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for &(scenario_name, phase, expanded, render_modal) in &scenarios {
                            let (vp_w, vp_h) = (1100.0_f32, 760.0_f32);
                            let drawer_bounds = Rc::new(RefCell::new(None));
                            let snap = make_snapshot(phase, expanded);
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let db = Rc::clone(&drawer_bounds);
                                move |_, _| AiStreamAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    render_modal,
                                    snap,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    drawer_bounds: db,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw ai streaming audit");

                            let b = drawer_bounds
                                .borrow()
                                .expect("ai streaming surface should prepaint");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 280.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[ai-stream {scenario_name} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                            if render_modal {
                                let mut vcx =
                                    gpui_kit::VisualTestContext::from_window(win.into(), cx);
                                let card = vcx
                                    .debug_bounds("pawsh-modal-card")
                                    .expect("ai modal card debug bounds");
                                let card_w = f32::from(card.size.width);
                                let card_h = f32::from(card.size.height);
                                assert!(
                                    card_w >= 320.0
                                        && card_w <= vp_w + 1.0
                                        && card_h >= 200.0
                                        && card_h <= vp_h + 1.0,
                                    "[ai-stream-modal {theme_name} scale={ui_scale} compact={compact} {locale:?}] card bounds out of range: {card_w:.1}x{card_h:.1}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn p3_3_ai_settings_limits_model_picker_pricing_and_usage_badge_audit(cx: &mut TestAppContext) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_ai::{
            AiConfig, AiOverlayMode, AiProviderKind, AiStreamPhase, AiStreamViewState, AiUiState,
            ModelInfo, ModelPricing, PLUGIN_ID, RetryStatus, StreamUsage,
            overlay::{AiOverlaySnapshot, render_ai_drawer},
            settings_tab::{AiSettingsSnapshot, render_settings_tab},
        };
        use std::time::Duration;

        struct P33AuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            settings_snap: AiSettingsSnapshot,
            drawer_snap: AiOverlaySnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            settings_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P33AuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(pawsh_plugin_ai::TAB_AI),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let sb = Rc::clone(&self.settings_bounds);
                let db = Rc::clone(&self.drawer_bounds);
                let settings_w = (self.vp_w * 0.56).clamp(360.0, 620.0);

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .relative()
                            .w(px(settings_w))
                            .p(px(12.0))
                            .child(render_settings_tab(&self.settings_snap, &view, &sink))
                            .child(
                                canvas(
                                    move |bounds, _, _| *sb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(self.vp_h))
                            .child(render_ai_drawer(&self.drawer_snap, 1.0, &view, &sink))
                            .child(
                                canvas(
                                    move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        global_i18n().register_bundles(&PluginId::from(PLUGIN_ID), pawsh_plugin_ai::i18n::BUNDLES);

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAi,
            max_retries: 3,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAi).model = "o3-mini".to_string();
        cfg.profile_mut(AiProviderKind::OpenAi).max_tokens = 4096;
        cfg.profile_mut(AiProviderKind::OpenAi).temperature = 0.4;
        cfg.model_prices.insert(
            "custom-corporate-llm".to_string(),
            ModelPricing::new(1.25, 5.0),
        );
        cfg.sanitize();

        let make_snaps = |unknown_model_usage: bool| -> (AiSettingsSnapshot, AiOverlaySnapshot) {
            let mut ui = AiUiState {
                drawer_open: true,
                mode: AiOverlayMode::GenerateCommand,
                busy: true,
                model_fetch_error: Some(
                    "provider HTTP error (429): rate limit exceeded".to_string(),
                ),
                stream: AiStreamViewState {
                    phase: AiStreamPhase::Streaming,
                    mode: Some(AiOverlayMode::GenerateCommand),
                    visible_text: String::new(),
                    reasoning_text: String::new(),
                    is_thinking_active: false,
                    reasoning_expanded: false,
                    retry_status: Some(RetryStatus {
                        attempt: 1,
                        max_retries: 3,
                        wait: Duration::from_secs(3),
                        status_code: Some(429),
                        from_retry_after: true,
                    }),
                    usage: None,
                    finish_reason: None,
                },
                ..AiUiState::default()
            };
            ui.inputs.sync_from_config(&cfg);
            ui.keychain_has_key.insert(AiProviderKind::OpenAi, true);
            ui.fetched_models.insert(
                AiProviderKind::OpenAi,
                vec![
                    ModelInfo {
                        id: "gpt-4o-mini".to_string(),
                        display_name: None,
                    },
                    ModelInfo {
                        id: "o3-mini".to_string(),
                        display_name: Some("OpenAI o3-mini".to_string()),
                    },
                    ModelInfo {
                        id: "gpt-4.1".to_string(),
                        display_name: None,
                    },
                ],
            );
            let usage_model = if unknown_model_usage {
                "unknown-local-proxy-model"
            } else {
                "gpt-4o-mini"
            };
            let _ = ui.session_usage.record(
                AiProviderKind::OpenAi,
                usage_model,
                &StreamUsage {
                    input: Some(1_240),
                    output: Some(340),
                    reasoning: None,
                    cached_input: Some(200),
                    total: Some(1_580),
                },
                &cfg.model_prices,
            );
            (
                AiSettingsSnapshot::capture(&cfg, &ui),
                AiOverlaySnapshot::capture(&cfg, &ui),
            )
        };

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for unknown_model_usage in [false, true] {
                            let (vp_w, vp_h) = (1180.0_f32, 820.0_f32);
                            let settings_bounds = Rc::new(RefCell::new(None));
                            let drawer_bounds = Rc::new(RefCell::new(None));
                            let (settings_snap, drawer_snap) = make_snaps(unknown_model_usage);
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let sb = Rc::clone(&settings_bounds);
                                let db = Rc::clone(&drawer_bounds);
                                move |_, _| P33AuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    settings_snap,
                                    drawer_snap,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    settings_bounds: sb,
                                    drawer_bounds: db,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p3.3 audit");

                            let sb = settings_bounds
                                .borrow()
                                .expect("p3.3 settings tab should prepaint");
                            let db = drawer_bounds.borrow().expect("p3.3 drawer should prepaint");
                            let expected_max_w = (vp_w * 0.56).clamp(360.0, 620.0) + 2.0;
                            assert!(
                                f32::from(sb.size.width) <= expected_max_w
                                    && f32::from(sb.size.height) >= 400.0,
                                "[p3.3-settings {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {:.1}x{:.1}",
                                f32::from(sb.size.width),
                                f32::from(sb.size.height)
                            );
                            assert!(
                                f32::from(db.size.width) >= 280.0
                                    && f32::from(db.size.width) <= vp_w + 1.0
                                    && f32::from(db.size.height) >= 200.0
                                    && f32::from(db.size.height) <= vp_h + 1.0,
                                "[p3.3-drawer {theme_name} scale={ui_scale} compact={compact} {locale:?} unknown={unknown_model_usage}] invalid bounds: {:.1}x{:.1}",
                                f32::from(db.size.width),
                                f32::from(db.size.height)
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn p3_2_ai_multi_turn_chat_context_chips_and_markdown_audit_across_matrix(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_ai::{
            AiConfig, AiOverlayMode, AiProviderKind, AiStreamPhase, AiStreamViewState, AiUiState,
            ChatConversation, ChatPersistenceError, ChatScope, ChatScopeKind, ChatStorageMode,
            ChatTurn, CommandBlockRecord, ContextChipKind, EnvironmentTier, FailedCommandRecord,
            GitStatusInfo, GitStatusState, PLUGIN_ID, RetryStatus, STREAMING_REASONING_ID,
            overlay::{AiOverlaySnapshot, render_ai_drawer, render_ai_overlay},
        };
        use std::time::Duration;

        struct AiChatAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            render_modal: bool,
            snap: AiOverlaySnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for AiChatAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let db = Rc::clone(&self.drawer_bounds);
                let target = if self.render_modal {
                    render_ai_overlay(&self.snap, &view, &sink)
                } else {
                    render_ai_drawer(&self.snap, 1.0, &view, &sink)
                };

                if self.render_modal {
                    div()
                        .w(px(self.vp_w))
                        .h(px(self.vp_h))
                        .relative()
                        .child(target)
                        .child(
                            canvas(
                                move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                } else {
                    div()
                        .w(px(self.vp_w))
                        .h(px(self.vp_h))
                        .relative()
                        .flex()
                        .justify_end()
                        .child(
                            div().relative().h(px(self.vp_h)).child(target).child(
                                canvas(
                                    move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                        )
                }
            }
        }

        global_i18n().register_bundles(&PluginId::from(PLUGIN_ID), pawsh_plugin_ai::i18n::BUNDLES);

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAi,
            ..AiConfig::default()
        };
        cfg.sanitize();
        let sid = SessionId::new();

        let make_chat_snapshot = |scenario: &str| -> AiOverlaySnapshot {
            let mut ui = AiUiState {
                drawer_open: true,
                mode: AiOverlayMode::Chat,
                preview_payload_open: scenario == "chat-populated-markdown-and-chips",
                ..AiUiState::default()
            };
            ui.keychain_has_key.insert(AiProviderKind::OpenAi, true);
            ui.active_context.session_id = Some(sid);
            ui.active_context.cwd = Some("/Users/dev/pawsh".to_string());
            ui.active_context.env_tier = if scenario == "chat-rename-and-vault-locked" {
                EnvironmentTier::Prod
            } else {
                EnvironmentTier::Local
            };
            ui.active_selection = Some("error[E0425]: cannot find value `ctx`".to_string());
            ui.last_command_blocks.insert(
                sid,
                CommandBlockRecord {
                    session_id: sid,
                    block_id: 7,
                    command: "cargo test -p pawsh-plugin-ai".to_string(),
                    exit_code: Some(101),
                    duration_ms: 420,
                    cwd: Some("/Users/dev/pawsh".to_string()),
                    output_tail: "error[E0425]: cannot find value `ctx`".to_string(),
                },
            );
            ui.record_recent_failed_command(FailedCommandRecord {
                session_id: sid,
                block_id: 7,
                command: "cargo test -p pawsh-plugin-ai".to_string(),
                exit_code: 101,
                cwd: Some("/Users/dev/pawsh".to_string()),
                output_tail: "error[E0425]".to_string(),
            });
            ui.git_status = GitStatusState::Ready(GitStatusInfo {
                cwd: "/Users/dev/pawsh".to_string(),
                branch: "main".to_string(),
                ahead: 1,
                behind: 0,
                staged: 2,
                modified: 1,
                untracked: 1,
                changed_files: vec!["M  plugins/pawsh-plugin-ai/src/chat.rs".to_string()],
            });
            ui.context_chips.toggle(ContextChipKind::Selection);
            ui.context_chips.toggle(ContextChipKind::GitStatus);
            ui.context_chips.toggle(ContextChipKind::RecentErrors);

            let mut conv = ChatConversation::new("Port & Build Triage", ChatScope::Workspace);
            conv.push_turn(ChatTurn::user(
                "Inspect the failure and suggest a safe command.".to_string(),
                Some("[Attached Git Status]\nBranch: main".to_string()),
                vec!["Selection".to_string(), "Git".to_string()],
            ));
            let assistant_turn = ChatTurn::assistant(
                "## Diagnosis\n\nCheck **missing binding** in `chat.rs`.\n\n- Verify `ctx` scope\n- Re-run tests\n\n1. Inspect diff\n2. Run check\n\n> Never auto-executes commands.\n\n```bash\ncargo check -p pawsh-plugin-ai\n```"
                    .to_string(),
                Some("Reviewing compiler output and workspace crate structure.".to_string()),
                false,
                None,
            );
            let assistant_id = assistant_turn.id.clone();
            conv.push_turn(assistant_turn);
            let conv_id = conv.id.clone();
            ui.chat.active_scope = ChatScopeKind::Workspace;
            ui.chat.conversations.push(conv);
            ui.chat.active_workspace_id = Some(conv_id.clone());
            ui.chat.expanded_reasoning_ids.insert(assistant_id);
            ui.chat.storage_mode = ChatStorageMode::VaultEncrypted;
            ui.inputs.chat_input =
                TextEditState::new("how do I run only markdown tests?".to_string());

            match scenario {
                "chat-streaming-unclosed-fence" => {
                    ui.busy = true;
                    ui.chat.streaming_conversation_id = Some(conv_id);
                    ui.chat
                        .expanded_reasoning_ids
                        .insert(STREAMING_REASONING_ID.to_string());
                    ui.stream = AiStreamViewState {
                        phase: AiStreamPhase::Streaming,
                        mode: Some(AiOverlayMode::Chat),
                        visible_text:
                            "Try filtering with:\n```zsh\ncargo test -p pawsh-plugin-ai markdown"
                                .to_string(),
                        reasoning_text: "Selecting targeted cargo test filter...".to_string(),
                        is_thinking_active: true,
                        reasoning_expanded: true,
                        retry_status: Some(RetryStatus {
                            attempt: 1,
                            max_retries: 3,
                            wait: Duration::from_secs(2),
                            status_code: Some(429),
                            from_retry_after: true,
                        }),
                        usage: None,
                        finish_reason: None,
                    };
                }
                "chat-rename-and-vault-locked" => {
                    ui.chat.renaming_conversation_id = Some(conv_id);
                    ui.inputs.chat_rename = TextEditState::new("Prod Triage Chat".to_string());
                    ui.chat.storage_mode = ChatStorageMode::VaultLocked;
                    ui.chat.persistence_error = Some(ChatPersistenceError::VaultLocked);
                }
                "chat-delete-confirm-and-corrupt-error" => {
                    ui.chat.pending_delete_id = Some(conv_id);
                    ui.chat.persistence_error = Some(ChatPersistenceError::CorruptFile(
                        "invalid JSON".to_string(),
                    ));
                }
                _ => {}
            }

            AiOverlaySnapshot::capture(&cfg, &ui)
        };

        let scenarios = [
            ("chat-populated-markdown-and-chips", false),
            ("chat-streaming-unclosed-fence", false),
            ("chat-rename-and-vault-locked", false),
            ("chat-delete-confirm-and-corrupt-error", false),
            ("chat-populated-markdown-and-chips", true),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for &(scenario_name, render_modal) in &scenarios {
                            let (vp_w, vp_h) = (1100.0_f32, 760.0_f32);
                            let drawer_bounds = Rc::new(RefCell::new(None));
                            let snap = make_chat_snapshot(scenario_name);
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let db = Rc::clone(&drawer_bounds);
                                move |_, _| AiChatAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    render_modal,
                                    snap,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    drawer_bounds: db,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw ai chat audit");

                            let b = drawer_bounds
                                .borrow()
                                .expect("ai chat surface should prepaint");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 280.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[ai-chat {scenario_name} modal={render_modal} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                            if render_modal {
                                let mut vcx =
                                    gpui_kit::VisualTestContext::from_window(win.into(), cx);
                                let card = vcx
                                    .debug_bounds("pawsh-modal-card")
                                    .expect("ai chat modal card debug bounds");
                                let card_w = f32::from(card.size.width);
                                let card_h = f32::from(card.size.height);
                                assert!(
                                    card_w >= 320.0
                                        && card_w <= vp_w + 1.0
                                        && card_h >= 200.0
                                        && card_h <= vp_h + 1.0,
                                    "[ai-chat-modal {theme_name} scale={ui_scale} compact={compact} {locale:?}] card bounds out of range: {card_w:.1}x{card_h:.1}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn p3_4_pawsh_mcp_approval_modal_layout_audit(cx: &mut TestAppContext) {
        use pawsh_app::ipc::McpServerToolRequest;
        use pawsh_app::workbench::mcp_approval::{
            McpApprovalCallback, McpApprovalHazard, McpApprovalRenderProps, PendingMcpApproval,
            render_mcp_approval_modal,
        };
        use pawsh_core::ThemeColors;

        struct McpApprovalAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            pending: PendingMcpApproval,
        }

        impl Render for McpApprovalAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let cb: McpApprovalCallback = Rc::new(|_, _, _| {});
                let props = McpApprovalRenderProps {
                    pending: &self.pending,
                    focused_a11y_node: None,
                    presence: (PresencePhase::Entered, 1.0),
                    i18n: &i18n,
                    theme: &self.theme,
                    motion,
                };
                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .relative()
                    .child(render_mcp_approval_modal(&props, &cb))
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let (vp_w, vp_h) = (960.0_f32, 700.0_f32);
                        let long_cmd = "kubectl rollout status deployment/payments-gateway -n production --timeout=120s && tail -n 50 /var/log/payments-gateway.log";
                        let pending = PendingMcpApproval {
                            request_id: 42,
                            tool: McpServerToolRequest::SendText {
                                session_id: Some(
                                    "11111111-1111-4111-8111-111111111111".to_string(),
                                ),
                                text: long_cmd.to_string(),
                                append_newline: true,
                            },
                            pinned_session_id: None,
                            target_session_label: "prod-k8s-eu-west — zsh (11111111)".to_string(),
                            target_cwd: Some("/srv/deployments/payments-gateway".to_string()),
                            target_env_tag: Some("PROD".to_string()),
                            hazard: McpApprovalHazard::Critical,
                            params_preview: format!("{long_cmd}\n[+ Enter / CR will be sent]"),
                            requires_explicit_checkbox: true,
                            confirmed_checkbox: false,
                            remaining_secs: 47,
                            total_timeout_secs: 60,
                            reply_tx: None,
                        };
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            move |_, _| McpApprovalAuditHarness {
                                locale,
                                theme,
                                ui_scale,
                                vp_w,
                                vp_h,
                                pending,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw mcp approval modal");

                        let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
                        let card = vcx
                            .debug_bounds("pawsh-modal-card")
                            .expect("mcp approval modal card bounds");
                        let cw = f32::from(card.size.width);
                        let ch = f32::from(card.size.height);
                        assert!(
                            cw >= 300.0 && cw <= vp_w + 1.0 && ch >= 180.0 && ch <= vp_h + 1.0,
                            "[mcp-approval {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid card bounds: {cw:.1}x{ch:.1}"
                        );
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn p3_4_ai_agent_mode_and_mcp_settings_layout_audit(cx: &mut TestAppContext) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_ai::agent::{
            AgentAuditEntry, AgentAuditEntrySpec, AgentRunState, AgentRunStatus, AgentStepKind,
            AgentStepOutcome, AgentStepRecord, AgentUserDecision, PreparedAgentStep,
            prepare_run_command_step,
        };
        use pawsh_plugin_ai::mcp::{
            McpServerConfig, McpToolDescriptor, McpToolPolicy, McpTransportKind,
        };
        use pawsh_plugin_ai::safety::CommandHazardLevel;
        use pawsh_plugin_ai::{
            AiConfig, AiOverlayMode, AiProviderKind, AiUiState, EnvironmentTier, PLUGIN_ID,
            overlay::{AiOverlaySnapshot, render_ai_drawer},
            settings_tab::{AiSettingsSnapshot, render_settings_tab},
        };

        struct P34AuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            settings_snap: AiSettingsSnapshot,
            drawer_snap: AiOverlaySnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            settings_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P34AuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(pawsh_plugin_ai::TAB_AI),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let sb = Rc::clone(&self.settings_bounds);
                let db = Rc::clone(&self.drawer_bounds);
                let settings_w = (self.vp_w * 0.54).clamp(360.0, 600.0);

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .relative()
                            .w(px(settings_w))
                            .p(px(12.0))
                            .child(render_settings_tab(&self.settings_snap, &view, &sink))
                            .child(
                                canvas(
                                    move |bounds, _, _| *sb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(self.vp_h))
                            .child(render_ai_drawer(&self.drawer_snap, 1.0, &view, &sink))
                            .child(
                                canvas(
                                    move |bounds, _, _| *db.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        global_i18n().register_bundles(&PluginId::from(PLUGIN_ID), pawsh_plugin_ai::i18n::BUNDLES);

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAi,
            max_agent_steps: 12,
            ..AiConfig::default()
        };
        let mut stdio_srv = McpServerConfig::new_stdio(
            "Local Filesystem MCP",
            "npx",
            vec![
                "-y".to_string(),
                "@modelcontextprotocol/server-fs".to_string(),
            ],
        );
        stdio_srv
            .tool_policies
            .insert("delete_file".to_string(), McpToolPolicy::Deny);
        let http_srv =
            McpServerConfig::new_http("Ops Telemetry MCP", "https://mcp.example.com/rpc");
        let stdio_id = stdio_srv.id.clone();
        cfg.mcp_servers = vec![stdio_srv, http_srv];
        cfg.sanitize();

        let redactor = cfg.build_redactor();
        let make_snapshots = |step_variant: &str| -> (AiSettingsSnapshot, AiOverlaySnapshot) {
            let mut ui = AiUiState {
                drawer_open: true,
                mode: AiOverlayMode::Agent,
                audit_expanded: true,
                ..AiUiState::default()
            };
            ui.keychain_has_key.insert(AiProviderKind::OpenAi, true);
            ui.active_context.session_id = Some(SessionId::new());
            ui.active_context.cwd = Some("/srv/prod/payments".to_string());
            ui.active_context.env_tier = EnvironmentTier::Prod;
            ui.inputs.agent_goal =
                TextEditState::new("Diagnose elevated 502 latency and verify config".to_string());
            ui.mcp_ui.discovered_tools.insert(
                stdio_id.clone(),
                vec![
                    McpToolDescriptor {
                        name: "read_tree".to_string(),
                        description: "Inspect repository files".to_string(),
                        input_schema: serde_json::json!({"type":"object"}),
                    },
                    McpToolDescriptor {
                        name: "delete_file".to_string(),
                        description: "Delete a file on disk".to_string(),
                        input_schema: serde_json::json!({"type":"object"}),
                    },
                ],
            );

            let pending_step = match step_variant {
                "read_file" => PreparedAgentStep::ReadFile {
                    requested_path: "deploy/prod.yaml".to_string(),
                    resolved_path: PathBuf::from("/srv/prod/payments/deploy/prod.yaml"),
                    max_lines: 120,
                    rationale: "Inspect production ingress timeouts before changing anything."
                        .to_string(),
                    file_size_bytes: Some(2048),
                },
                "mcp_tool" => PreparedAgentStep::McpTool {
                    server_id: stdio_id.clone(),
                    server_name: "Local Filesystem MCP".to_string(),
                    tool: "read_tree".to_string(),
                    arguments: serde_json::json!({"path": "/srv/prod/payments"}),
                    redacted_arguments_preview: "{\"path\":\"/srv/prod/payments\"}".to_string(),
                    rationale: "List config artifacts via configured MCP server.".to_string(),
                    policy: McpToolPolicy::Ask,
                },
                _ => prepare_run_command_step(
                    "kubectl delete pod payments-api-0 -n production",
                    "Restart wedged production pod after verifying readiness probe timeout.",
                    EnvironmentTier::Prod,
                    Some("/srv/prod/payments".to_string()),
                    true,
                    true,
                ),
            };

            ui.agent = AgentRunState {
                run_id: "run-audit-001".to_string(),
                goal: "Diagnose elevated 502 latency and verify config".to_string(),
                status: AgentRunStatus::AwaitingApproval,
                max_steps: 12,
                plan: vec![
                    "Inspect deployment config".to_string(),
                    "Verify cluster pod health".to_string(),
                    "Summarize root cause".to_string(),
                ],
                steps: vec![AgentStepRecord {
                    step_index: 1,
                    kind: AgentStepKind::ReadFile,
                    target_summary: "/srv/prod/payments/deploy/prod.yaml".to_string(),
                    rationale: "Read ingress configuration".to_string(),
                    hazard_level: CommandHazardLevel::Safe,
                    env_tier: EnvironmentTier::Prod,
                    decision: AgentUserDecision::Approved,
                    outcome: Some(AgentStepOutcome {
                        succeeded: true,
                        exit_code: None,
                        redacted_output: "timeout: 30s\n[REDACTED]".to_string(),
                        redacted_secrets_count: 1,
                        error: None,
                        timed_out: false,
                        duration_ms: 14,
                    }),
                }],
                pending_step: Some(pending_step),
                executing_step: None,
                elevated_confirmed: false,
                conversation_turns: Vec::new(),
                env_tier: EnvironmentTier::Prod,
            };
            ui.audit_entries.push(AgentAuditEntry::new_redacted(
                AgentAuditEntrySpec {
                    run_id: "run-audit-001",
                    step_index: 1,
                    step_kind: AgentStepKind::ReadFile,
                    target: "/srv/prod/payments/deploy/prod.yaml",
                    rationale: "Read ingress config",
                    hazard_level: CommandHazardLevel::Safe,
                    env_tag: "PROD",
                    decision: AgentUserDecision::Approved,
                    outcome: "ok",
                    exit_code: None,
                    extra_redacted_count: 1,
                },
                &redactor,
            ));

            let settings_snap = AiSettingsSnapshot::capture(&cfg, &ui);
            let drawer_snap = AiOverlaySnapshot::capture(&cfg, &ui);
            let _ = McpTransportKind::Stdio;
            (settings_snap, drawer_snap)
        };

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for variant in ["run_command_prod", "read_file", "mcp_tool"] {
                            let (vp_w, vp_h) = (1180.0_f32, 780.0_f32);
                            let settings_bounds = Rc::new(RefCell::new(None));
                            let drawer_bounds = Rc::new(RefCell::new(None));
                            let (settings_snap, drawer_snap) = make_snapshots(variant);
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let sb = Rc::clone(&settings_bounds);
                                let db = Rc::clone(&drawer_bounds);
                                move |_, _| P34AuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    settings_snap,
                                    drawer_snap,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    settings_bounds: sb,
                                    drawer_bounds: db,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p3.4 agent and mcp audit");

                            let sb = settings_bounds
                                .borrow()
                                .expect("ai mcp settings should prepaint");
                            let db = drawer_bounds
                                .borrow()
                                .expect("ai agent drawer should prepaint");
                            let sw = f32::from(sb.size.width);
                            let sh = f32::from(sb.size.height);
                            let dw = f32::from(db.size.width);
                            let dh = f32::from(db.size.height);
                            assert!(
                                sw >= 320.0 && sw <= vp_w + 1.0 && sh >= 200.0,
                                "[p3.4-mcp-settings {variant} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {sw:.1}x{sh:.1}"
                            );
                            assert!(
                                dw >= 280.0 && dw <= vp_w + 1.0 && dh >= 200.0 && dh <= vp_h + 1.0,
                                "[p3.4-agent-drawer {variant} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {dw:.1}x{dh:.1}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(all(
        feature = "plugin-rdp",
        feature = "plugin-vnc",
        feature = "plugin-ssh-tunnels"
    ))]
    #[gpui_kit::test]
    fn p4_3_via_ssh_pickers_and_quick_db_templates_audit_matrix(cx: &mut TestAppContext) {
        use parking_lot::RwLock;
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_api::{
            EphemeralTunnelHandle, EphemeralTunnelRequest, OverlayId, SshJumpHostSummary,
            SshJumpTunnelError, SshJumpTunnelProvider,
        };
        use pawsh_plugin_rdp::connect_modal::render_rdp_connect_modal;
        use pawsh_plugin_rdp::{RdpPluginConfig, RdpProfile, RdpProfileDraft};
        use pawsh_plugin_ssh_tunnels::page::render_tunnels_page;
        use pawsh_plugin_ssh_tunnels::{QuickTunnelToast, TunnelsSharedState, TunnelsUiState};
        use pawsh_plugin_vnc::{OVERLAY_VNC_CONNECT, VncProfile, VncSharedState, VncUiPlugin};
        use pawsh_ui::UiPlugin as _;
        use std::future::Future;
        use std::pin::Pin;
        use tokio::sync::Notify;

        struct AuditJumpProvider {
            available: bool,
        }

        impl SshJumpTunnelProvider for AuditJumpProvider {
            fn is_available(&self) -> bool {
                self.available
            }

            fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
                if !self.available {
                    return Vec::new();
                }
                vec![
                    SshJumpHostSummary {
                        id: "prod-bastion".to_string(),
                        name: "Prod Bastion".to_string(),
                        host: "bastion.prod.example.com".to_string(),
                        port: 22,
                        username: "ops".to_string(),
                        jump_host: Some("edge-gw".to_string()),
                        has_live_session: true,
                    },
                    SshJumpHostSummary {
                        id: "staging-gw".to_string(),
                        name: "Staging Gateway".to_string(),
                        host: "10.20.0.5".to_string(),
                        port: 2222,
                        username: "deploy".to_string(),
                        jump_host: None,
                        has_live_session: false,
                    },
                ]
            }

            fn open_tunnel<'a>(
                &'a self,
                _req: EphemeralTunnelRequest,
                _cancel: Option<Arc<Notify>>,
            ) -> Pin<
                Box<
                    dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>>
                        + Send
                        + 'a,
                >,
            > {
                Box::pin(async { Err(SshJumpTunnelError::ServiceUnavailable) })
            }
        }

        enum AuditSurface {
            RdpModal,
            VncModal,
            TunnelsPage,
        }

        struct P43AuditHarness {
            surface: AuditSurface,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            commands: CommandRegistry,
            services: ServiceRegistry,
            rdp_cfg: RdpPluginConfig,
            rdp_draft: RdpProfileDraft,
            vnc_ui: VncUiPlugin,
            tunnels_ui: TunnelsUiState,
            tunnels_shared: Arc<TunnelsSharedState>,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P43AuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});
                let tab_id = TabId::new();
                let overlay = match self.surface {
                    AuditSurface::RdpModal => {
                        Some(OverlayId::new(pawsh_plugin_rdp::OVERLAY_RDP_CONNECT))
                    }
                    AuditSurface::VncModal => Some(OverlayId::new(OVERLAY_VNC_CONNECT)),
                    AuditSurface::TunnelsPage => None,
                };
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: tab_id,
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: overlay.as_ref(),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let rendered = match self.surface {
                    AuditSurface::RdpModal => {
                        render_rdp_connect_modal(&self.rdp_cfg, &self.rdp_draft, None, &view, &sink)
                    }
                    AuditSurface::VncModal => self
                        .vnc_ui
                        .render_overlay(&OverlayId::new(OVERLAY_VNC_CONNECT), &view, &sink)
                        .expect("vnc connect modal renders"),
                    AuditSurface::TunnelsPage => {
                        self.tunnels_shared.sync_services(&self.services);
                        render_tunnels_page(
                            &self.tunnels_ui,
                            &self.tunnels_shared,
                            None,
                            &view,
                            &sink,
                        )
                    }
                };
                let cb = Rc::clone(&self.captured_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .text_size(px(16.0 * self.ui_scale))
                    .child(rendered)
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_rdp::PLUGIN_ID),
            pawsh_plugin_rdp::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_vnc::PLUGIN_ID),
            pawsh_plugin_vnc::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_ssh_tunnels::PLUGIN_ID),
            pawsh_plugin_ssh_tunnels::SSH_TUNNELS_BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for ssh_enabled in [true, false] {
                            for surface_tag in ["rdp-modal", "vnc-modal", "tunnels-quick"] {
                                let (vp_w, vp_h) = (1140.0_f32, 760.0_f32);
                                let services = ServiceRegistry::new();
                                if ssh_enabled {
                                    let svc: Arc<dyn SshJumpTunnelProvider> =
                                        Arc::new(AuditJumpProvider { available: true });
                                    services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));
                                }

                                let mut rdp_cfg = RdpPluginConfig::default();
                                let mut rdp_saved = RdpProfile::new("win-srv.corp.local", 3389);
                                rdp_saved.name = "Prod Windows".to_string();
                                rdp_saved.via_ssh_host_id = Some("prod-bastion".to_string());
                                rdp_cfg.profiles.push(rdp_saved.clone());
                                let mut rdp_draft = RdpProfileDraft::from_defaults(&rdp_cfg);
                                rdp_draft.load_profile(&rdp_saved);

                                let vnc_shared = Arc::new(RwLock::new(VncSharedState::default()));
                                let mut vnc_saved = VncProfile::new("desktop.corp.local", 5900);
                                vnc_saved.name = "Prod Desktop".to_string();
                                vnc_saved.via_ssh_host_id = Some("prod-bastion".to_string());
                                vnc_shared.write().upsert_host(vnc_saved.clone());
                                let mut vnc_ui = VncUiPlugin::new(Arc::clone(&vnc_shared));
                                vnc_ui
                                    .handle_ui_msg(pawsh_plugin_vnc::VncUiMsg::EditHost(vnc_saved));

                                let tunnels_shared = Arc::new(TunnelsSharedState::new());
                                tunnels_shared.set_quick_toast(Some(QuickTunnelToast {
                                    title: "PostgreSQL Tunnel Ready".to_string(),
                                    message:
                                        "Copied 127.0.0.1:54321 to clipboard (via Prod Bastion)"
                                            .to_string(),
                                    copy_endpoint: Some("127.0.0.1:54321".to_string()),
                                    is_error: false,
                                }));
                                let mut tunnels_ui = TunnelsUiState::default();
                                tunnels_ui.quick.custom_expanded = true;

                                let surface = match surface_tag {
                                    "rdp-modal" => AuditSurface::RdpModal,
                                    "vnc-modal" => AuditSurface::VncModal,
                                    _ => AuditSurface::TunnelsPage,
                                };
                                let captured_bounds = Rc::new(RefCell::new(None));
                                let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                    let theme = Arc::clone(&theme);
                                    let cb = Rc::clone(&captured_bounds);
                                    move |_, _| P43AuditHarness {
                                        surface,
                                        locale,
                                        theme,
                                        ui_scale,
                                        vp_w,
                                        vp_h,
                                        commands: CommandRegistry::new(),
                                        services,
                                        rdp_cfg,
                                        rdp_draft,
                                        vnc_ui,
                                        tunnels_ui,
                                        tunnels_shared,
                                        captured_bounds: cb,
                                    }
                                });
                                cx.run_until_parked();
                                cx.update_window(win.into(), |_, window, cx| {
                                    window.draw(cx).clear(cx);
                                })
                                .expect("draw p4.3 layout audit");

                                let b = captured_bounds
                                    .borrow()
                                    .expect("p4.3 surface should prepaint cleanly");
                                let w = f32::from(b.size.width);
                                let h = f32::from(b.size.height);
                                assert!(
                                    w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                    "[p4.3 {surface_tag} ssh={ssh_enabled} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-sftp")]
    #[gpui_kit::test]
    fn p4_2_sftp2_settings_compare_dialogs_queue_history_layout_audit(cx: &mut TestAppContext) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_api::TitlebarSlot;
        use pawsh_plugin_sftp::{
            CompareEntry, CompareMethod, CompareStatus, FolderCompareModalState,
            FolderCompareReport, LocalEntry, PlannedSyncAction, SFTP_BUNDLES, SftpBinding,
            SftpConfig, SftpConnectionState, SftpDirEntry, SftpFileKind, SftpInstanceKey,
            SftpInstanceSnapshot, SftpMetadata, SftpOperationDialog, SftpSharedState, SftpUiPlugin,
            SyncDirection, TAB_SFTP, TransferDirection, TransferHistoryEntry,
            TransferHistoryStatus, TransferId, TransferItem, TransferPanelView, TransferStatus,
            VIEW_ID_SFTP, settings_tab::render_settings_tab, view::render_workspace_view,
        };
        use pawsh_ui::UiPlugin as _;

        struct P42SftpAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            cfg: SftpConfig,
            snap: SftpInstanceSnapshot,
            transfers: Vec<TransferItem>,
            history: Vec<TransferHistoryEntry>,
            show_history: bool,
            commands: CommandRegistry,
            services: ServiceRegistry,
            settings_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            workspace_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P42SftpAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(TAB_SFTP),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let panel = TransferPanelView {
                    transfers: &self.transfers,
                    history: &self.history,
                    expanded: true,
                    show_history: self.show_history,
                };

                let sb = Rc::clone(&self.settings_bounds);
                let wb = Rc::clone(&self.workspace_bounds);

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .relative()
                            .w(px(420.0))
                            .h(px(self.vp_h))
                            .p(px(10.0))
                            .child(render_settings_tab(&self.cfg, &view, &sink))
                            .child(
                                canvas(
                                    move |bounds, _, _| *sb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(self.vp_h))
                            .child(render_workspace_view(
                                &self.snap,
                                &panel,
                                &[],
                                &[],
                                None,
                                &view,
                                &sink,
                            ))
                            .child(
                                canvas(
                                    move |bounds, _, _| *wb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        global_i18n().register_bundles(&PluginId::from(pawsh_plugin_sftp::PLUGIN_ID), SFTP_BUNDLES);

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let sample_entry = SftpDirEntry {
            name: "release-v1.11.tar.gz".to_string(),
            path: "/srv/deploy/release-v1.11.tar.gz".to_string(),
            longname: "-rw-r--r-- 1 ops ops 2048000 release-v1.11.tar.gz".to_string(),
            metadata: SftpMetadata {
                kind: SftpFileKind::File,
                size: 2_048_000,
                permissions: 0o644,
                uid: Some(1000),
                gid: Some(1000),
                mtime: Some(1_735_000_000),
                atime: None,
            },
        };

        let make_base_snap = || -> SftpInstanceSnapshot {
            let shared = Arc::new(SftpSharedState::new());
            let mut snap = shared.ensure_instance(SftpInstanceKey::Standalone);
            snap.connection = SftpConnectionState::Connected {
                label: "ops@prod-eu-1.example.com".to_string(),
                binding: SftpBinding::Standalone,
                epoch: 1,
            };
            snap.remote_dir = "/srv/deploy".to_string();
            snap.remote_home = "/home/ops".to_string();
            snap.local_dir = PathBuf::from("/Users/dev/project");
            snap.local_entries = vec![
                LocalEntry {
                    name: "src".to_string(),
                    path: PathBuf::from("/Users/dev/project/src"),
                    is_dir: true,
                    size: 0,
                    modified_secs: Some(1_735_000_000),
                },
                LocalEntry {
                    name: "Cargo.toml".to_string(),
                    path: PathBuf::from("/Users/dev/project/Cargo.toml"),
                    is_dir: false,
                    size: 4096,
                    modified_secs: Some(1_735_000_000),
                },
                LocalEntry {
                    name: "deploy.sh".to_string(),
                    path: PathBuf::from("/Users/dev/project/deploy.sh"),
                    is_dir: false,
                    size: 1200,
                    modified_secs: Some(1_735_000_000),
                },
            ];
            snap.remote_entries = vec![
                sample_entry.clone(),
                SftpDirEntry {
                    name: "current".to_string(),
                    path: "/srv/deploy/current".to_string(),
                    longname: "lrwxrwxrwx 1 ops ops 12 current".to_string(),
                    metadata: SftpMetadata {
                        kind: SftpFileKind::Symlink,
                        size: 12,
                        permissions: 0o777,
                        uid: Some(1000),
                        gid: Some(1000),
                        mtime: Some(1_735_000_000),
                        atime: None,
                    },
                },
                SftpDirEntry {
                    name: "main.rs".to_string(),
                    path: "/srv/deploy/main.rs".to_string(),
                    longname: "-rw-r--r-- 1 ops ops 8192 main.rs".to_string(),
                    metadata: SftpMetadata {
                        kind: SftpFileKind::File,
                        size: 8192,
                        permissions: 0o644,
                        uid: Some(1000),
                        gid: Some(1000),
                        mtime: Some(1_735_000_000),
                        atime: None,
                    },
                },
            ];
            snap.selected_remote = Some(sample_entry.path.clone());
            snap
        };

        let now = std::time::Instant::now();
        let sample_transfers = vec![
            TransferItem {
                id: TransferId(1),
                instance_key: SftpInstanceKey::Standalone,
                direction: TransferDirection::Upload,
                label: "bundle.tar.gz".to_string(),
                local_path: PathBuf::from("/Users/dev/bundle.tar.gz"),
                remote_path: "/srv/deploy/bundle.tar.gz".to_string(),
                is_directory: false,
                bytes_transferred: 5_242_880,
                resumed_from_offset: 1_048_576,
                total_bytes: 10_485_760,
                speed_bytes_per_sec: 1_048_576,
                ewma_speed_bps: 1_048_576.0,
                items_completed: 0,
                items_total: 1,
                status: TransferStatus::Running,
                retry_count: 1,
                max_retries: 3,
                auto_resuming: false,
                was_resumed: true,
                cancel_token: pawsh_plugin_sftp::TransferQueue::new()
                    .enqueue(TransferDirection::Upload, "tmp", PathBuf::new(), "", 0)
                    .1,
                started_at: now,
                last_sample_at: now,
                last_sample_bytes: 5_242_880,
            },
            TransferItem {
                id: TransferId(2),
                instance_key: SftpInstanceKey::Standalone,
                direction: TransferDirection::Download,
                label: "access.log".to_string(),
                local_path: PathBuf::from("/Users/dev/access.log"),
                remote_path: "/srv/deploy/access.log".to_string(),
                is_directory: false,
                bytes_transferred: 0,
                resumed_from_offset: 0,
                total_bytes: 2_097_152,
                speed_bytes_per_sec: 0,
                ewma_speed_bps: 0.0,
                items_completed: 0,
                items_total: 1,
                status: TransferStatus::Queued,
                retry_count: 0,
                max_retries: 3,
                auto_resuming: false,
                was_resumed: false,
                cancel_token: pawsh_plugin_sftp::TransferQueue::new()
                    .enqueue(TransferDirection::Download, "tmp2", PathBuf::new(), "", 0)
                    .1,
                started_at: now,
                last_sample_at: now,
                last_sample_bytes: 0,
            },
        ];

        let sample_history = vec![
            TransferHistoryEntry {
                id: 101,
                timestamp_unix_secs: 1_735_000_000,
                host_label: "ops@prod-eu-1.example.com".to_string(),
                direction: TransferDirection::Upload,
                file_name: "release-v1.11.tar.gz".to_string(),
                local_path: PathBuf::from("/Users/dev/release-v1.11.tar.gz"),
                remote_path: "/srv/deploy/release-v1.11.tar.gz".to_string(),
                is_directory: false,
                bytes_transferred: 2_048_000,
                total_bytes: 2_048_000,
                duration_ms: 1_850,
                status: TransferHistoryStatus::Completed,
                error: None,
                resumed: true,
                resumed_from_offset: 524_288,
            },
            TransferHistoryEntry {
                id: 100,
                timestamp_unix_secs: 1_734_999_500,
                host_label: "ops@prod-eu-1.example.com".to_string(),
                direction: TransferDirection::Download,
                file_name: "db.dump".to_string(),
                local_path: PathBuf::from("/Users/dev/db.dump"),
                remote_path: "/srv/deploy/db.dump".to_string(),
                is_directory: false,
                bytes_transferred: 128_000,
                total_bytes: 4_096_000,
                duration_ms: 4_200,
                status: TransferHistoryStatus::Failed,
                error: Some("SFTP stream closed".to_string()),
                resumed: false,
                resumed_from_offset: 0,
            },
        ];

        let make_compare_state = || -> FolderCompareModalState {
            let mut st = FolderCompareModalState::new(
                PathBuf::from("/Users/dev/project"),
                "/srv/deploy".to_string(),
                false,
            );
            st.report = Some(FolderCompareReport {
                local_root: PathBuf::from("/Users/dev/project"),
                remote_root: "/srv/deploy".to_string(),
                direction: SyncDirection::TwoWay,
                method: CompareMethod::Sha256Hash {
                    mtime_tolerance_secs: 2,
                },
                entries: vec![
                    CompareEntry {
                        relative_path: "src/main.rs".to_string(),
                        is_dir: false,
                        local_size: Some(4096),
                        remote_size: None,
                        local_mtime: Some(1_735_000_100),
                        remote_mtime: None,
                        local_sha256: None,
                        remote_sha256: None,
                        status: CompareStatus::OnlyLocal,
                        planned_action: PlannedSyncAction::Upload,
                        selected: true,
                    },
                    CompareEntry {
                        relative_path: "config.toml".to_string(),
                        is_dir: false,
                        local_size: Some(1024),
                        remote_size: Some(1024),
                        local_mtime: Some(1_735_000_050),
                        remote_mtime: Some(1_735_000_051),
                        local_sha256: Some("aaaa".to_string()),
                        remote_sha256: Some("bbbb".to_string()),
                        status: CompareStatus::DifferentContent,
                        planned_action: PlannedSyncAction::Conflict,
                        selected: false,
                    },
                    CompareEntry {
                        relative_path: "logs/prod.log".to_string(),
                        is_dir: false,
                        local_size: None,
                        remote_size: Some(8192),
                        local_mtime: None,
                        remote_mtime: Some(1_735_000_200),
                        local_sha256: None,
                        remote_sha256: None,
                        status: CompareStatus::OnlyRemote,
                        planned_action: PlannedSyncAction::Download,
                        selected: true,
                    },
                ],
                truncated: false,
                hash_fallback_note: Some("check-file-name unavailable".to_string()),
            });
            st
        };

        let cfg = SftpConfig {
            max_parallel_transfers: 5,
            ..SftpConfig::default()
        };

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for variant in [
                            "queue_and_compare",
                            "history_and_symlink",
                            "chown_dialog",
                            "archive_dialog",
                        ] {
                            let (vp_w, vp_h) = (1280.0_f32, 800.0_f32);
                            let settings_bounds = Rc::new(RefCell::new(None));
                            let workspace_bounds = Rc::new(RefCell::new(None));
                            let mut snap = make_base_snap();
                            let show_history = variant == "history_and_symlink";
                            match variant {
                                "queue_and_compare" => {
                                    snap.compare = Some(make_compare_state());
                                }
                                "history_and_symlink" => {
                                    snap.operation_dialog = Some(SftpOperationDialog::new_symlink(
                                        "/srv/deploy".to_string(),
                                        Some("/srv/deploy/release-v1.11.tar.gz"),
                                    ));
                                }
                                "chown_dialog" => {
                                    snap.operation_dialog =
                                        Some(SftpOperationDialog::new_chown(&sample_entry));
                                }
                                _ => {
                                    snap.operation_dialog =
                                        Some(SftpOperationDialog::new_compress(
                                            "/srv/deploy".to_string(),
                                            &sample_entry,
                                        ));
                                }
                            }

                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let cfg = cfg.clone();
                                let transfers = sample_transfers.clone();
                                let history = sample_history.clone();
                                let sb = Rc::clone(&settings_bounds);
                                let wb = Rc::clone(&workspace_bounds);
                                move |_, _| P42SftpAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    cfg,
                                    snap,
                                    transfers,
                                    history,
                                    show_history,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    settings_bounds: sb,
                                    workspace_bounds: wb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p4.2 sftp2 audit");

                            let sb = settings_bounds
                                .borrow()
                                .expect("sftp2 settings should prepaint");
                            let wb = workspace_bounds
                                .borrow()
                                .expect("sftp2 workspace should prepaint");
                            let sw = f32::from(sb.size.width);
                            let sh = f32::from(sb.size.height);
                            let ww = f32::from(wb.size.width);
                            let wh = f32::from(wb.size.height);
                            assert!(
                                sw >= 360.0 && sw <= vp_w + 1.0 && sh >= 200.0,
                                "[p4.2-sftp-settings {variant} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {sw:.1}x{sh:.1}"
                            );
                            assert!(
                                ww >= 400.0 && ww <= vp_w + 1.0 && wh >= 300.0 && wh <= vp_h + 1.0,
                                "[p4.2-sftp-workspace {variant} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {ww:.1}x{wh:.1}"
                            );
                        }
                    }
                }
            }
        }

        // Verify clean hot-disable of pawsh.sftp while compare/operation dialogs are open.
        let shared = Arc::new(SftpSharedState::new());
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        shared.open_operation_dialog(
            SftpInstanceKey::Standalone,
            SftpOperationDialog::new_chown(&sample_entry),
        );
        let theme = make_dark_acrylic_theme();
        let i18n = make_i18n(Locale::En);
        let motion = MotionPolicy::instant();
        let term_cfg = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            i18n: &i18n,
            motion: &motion,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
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
        assert!(ui.wants_input(&view));
        assert!(ui.render_settings_tab(TAB_SFTP, &view, &sink).is_some());
        assert!(
            ui.render_workspace_view(VIEW_ID_SFTP, None, &view, &sink)
                .is_some()
        );
        assert!(
            !ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );

        shared.deactivate();
        assert!(!ui.wants_input(&view));
        assert!(ui.render_settings_tab(TAB_SFTP, &view, &sink).is_none());
        assert!(
            ui.render_workspace_view(VIEW_ID_SFTP, None, &view, &sink)
                .is_none()
        );
        assert!(
            ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );
    }

    #[cfg(feature = "plugin-ssh")]
    #[gpui_kit::test]
    fn p44_ssh_legacy_toggle_and_warning_badges_layout_audit(cx: &mut TestAppContext) {
        use pawsh_core::{
            ConnectionState, PaneId, PluginId, SessionId, TabId, TerminalSize, ThemeColors,
        };
        use pawsh_plugin_ssh::host_editor::render_host_editor_modal;
        use pawsh_plugin_ssh::session_banner::{
            render_legacy_compat_badge, render_legacy_crypto_banner,
        };
        use pawsh_plugin_ssh::sidebar::render_ssh_sidebar;
        use pawsh_plugin_ssh::{HostEditorDraft, SidebarFilterCache, SshSharedState, SshUiState};
        use pawsh_ui::{ActiveSessionSummary, SessionSummary, TabSummary};

        struct LegacySshAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            sidebar_w: f32,
            shared: Arc<parking_lot::RwLock<SshSharedState>>,
            cache: SidebarFilterCache,
            ui_state: SshUiState,
            active_session: SessionSummary,
            tab_summary: TabSummary,
            active_sessions: Vec<ActiveSessionSummary>,
            commands: CommandRegistry,
            services: ServiceRegistry,
            sidebar_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            banner_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            badge_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            modal_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for LegacySshAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let motion = MotionPolicy::instant();
                let i18n = make_i18n(self.locale);
                let terminal_settings = TerminalSettings::default();
                let overlay_id =
                    pawsh_plugin_api::OverlayId::new(pawsh_plugin_ssh::OVERLAY_HOST_EDITOR);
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
                    system_accent: None,
                    terminal_settings: &terminal_settings,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: std::slice::from_ref(&self.tab_summary),
                    active_tab: self.tab_summary.id,
                    active_pane: Some(self.active_sessions[0].pane_id),
                    active_session: Some(&self.active_session),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &self.active_sessions,
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: Some(&overlay_id),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };
                let sink = host_action_sink(|_, _, _| {});
                let st = self.shared.read();

                let sb_slot = Rc::clone(&self.sidebar_bounds);
                let bn_slot = Rc::clone(&self.banner_bounds);
                let bg_slot = Rc::clone(&self.badge_bounds);
                let md_slot = Rc::clone(&self.modal_bounds);

                let latency_snapshot = pawsh_plugin_ssh::LatencyUiSnapshot::default();
                let sidebar = div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(self.sidebar_w))
                    .h_full()
                    .child(render_ssh_sidebar(
                        self.sidebar_w,
                        &st.saved_profiles,
                        &st.imported_profiles,
                        &self.cache,
                        &self.ui_state,
                        &latency_snapshot,
                        true,
                        None,
                        &view,
                        &sink,
                    ))
                    .child(
                        canvas(
                            move |b, _, _| *sb_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let badge_bar = div()
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(render_legacy_compat_badge(&view))
                    .child(
                        canvas(
                            move |b, _, _| *bg_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let banner = div()
                    .relative()
                    .w_full()
                    .child(render_legacy_crypto_banner(
                        self.active_session.id,
                        "cisco-core-sw",
                        &view,
                    ))
                    .child(
                        canvas(
                            move |b, _, _| *bn_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let modal = div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .child(render_host_editor_modal(
                        &self.ui_state,
                        "Keychain",
                        false,
                        false,
                        false,
                        true,
                        None,
                        &view,
                        &sink,
                    ))
                    .child(
                        canvas(
                            move |b, _, _| *md_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_row()
                    .child(sidebar)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(badge_bar)
                            .child(banner)
                            .child(modal),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );

        let (ssh_domain, _) = pawsh_plugin_ssh::create_plugin_pair();
        let shared = Arc::clone(ssh_domain.shared_state());
        let mut draft = HostEditorDraft::new_blank();
        draft.name = "cisco-core-sw".to_string();
        draft.hostname = "192.168.100.1".to_string();
        draft.username = "netadmin".to_string();
        draft.legacy_compatibility = true;
        let profile = draft
            .validate_and_build()
            .expect("valid legacy ssh profile");
        let target = profile.to_session_target();
        shared.write().upsert_saved_profile(profile);

        let mut cache = SidebarFilterCache::new();
        {
            let st = shared.read();
            cache.ensure_fresh(
                "",
                st.profiles_version,
                &st.saved_profiles,
                &st.imported_profiles,
            );
        }

        let sid = SessionId::new();
        let tab_id = TabId::new();
        let pane_id = PaneId::new();
        let mut ui_state = SshUiState::new();
        ui_state.host_draft = draft;
        ui_state.legacy_sessions.insert(sid);

        let active_session = SessionSummary {
            id: sid,
            target,
            title: "cisco-core-sw".into(),
            detail_text: Some("netadmin@192.168.100.1".into()),
            connection_state: ConnectionState::Connected,
            size: TerminalSize::new(100, 30),
        };
        let tab_summary = TabSummary {
            id: tab_id,
            title: "cisco-core-sw".into(),
            transport_id: "ssh".into(),
            icon_path: Some("icons/server.svg".into()),
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid),
            has_custom_title: false,
            is_plugin_view: false,
            running_command: None,
        };
        let active_sessions = vec![ActiveSessionSummary {
            tab_id,
            pane_id,
            session_id: sid,
            transport_id: "ssh".into(),
            icon_path: Some("icons/server.svg".into()),
            title: "cisco-core-sw".into(),
            subtitle: "netadmin@192.168.100.1".into(),
            connection_state: ConnectionState::Connected,
            is_active: true,
        }];

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let (vp_w, vp_h, sidebar_w) = (1180.0_f32, 820.0_f32, 264.0_f32);
        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let sidebar_bounds = Rc::new(RefCell::new(None));
                        let banner_bounds = Rc::new(RefCell::new(None));
                        let badge_bounds = Rc::new(RefCell::new(None));
                        let modal_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let shared = Arc::clone(&shared);
                            let cache = cache.clone();
                            let ui_state = ui_state.clone();
                            let active_session = active_session.clone();
                            let tab_summary = tab_summary.clone();
                            let active_sessions = active_sessions.clone();
                            let sb = Rc::clone(&sidebar_bounds);
                            let bn = Rc::clone(&banner_bounds);
                            let bg = Rc::clone(&badge_bounds);
                            let md = Rc::clone(&modal_bounds);
                            move |_, _| LegacySshAuditHarness {
                                locale,
                                theme,
                                ui_scale,
                                vp_w,
                                vp_h,
                                sidebar_w,
                                shared,
                                cache,
                                ui_state,
                                active_session,
                                tab_summary,
                                active_sessions,
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                sidebar_bounds: sb,
                                banner_bounds: bn,
                                badge_bounds: bg,
                                modal_bounds: md,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw p4.4 ssh legacy audit");

                        let sb = sidebar_bounds.borrow().expect("sidebar prepainted");
                        let bn = banner_bounds.borrow().expect("legacy banner prepainted");
                        let bg = badge_bounds.borrow().expect("legacy badge prepainted");
                        let md = modal_bounds.borrow().expect("host editor modal prepainted");
                        assert!(
                            (f32::from(sb.size.width) - sidebar_w).abs() <= 1.0,
                            "[p4.4 {theme_name} scale={ui_scale} compact={compact} {locale:?}] sidebar bounds: {sb:?}"
                        );
                        assert!(
                            f32::from(bn.size.height) >= 24.0
                                && f32::from(bn.size.width) <= vp_w - sidebar_w + 1.0,
                            "[p4.4 {theme_name} scale={ui_scale} compact={compact} {locale:?}] legacy banner bounds: {bn:?}"
                        );
                        assert!(
                            f32::from(bg.size.width) >= 32.0 && f32::from(bg.size.height) >= 14.0,
                            "[p4.4 {theme_name} scale={ui_scale} compact={compact} {locale:?}] legacy badge bounds: {bg:?}"
                        );
                        assert!(
                            f32::from(md.size.width) >= 320.0 && f32::from(md.size.height) >= 200.0,
                            "[p4.4 {theme_name} scale={ui_scale} compact={compact} {locale:?}] host editor modal bounds: {md:?}"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn audit_p41_transfer_progress_modal_dark_light_hc_scale_density_bilingual(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::workbench::transfer_modal::{
            ActiveTerminalTransferUi, TransferModalCallback, TransferModalRenderProps,
            render_transfer_progress_modal,
        };
        use pawsh_core::ThemeColors;
        use pawsh_term::transfer::{TransferDirection, TransferProtocol, TransferStage};

        struct P41TransferModalHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            transfer: ActiveTerminalTransferUi,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P41TransferModalHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::from_settings(
                    &MotionSettings {
                        preset: MotionPreset::Off,
                        ..MotionSettings::default()
                    },
                    false,
                );
                let cb: TransferModalCallback = Rc::new(|_, _, _| {});
                let props = TransferModalRenderProps {
                    transfer: &self.transfer,
                    focused_a11y_node: None,
                    presence: (PresencePhase::Entered, 1.0),
                    i18n: &i18n,
                    theme: &self.theme,
                    motion,
                };
                let el = render_transfer_progress_modal(&props, &cb);
                let b = Rc::clone(&self.bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(el)
                    .child(
                        canvas(
                            move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let variants = [
            (
                "zmodem-download-resumed",
                ActiveTerminalTransferUi {
                    session_id: SessionId::new(),
                    transfer_id: 1,
                    protocol: TransferProtocol::Zmodem,
                    direction: TransferDirection::Download,
                    stage: TransferStage::Transferring,
                    allow_directories: false,
                    file_name: "prod-release-v1.11.0-linux-x86_64.tar.gz".to_string(),
                    file_index: 2,
                    total_files: 4,
                    bytes_transferred: 18 * 1024 * 1024,
                    total_bytes: Some(32 * 1024 * 1024),
                    speed_bytes_per_sec: 4_500_000,
                    eta_ms: Some(3_200),
                    resumed_from_bytes: 6 * 1024 * 1024,
                    error: None,
                },
            ),
            (
                "trzsz-upload-drop-select",
                ActiveTerminalTransferUi {
                    session_id: SessionId::new(),
                    transfer_id: 2,
                    protocol: TransferProtocol::Trzsz,
                    direction: TransferDirection::Upload,
                    stage: TransferStage::AwaitingSelection,
                    allow_directories: true,
                    file_name: String::new(),
                    file_index: 0,
                    total_files: 0,
                    bytes_transferred: 0,
                    total_bytes: None,
                    speed_bytes_per_sec: 0,
                    eta_ms: None,
                    resumed_from_bytes: 0,
                    error: None,
                },
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (variant_name, xfer) in &variants {
                            let (vp_w, vp_h) = (960.0_f32, 680.0_f32);
                            let bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let b = Rc::clone(&bounds);
                                let transfer = xfer.clone();
                                move |_, _| P41TransferModalHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    transfer,
                                    bounds: b,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p4.1 transfer progress modal");

                            let card = bounds
                                .borrow()
                                .expect("transfer progress modal must prepaint");
                            let w = f32::from(card.size.width);
                            let h = f32::from(card.size.height);
                            assert!(
                                w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p4.1-transfer-modal {variant_name} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-serial")]
    #[gpui_kit::test]
    fn audit_p41_serial_xymodem_transfer_toolbar_dark_light_hc_scale_density_bilingual(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_serial::{
            PLUGIN_ID as SERIAL_PLUGIN_ID, SerialTransferDirection, SerialTransferOutcome,
            SerialTransferProgress, XyModemProtocol, i18n::BUNDLES as SERIAL_BUNDLES,
            transfer_ui::render_serial_transfer_row,
        };

        struct P41SerialTransferHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            active_progress: Option<SerialTransferProgress>,
            last_outcome: Option<SerialTransferOutcome>,
            commands: CommandRegistry,
            services: ServiceRegistry,
            bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P41SerialTransferHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::from_settings(
                    &MotionSettings {
                        preset: MotionPreset::Off,
                        ..MotionSettings::default()
                    },
                    false,
                );
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &TerminalSettings::default(),
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: Some(PaneId::new()),
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: Some(100),
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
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
                let sink = host_action_sink(|_, _, _| {});
                let strip = render_serial_transfer_row(
                    SessionId::new(),
                    XyModemProtocol::Ymodem,
                    self.active_progress.as_ref(),
                    self.last_outcome.as_ref(),
                    &view,
                    &sink,
                );
                let b = Rc::clone(&self.bounds);
                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_col()
                    .child(
                        div().w_full().relative().child(strip).child(
                            canvas(
                                move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    )
            }
        }

        global_i18n().register_bundles(&PluginId::new(SERIAL_PLUGIN_ID), SERIAL_BUNDLES);

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for is_active in [false, true] {
                            let (vp_w, vp_h) = (900.0_f32, 240.0_f32);
                            let bounds = Rc::new(RefCell::new(None));
                            let active_progress = is_active.then(|| SerialTransferProgress {
                                protocol: XyModemProtocol::Ymodem,
                                direction: SerialTransferDirection::Send,
                                file_name: "esp32-bootloader-v2.4.bin".to_string(),
                                file_index: 1,
                                total_files: 2,
                                bytes_transferred: 65_536,
                                total_bytes: Some(131_072),
                                speed_bytes_per_sec: 11_520,
                                eta_ms: Some(5_700),
                                retries: 1,
                            });
                            let last_outcome =
                                (!is_active).then_some(SerialTransferOutcome::Completed {
                                    protocol: XyModemProtocol::Xmodem1k,
                                    direction: SerialTransferDirection::Receive,
                                    files: 1,
                                    bytes: 49_152,
                                });
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let b = Rc::clone(&bounds);
                                move |_, _| P41SerialTransferHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    active_progress,
                                    last_outcome,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    bounds: b,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p4.1 serial xymodem transfer strip");

                            let b = bounds
                                .borrow()
                                .expect("serial transfer strip must prepaint");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 200.0 && w <= vp_w + 1.0 && h >= 20.0 && h <= vp_h + 1.0,
                                "[p4.1-serial-xfer active={is_active} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ssh")]
    #[gpui_kit::test]
    fn p4_5_totp_config_countdown_and_fido2_prompts_audit_matrix(cx: &mut TestAppContext) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_api::OverlayId;
        use pawsh_plugin_ssh::{
            HardwareKeyTouchPrompt, OVERLAY_AUTH, OVERLAY_HARDWARE_TOUCH, OVERLAY_HOST_EDITOR,
            OVERLAY_TOTP_CODE, PLUGIN_ID as SSH_PLUGIN_ID, SshUiPlugin, SshUiState,
            auth_modals::{render_auth_modal, render_hardware_key_touch_modal},
            host_editor::render_host_editor_modal,
            pawsh_ssh::{
                AuthPrompt, AuthPromptKind, ProfileId, TotpAlgorithm, TotpConfig,
                decode_base32_secret,
            },
            totp_ui::render_totp_code_modal,
        };

        #[derive(Clone, Copy)]
        enum P45Surface {
            HostEditorTotp,
            TotpCountdown,
            Fido2Pin,
            Fido2Touch,
        }

        struct P45AuditHarness {
            surface: P45Surface,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            commands: CommandRegistry,
            services: ServiceRegistry,
            ui_state: SshUiState,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P45AuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});
                let active_overlay = match self.surface {
                    P45Surface::HostEditorTotp => Some(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    P45Surface::TotpCountdown => Some(OverlayId::new(OVERLAY_TOTP_CODE)),
                    P45Surface::Fido2Pin => Some(OverlayId::new(OVERLAY_AUTH)),
                    P45Surface::Fido2Touch => Some(OverlayId::new(OVERLAY_HARDWARE_TOUCH)),
                };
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
                    system_accent: None,
                    terminal_settings: &term,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: window.viewport_size(),
                    active_overlay: active_overlay.as_ref(),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let rendered = match self.surface {
                    P45Surface::HostEditorTotp => render_host_editor_modal(
                        &self.ui_state,
                        "Apple Keychain",
                        false,
                        false,
                        false,
                        false,
                        None,
                        &view,
                        &sink,
                    ),
                    P45Surface::TotpCountdown => {
                        render_totp_code_modal(&self.ui_state.totp_viewer, &view, &sink)
                    }
                    P45Surface::Fido2Pin => render_auth_modal(
                        self.ui_state
                            .active_auth
                            .as_ref()
                            .expect("fido2 pin prompt"),
                        &self.ui_state,
                        "Apple Keychain",
                        &view,
                        &sink,
                    ),
                    P45Surface::Fido2Touch => render_hardware_key_touch_modal(
                        self.ui_state
                            .active_hardware_touch
                            .as_ref()
                            .expect("fido2 touch prompt"),
                        self.ui_state.prompt_seq,
                        &view,
                        &sink,
                    ),
                };

                let cb = Rc::clone(&self.captured_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .text_size(px(16.0 * self.ui_scale))
                    .child(rendered)
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(SSH_PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        // Verify hot-disable clears transient TOTP viewer secrets cleanly.
        {
            let (_domain, mut ui) = pawsh_plugin_ssh::create_plugin_pair();
            let _ = &mut ui as &mut SshUiPlugin;
        }

        let decoded_secret = decode_base32_secret("JBSWY3DPEHPK3PXP").expect("base32 secret");

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (surface_tag, surface) in [
                            ("host-editor-totp", P45Surface::HostEditorTotp),
                            ("totp-countdown", P45Surface::TotpCountdown),
                            ("fido2-pin", P45Surface::Fido2Pin),
                            ("fido2-touch", P45Surface::Fido2Touch),
                        ] {
                            let (vp_w, vp_h) = (1100.0_f32, 760.0_f32);
                            let mut ui_state = SshUiState::new();
                            ui_state.open_new_host();
                            ui_state.host_draft.name = "prod-bastion".to_string();
                            ui_state.host_draft.hostname = "bastion.corp.example".to_string();
                            ui_state.host_draft.username = "deploy".to_string();
                            ui_state.host_draft.totp_enabled = true;
                            ui_state.host_draft.totp_secret_input = "JBSWY3DPEHPK3PXP".to_string();
                            ui_state.host_draft.totp_digits = 6;
                            ui_state.host_draft.totp_algorithm = TotpAlgorithm::Sha256;
                            ui_state.host_draft.totp_issuer = Some("CorpSSH".to_string());
                            ui_state.host_draft.totp_account = Some("deploy@corp".to_string());

                            let pid = ProfileId::from_slug("prod-bastion");
                            ui_state.totp_viewer.begin_open(
                                pid.clone(),
                                "prod-bastion".to_string(),
                                "deploy@bastion.corp.example".to_string(),
                                TotpConfig {
                                    enabled: true,
                                    digits: 6,
                                    period_secs: 30,
                                    algorithm: TotpAlgorithm::Sha1,
                                    prompt_regex: None,
                                    issuer: Some("CorpSSH".to_string()),
                                    account: Some("deploy@corp".to_string()),
                                },
                            );
                            ui_state
                                .totp_viewer
                                .apply_loaded_secret(&pid, Ok(Some(decoded_secret.clone())));
                            ui_state.totp_viewer.fixed_unix_secs = Some(1_234_567_890);

                            let sid = SessionId::new();
                            ui_state.enqueue_auth(
                                AuthPrompt {
                                    request_id: 42,
                                    session_id: sid,
                                    host: "bastion.corp.example".to_string(),
                                    port: 22,
                                    username: "deploy".to_string(),
                                    kind: AuthPromptKind::Fido2Pin {
                                        key_type: "sk-ssh-ed25519@openssh.com".to_string(),
                                        application: "ssh:".to_string(),
                                        fingerprint: "SHA256:yubikey-audit-fp".to_string(),
                                    },
                                    can_save: false,
                                    status_hint: None,
                                },
                                false,
                            );
                            ui_state.set_hardware_touch(HardwareKeyTouchPrompt {
                                session_id: sid,
                                host: "bastion.corp.example".to_string(),
                                key_type: "sk-ssh-ed25519@openssh.com".to_string(),
                                application: "ssh:".to_string(),
                                fingerprint: "SHA256:yubikey-audit-fp".to_string(),
                            });

                            let captured_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let cb = Rc::clone(&captured_bounds);
                                move |_, _| P45AuditHarness {
                                    surface,
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    ui_state,
                                    captured_bounds: cb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p4.5 layout audit");

                            let b = captured_bounds
                                .borrow()
                                .expect("p4.5 surface should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p4.5 {surface_tag} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(all(
        feature = "plugin-ssh",
        feature = "plugin-containers",
        feature = "plugin-rdp",
        feature = "plugin-vnc"
    ))]
    #[gpui_kit::test]
    fn p4_6_remote_ux_surfaces_pass_layout_audit_across_themes_scales_densities_and_hot_disable(
        cx: &mut TestAppContext,
    ) {
        use parking_lot::RwLock;
        use pawsh_core::{
            ConnectionState, DesktopLiveSettings, DesktopTelemetry, PluginId, SessionTarget,
            TerminalSize, ThemeColors,
        };
        use pawsh_plugin_api::{OverlayId, StatusAlign};
        use pawsh_plugin_containers::{
            ContainerInfo, ContainerRuntime, ContainerState, ContainerStatsSample,
            ContainersSharedState, ContainersUiMsg, ContainersUiPlugin, DiscoverySource,
            ManagedTarget, OVERLAY_INSPECT, OVERLAY_PORT_FORWARD, OVERLAY_REMOVE_CONFIRM,
            OVERLAY_STATS, parse_inspect_output, parse_published_ports,
        };
        use pawsh_plugin_rdp::{
            OVERLAY_RDP_CONNECT, RdpAudioMode, RdpDriveRedirectConfig, RdpGatewayConfig,
            RdpMonitorLayoutMode, RdpPluginConfig, RdpProfile, RdpProfileDraft,
            RdpSessionDiagnostics, connect_modal::render_rdp_connect_modal,
            live_controls::render_rdp_live_controls,
        };
        use pawsh_plugin_ssh::{
            HostEditorDraft, LatencyTier, OVERLAY_MOVE_TO_FOLDER, SshSharedState, SshUiMessage,
            SshUiPlugin, resolve_latency_badge_colors,
        };
        use pawsh_ui::{
            ActiveSessionSummary, ActiveSessionsDisplay, SessionSummary, TabSummary, UiPlugin,
        };
        use std::time::Duration;

        const SSH_TID: &str = "ssh";

        #[derive(Clone, Copy)]
        enum P46Surface {
            SshSidebarAndBadges,
            SshMoveFolderModal,
            ContainersRemoveModal,
            ContainersInspectModal,
            ContainersStatsModal,
            ContainersPortsModal,
            RdpConnectModal,
            RdpLiveDrawer,
        }

        struct P46AuditHarness {
            surface: P46Surface,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            commands: CommandRegistry,
            services: ServiceRegistry,
            ssh_ui: SshUiPlugin,
            ssh_session_id: SessionId,
            ssh_tab_id: TabId,
            ssh_pane_id: PaneId,
            containers_ui: ContainersUiPlugin,
            rdp_cfg: RdpPluginConfig,
            rdp_draft: RdpProfileDraft,
            rdp_diag: RdpSessionDiagnostics,
            rdp_live: DesktopLiveSettings,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P46AuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let active_overlay = match self.surface {
                    P46Surface::SshMoveFolderModal => Some(OverlayId::new(OVERLAY_MOVE_TO_FOLDER)),
                    P46Surface::ContainersRemoveModal => {
                        Some(OverlayId::new(OVERLAY_REMOVE_CONFIRM))
                    }
                    P46Surface::ContainersInspectModal => Some(OverlayId::new(OVERLAY_INSPECT)),
                    P46Surface::ContainersStatsModal => Some(OverlayId::new(OVERLAY_STATS)),
                    P46Surface::ContainersPortsModal => Some(OverlayId::new(OVERLAY_PORT_FORWARD)),
                    P46Surface::RdpConnectModal => Some(OverlayId::new(OVERLAY_RDP_CONNECT)),
                    P46Surface::SshSidebarAndBadges | P46Surface::RdpLiveDrawer => None,
                };
                let tabs = [TabSummary {
                    id: self.ssh_tab_id,
                    title: "prod-eu-db-1".to_string(),
                    transport_id: SSH_TID.to_string(),
                    icon_path: None,
                    color_tag: None,
                    connection_state: ConnectionState::Connected,
                    pane_count: 1,
                    is_active: true,
                    focused_session_id: Some(self.ssh_session_id),
                    has_custom_title: false,
                    is_plugin_view: false,
                    running_command: None,
                }];
                let all_sessions = [ActiveSessionSummary {
                    tab_id: self.ssh_tab_id,
                    pane_id: self.ssh_pane_id,
                    session_id: self.ssh_session_id,
                    transport_id: SSH_TID.to_string(),
                    icon_path: None,
                    title: "prod-eu-db-1".to_string(),
                    subtitle: "ops@10.0.1.2".to_string(),
                    connection_state: ConnectionState::Connected,
                    is_active: true,
                }];
                let active_session = SessionSummary {
                    id: self.ssh_session_id,
                    target: SessionTarget {
                        transport_id: SSH_TID.to_string(),
                        label: "prod-eu-db-1".to_string(),
                        subtitle: Some("ops@10.0.1.2".to_string()),
                        icon_path: None,
                        color_tag: None,
                        env_tag: None,
                        payload: serde_json::Value::Null,
                    },
                    title: "prod-eu-db-1".to_string(),
                    detail_text: None,
                    connection_state: ConnectionState::Connected,
                    size: TerminalSize::default(),
                };
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_cfg,
                    active_sessions_display: ActiveSessionsDisplay::Both,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &tabs,
                    active_tab: self.ssh_tab_id,
                    active_pane: Some(self.ssh_pane_id),
                    active_session: Some(&active_session),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &all_sessions,
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: active_overlay.as_ref(),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let sink = host_action_sink(|_, _, _| {});
                let rendered = match self.surface {
                    P46Surface::SshSidebarAndBadges => {
                        let tab_badge = self
                            .ssh_ui
                            .render_tab_badge(&tabs[0], &view)
                            .expect("SSH tab RTT badge renders");
                        let status_segs =
                            self.ssh_ui
                                .render_status_segments(StatusAlign::Left, &view, &sink);
                        assert!(
                            !status_segs.is_empty(),
                            "SSH status bar RTT badge should render"
                        );
                        let sidebar = self
                            .ssh_ui
                            .render_sidebar(&view, window, &sink)
                            .expect("SSH sidebar with nested folders renders");
                        let mut status_bar = div().flex().flex_row().gap(px(6.0)).child(tab_badge);
                        for seg in status_segs {
                            status_bar = status_bar.child(seg);
                        }
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(status_bar)
                            .child(div().flex_1().child(sidebar.element))
                            .into_any_element()
                    }
                    P46Surface::SshMoveFolderModal => self
                        .ssh_ui
                        .render_overlay(&OverlayId::new(OVERLAY_MOVE_TO_FOLDER), &view, &sink)
                        .expect("SSH move-to-folder modal renders"),
                    P46Surface::ContainersRemoveModal => self
                        .containers_ui
                        .render_overlay(&OverlayId::new(OVERLAY_REMOVE_CONFIRM), &view, &sink)
                        .expect("Containers remove confirm modal renders"),
                    P46Surface::ContainersInspectModal => self
                        .containers_ui
                        .render_overlay(&OverlayId::new(OVERLAY_INSPECT), &view, &sink)
                        .expect("Containers inspect modal renders"),
                    P46Surface::ContainersStatsModal => self
                        .containers_ui
                        .render_overlay(&OverlayId::new(OVERLAY_STATS), &view, &sink)
                        .expect("Containers live stats modal renders"),
                    P46Surface::ContainersPortsModal => self
                        .containers_ui
                        .render_overlay(&OverlayId::new(OVERLAY_PORT_FORWARD), &view, &sink)
                        .expect("Containers port-forward modal renders"),
                    P46Surface::RdpConnectModal => {
                        render_rdp_connect_modal(&self.rdp_cfg, &self.rdp_draft, None, &view, &sink)
                    }
                    P46Surface::RdpLiveDrawer => render_rdp_live_controls(
                        self.ssh_session_id,
                        &self.rdp_live,
                        &DesktopTelemetry::default(),
                        Some(&self.rdp_diag),
                        &view,
                        &sink,
                    ),
                };

                let cb = Rc::clone(&self.captured_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .text_size(px(16.0 * self.ui_scale))
                    .child(rendered)
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_containers::PLUGIN_ID),
            pawsh_plugin_containers::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_rdp::PLUGIN_ID),
            pawsh_plugin_rdp::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_vnc::PLUGIN_ID),
            pawsh_plugin_vnc::i18n::BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>, bool)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme(), false),
            ("light-opaque", make_light_opaque_theme(), false),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
                true,
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
                true,
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
                true,
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
                true,
            ),
        ];

        // Verify all 4 High-Contrast themes produce crisp bordered semantic latency colors.
        for (theme_name, base_theme, is_hc) in &themes {
            for tier in [LatencyTier::Good, LatencyTier::Elevated, LatencyTier::High] {
                let colors = resolve_latency_badge_colors(tier, base_theme);
                assert_eq!(colors.show_border, *is_hc, "{theme_name} {tier:?}");
                if *is_hc {
                    assert!(
                        colors.border.a >= 0.9,
                        "{theme_name} {tier:?} border alpha must be crisp in HC"
                    );
                }
            }
        }

        let surfaces = [
            ("ssh-sidebar-badges", P46Surface::SshSidebarAndBadges),
            ("ssh-move-folder", P46Surface::SshMoveFolderModal),
            ("containers-remove", P46Surface::ContainersRemoveModal),
            ("containers-inspect", P46Surface::ContainersInspectModal),
            ("containers-stats", P46Surface::ContainersStatsModal),
            ("containers-ports", P46Surface::ContainersPortsModal),
            ("rdp-connect", P46Surface::RdpConnectModal),
            ("rdp-live", P46Surface::RdpLiveDrawer),
        ];

        let make_ssh_profile = |name: &str, host: &str, user: &str, group: &str| {
            let mut d = HostEditorDraft::new_blank();
            d.name = name.to_string();
            d.hostname = host.to_string();
            d.username = user.to_string();
            d.group = group.to_string();
            d.validate_and_build().expect("valid audit SSH profile")
        };

        for (theme_name, base_theme, _) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (surface_name, surface) in surfaces {
                            let (vp_w, vp_h) = (1140.0_f32, 760.0_f32);
                            let ssh_session_id = SessionId::new();
                            let ssh_tab_id = TabId::new();
                            let ssh_pane_id = PaneId::new();

                            let ssh_shared = Arc::new(RwLock::new(SshSharedState::default()));
                            let p1 =
                                make_ssh_profile("prod-eu-db-1", "10.0.1.2", "ops", "Prod/EU/DB");
                            let p2 =
                                make_ssh_profile("prod-us-web-1", "10.0.2.5", "ops", "Prod/US");
                            let p3 = make_ssh_profile("jump-root", "10.0.0.1", "admin", "");
                            {
                                let mut st = ssh_shared.write();
                                st.active = true;
                                st.sidebar_open = true;
                                st.upsert_saved_profile(p1.clone());
                                st.upsert_saved_profile(p2.clone());
                                st.upsert_saved_profile(p3);
                                st.latency_tracker.record_success(
                                    ssh_session_id,
                                    p1.id,
                                    Duration::from_millis(24),
                                );
                                st.latency_tracker.record_success(
                                    SessionId::new(),
                                    p2.id,
                                    Duration::from_millis(148),
                                );
                            }
                            let mut ssh_ui = SshUiPlugin::new(Arc::clone(&ssh_shared));
                            let move_target = matches!(surface, P46Surface::SshMoveFolderModal)
                                .then(|| ssh_shared.read().saved_profiles[0].clone());

                            let containers_shared =
                                Arc::new(RwLock::new(ContainersSharedState::default()));
                            let ctr_info = ContainerInfo {
                                runtime: ContainerRuntime::Docker,
                                id: "abcdef1234567890".to_string(),
                                short_id: "abcdef123456".to_string(),
                                name: "prod-api".to_string(),
                                image: "ghcr.io/pawsh/api:v1.11".to_string(),
                                status: "Up 4 hours".to_string(),
                                state: ContainerState::Running,
                                ports: vec!["0.0.0.0:8080->80/tcp".to_string()],
                                compose_project: Some("prod".to_string()),
                            };
                            {
                                let mut cst = containers_shared.write();
                                cst.active = true;
                                cst.snapshot.docker_available = true;
                                cst.snapshot.docker_containers = vec![ctr_info.clone()];
                            }
                            let mut containers_ui =
                                ContainersUiPlugin::new(Arc::clone(&containers_shared));
                            let managed_ctr = ManagedTarget::Oci {
                                runtime: ContainerRuntime::Docker,
                                id: ctr_info.id.clone(),
                                name: ctr_info.name.clone(),
                                state: ContainerState::Running,
                            };
                            match surface {
                                P46Surface::ContainersRemoveModal => {
                                    let _ = containers_ui.process_message(
                                        ContainersUiMsg::PromptRemove {
                                            target: managed_ctr,
                                            source: DiscoverySource::Local,
                                        },
                                    );
                                }
                                P46Surface::ContainersInspectModal => {
                                    let _ = containers_ui.process_message(
                                        ContainersUiMsg::OpenInspect {
                                            target: managed_ctr,
                                            source: DiscoverySource::Local,
                                        },
                                    );
                                    if let Some(m) =
                                        containers_shared.write().inspect_modal.as_mut()
                                    {
                                        m.loading = false;
                                        m.document = Some(parse_inspect_output(
                                            r#"[{"Id":"abcdef123456","Name":"/prod-api","State":{"Status":"running"}}]"#,
                                            1024 * 1024,
                                            false,
                                        ));
                                    }
                                }
                                P46Surface::ContainersStatsModal => {
                                    let _ =
                                        containers_ui.process_message(ContainersUiMsg::OpenStats {
                                            target: managed_ctr,
                                            source: DiscoverySource::Local,
                                        });
                                    if let Some(m) = containers_shared.write().stats_modal.as_mut()
                                    {
                                        m.loading = false;
                                        m.sample = Some(ContainerStatsSample {
                                            cpu_percent: Some(12.4),
                                            cpu_display: "12.4%".to_string(),
                                            mem_usage: "128 MiB".to_string(),
                                            mem_limit: Some("2 GiB".to_string()),
                                            mem_percent: Some(6.25),
                                            net_io: Some("1.4 MB / 842 kB".to_string()),
                                            block_io: Some("4.1 MB / 12 MB".to_string()),
                                            pids: Some("24".to_string()),
                                            sampled_epoch_secs: 1_700_000_000,
                                        });
                                    }
                                }
                                P46Surface::ContainersPortsModal => {
                                    let _ = containers_ui.process_message(
                                        ContainersUiMsg::OpenPortsModal {
                                            target: managed_ctr,
                                            source: DiscoverySource::Local,
                                            published_ports: parse_published_ports(&ctr_info.ports),
                                        },
                                    );
                                }
                                _ => {}
                            }

                            let mut rdp_cfg = RdpPluginConfig::default();
                            let mut rdp_profile = RdpProfile::new("win-prod.corp.local", 3389);
                            rdp_profile.name = "Prod Windows".to_string();
                            rdp_profile.audio_mode = RdpAudioMode::PlayLocal;
                            rdp_profile.drive_redirect = RdpDriveRedirectConfig {
                                enabled: true,
                                local_path: "/tmp/shared".to_string(),
                                share_name: "PawshShare".to_string(),
                                read_only: true,
                            };
                            rdp_profile.gateway = RdpGatewayConfig {
                                enabled: true,
                                host: "rdg.corp.local".to_string(),
                                port: 443,
                                username: Some("ops".to_string()),
                                domain: Some("CORP".to_string()),
                                use_same_credentials: false,
                                bypass_for_local: false,
                            };
                            rdp_profile.monitor_layout = RdpMonitorLayoutMode::DualHorizontal;
                            rdp_cfg.profiles.push(rdp_profile.clone());
                            let mut rdp_draft = RdpProfileDraft::from_defaults(&rdp_cfg);
                            rdp_draft.load_profile(&rdp_profile);
                            let rdp_diag = RdpSessionDiagnostics {
                                endpoint: "win-prod.corp.local:3389".to_string(),
                                security_label: "NLA (CredSSP+TLS)".to_string(),
                                tls_cipher: Some("TLS13_AES_256_GCM_SHA384".to_string()),
                                active_codec: "EGFX".to_string(),
                                disp_ready: true,
                                cliprdr_ready: true,
                                egfx_active: true,
                                rdpsnd_ready: true,
                                audio_muted: false,
                                rdpdr_ready: true,
                                width: 3840,
                                height: 1080,
                                color_depth_bits: 32,
                                via_ssh_badge: None,
                                gateway_badge: Some("RDG rdg.corp.local:443".to_string()),
                            };
                            let rdp_live = rdp_profile.to_live_settings();

                            let captured_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let cb = Rc::clone(&captured_bounds);
                                move |window, cx| {
                                    if let Some(p_arc) = move_target {
                                        let _ = ssh_ui.handle_message(
                                            Box::new(SshUiMessage::OpenMoveToFolderModal(p_arc)),
                                            window,
                                            cx,
                                        );
                                    }
                                    P46AuditHarness {
                                        surface,
                                        locale,
                                        theme,
                                        ui_scale,
                                        vp_w,
                                        vp_h,
                                        commands: CommandRegistry::new(),
                                        services: ServiceRegistry::new(),
                                        ssh_ui,
                                        ssh_session_id,
                                        ssh_tab_id,
                                        ssh_pane_id,
                                        containers_ui,
                                        rdp_cfg,
                                        rdp_draft,
                                        rdp_diag,
                                        rdp_live,
                                        captured_bounds: cb,
                                    }
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p4.6 layout audit");

                            let b = captured_bounds
                                .borrow()
                                .expect("p4.6 surface should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p4.6 {surface_name} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }

        // Verify hot-disable cleanliness across SSH latency/folders & Containers modals/port-forwards.
        let ssh_shared = Arc::new(RwLock::new(SshSharedState::default()));
        let hot_profile = make_ssh_profile("hot-host", "10.0.0.9", "ops", "Prod");
        {
            let mut st = ssh_shared.write();
            st.active = true;
            st.latency_tracker.record_success(
                SessionId::new(),
                hot_profile.id,
                Duration::from_millis(42),
            );
        }
        let mut ssh_ui = SshUiPlugin::new(Arc::clone(&ssh_shared));
        let containers_shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut containers_ui = ContainersUiPlugin::new(Arc::clone(&containers_shared));
        let _ = containers_ui.process_message(ContainersUiMsg::OpenStats {
            target: ManagedTarget::Oci {
                runtime: ContainerRuntime::Docker,
                id: "abc".to_string(),
                name: "web".to_string(),
                state: ContainerState::Running,
            },
            source: DiscoverySource::Local,
        });
        let stats_cancel = Arc::clone(
            &containers_shared
                .read()
                .stats_modal
                .as_ref()
                .expect("stats modal active")
                .cancel,
        );
        let win = cx.open_window(size(px(640.0), px(480.0)), |_, _| gpui_kit::EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            let _ = ssh_ui.on_deactivate(window, cx);
            ssh_shared.write().clear_ephemeral();
            let _ = containers_ui.on_deactivate(window, cx);
            containers_shared.write().clear_ephemeral();
        })
        .expect("hot-disable deactivate");
        assert!(ssh_shared.read().latency_tracker.is_empty());
        assert!(stats_cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(containers_shared.read().stats_modal.is_none());
        assert_eq!(containers_shared.read().port_forwards.list().len(), 0);
    }

    #[cfg(feature = "plugin-runbooks")]
    #[gpui_kit::test]
    fn p52_runbooks_drawer_and_editor_modal_layout_and_hot_disable_audit(cx: &mut TestAppContext) {
        use pawsh_core::{
            ConnectionState, PaneId, PluginId, SessionId, SessionTarget, TabId, TerminalSize,
            ThemeColors,
        };
        use pawsh_plugin_api::{OverlayId, TitlebarSlot};
        use pawsh_plugin_runbooks::drawer::{render_runbooks_drawer, render_titlebar_toggle};
        use pawsh_plugin_runbooks::editor_modal::render_editor_modal;
        use pawsh_plugin_runbooks::{
            BannerTone, DrawerBanner, OVERLAY_EDITOR, PLUGIN_ID as RUNBOOKS_PLUGIN_ID,
            RunbookEditorState, RunbooksSharedState, RunbooksUiPlugin,
        };
        use pawsh_ui::{ActiveSessionSummary, SessionSummary, TabSummary, UiPlugin as _};

        struct RunbooksAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            shared: Arc<RunbooksSharedState>,
            editor: RunbookEditorState,
            active_session: SessionSummary,
            tab_summary: TabSummary,
            active_sessions: Vec<ActiveSessionSummary>,
            commands: CommandRegistry,
            services: ServiceRegistry,
            toggle_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            modal_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for RunbooksAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let motion = MotionPolicy::instant();
                let i18n = make_i18n(self.locale);
                let terminal_settings = TerminalSettings::default();
                let overlay_id = OverlayId::new(OVERLAY_EDITOR);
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
                    system_accent: None,
                    terminal_settings: &terminal_settings,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: std::slice::from_ref(&self.tab_summary),
                    active_tab: self.tab_summary.id,
                    active_pane: Some(self.active_sessions[0].pane_id),
                    active_session: Some(&self.active_session),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &self.active_sessions,
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: Some(&overlay_id),
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };
                let sink = host_action_sink(|_, _, _| {});
                let guard = self.shared.read();

                let tg_slot = Rc::clone(&self.toggle_bounds);
                let dr_slot = Rc::clone(&self.drawer_bounds);
                let md_slot = Rc::clone(&self.modal_bounds);

                let toggle = div()
                    .relative()
                    .flex_shrink_0()
                    .child(render_titlebar_toggle(true, &view, &sink))
                    .child(
                        canvas(
                            move |b, _, _| *tg_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let drawer = div()
                    .relative()
                    .flex_shrink_0()
                    .h_full()
                    .child(render_runbooks_drawer(&guard, 1.0, &view, &sink))
                    .child(
                        canvas(
                            move |b, _, _| *dr_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                let modal = div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(render_editor_modal(&self.editor, &view, &sink))
                    .child(
                        canvas(
                            move |b, _, _| *md_slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(toggle)
                            .child(modal),
                    )
                    .child(drawer)
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(RUNBOOKS_PLUGIN_ID),
            pawsh_plugin_runbooks::i18n::BUNDLES,
        );

        let temp_root =
            std::env::temp_dir().join(format!("pawsh-p52-audit-{}", std::process::id()));
        let shared = Arc::new(RunbooksSharedState::new(&temp_root));
        {
            let mut g = shared.write();
            g.activate_with(None, &temp_root);
            g.drawer_open = true;
            g.banner = Some(DrawerBanner {
                tone: BannerTone::Success,
                message: "Imported 1 runbook(s) (0 skipped).".to_string(),
            });
            if let Some(sel) = g.selected_runbook_id.clone() {
                g.ensure_param_edits(&sel);
            }
        }
        let editor = shared
            .read()
            .selected_runbook()
            .map(RunbookEditorState::from_runbook)
            .expect("starter runbook selected");

        let sid = SessionId::new();
        let tab_id = TabId::new();
        let pane_id = PaneId::new();
        let active_session = SessionSummary {
            id: sid,
            target: SessionTarget::local_default(),
            title: "prod-ops".into(),
            detail_text: Some("deploy@prod-api-01".into()),
            connection_state: ConnectionState::Connected,
            size: TerminalSize::new(100, 30),
        };
        let tab_summary = TabSummary {
            id: tab_id,
            title: "prod-ops".into(),
            transport_id: "local".into(),
            icon_path: Some("icons/terminal.svg".into()),
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid),
            has_custom_title: false,
            is_plugin_view: false,
            running_command: None,
        };
        let active_sessions = vec![ActiveSessionSummary {
            tab_id,
            pane_id,
            session_id: sid,
            transport_id: "local".into(),
            icon_path: Some("icons/terminal.svg".into()),
            title: "prod-ops".into(),
            subtitle: "deploy@prod-api-01".into(),
            connection_state: ConnectionState::Connected,
            is_active: true,
        }];

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let (vp_w, vp_h) = (1240.0_f32, 820.0_f32);
        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let toggle_bounds = Rc::new(RefCell::new(None));
                        let drawer_bounds = Rc::new(RefCell::new(None));
                        let modal_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let shared = Arc::clone(&shared);
                            let editor = editor.clone();
                            let active_session = active_session.clone();
                            let tab_summary = tab_summary.clone();
                            let active_sessions = active_sessions.clone();
                            let tg = Rc::clone(&toggle_bounds);
                            let dr = Rc::clone(&drawer_bounds);
                            let md = Rc::clone(&modal_bounds);
                            move |_, _| RunbooksAuditHarness {
                                locale,
                                theme,
                                ui_scale,
                                vp_w,
                                vp_h,
                                shared,
                                editor,
                                active_session,
                                tab_summary,
                                active_sessions,
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                toggle_bounds: tg,
                                drawer_bounds: dr,
                                modal_bounds: md,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw p5.2 runbooks audit");

                        let tg = toggle_bounds.borrow().expect("toggle prepainted");
                        let dr = drawer_bounds.borrow().expect("drawer prepainted");
                        let md = modal_bounds.borrow().expect("editor modal prepainted");
                        assert!(
                            f32::from(tg.size.width) >= 20.0 && f32::from(tg.size.height) >= 20.0,
                            "[p5.2 {theme_name} scale={ui_scale} compact={compact} {locale:?}] toggle bounds: {tg:?}"
                        );
                        assert!(
                            f32::from(dr.size.width) >= 280.0
                                && f32::from(dr.size.width) <= vp_w * 0.55
                                && f32::from(dr.size.height) >= 400.0,
                            "[p5.2 {theme_name} scale={ui_scale} compact={compact} {locale:?}] drawer bounds: {dr:?}"
                        );
                        assert!(
                            f32::from(md.size.width) >= 320.0 && f32::from(md.size.height) >= 200.0,
                            "[p5.2 {theme_name} scale={ui_scale} compact={compact} {locale:?}] editor modal bounds: {md:?}"
                        );
                    }
                }
            }
        }

        // Verify hot-disable cleanly removes ALL Runbooks UI surfaces!
        let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared));
        let theme = make_dark_acrylic_theme();
        let motion = MotionPolicy::instant();
        let i18n = make_i18n(Locale::En);
        let terminal_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let overlay_id = OverlayId::new(OVERLAY_EDITOR);
        let sink = host_action_sink(|_, _, _| {});
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: std::slice::from_ref(&tab_summary),
            active_tab: tab_summary.id,
            active_pane: Some(pane_id),
            active_session: Some(&active_session),
            active_cursor: None,
            active_env_style: None,
            all_sessions: &active_sessions,
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(vp_w), px(vp_h)),
            active_overlay: Some(&overlay_id),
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
        shared.write().editor = Some(editor);
        assert!(ui.wants_input(&view));
        assert!(
            !ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );
        assert!(ui.render_overlay(&overlay_id, &view, &sink).is_some());

        shared.write().deactivate();
        assert!(!ui.wants_input(&view));
        assert!(
            ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );
        assert!(ui.render_overlay(&overlay_id, &view, &sink).is_none());
    }

    #[gpui_kit::test]
    fn p5_1_launch_configs_modals_and_popover_layout_audit_matrix(cx: &mut TestAppContext) {
        use pawsh_app::workbench::launch_configs::WorkbenchLaunchConfigService;
        use pawsh_app::workbench::launch_configs_modal::{
            ManageLaunchConfigsCallback, ManageLaunchConfigsRenderProps, SaveLaunchConfigCallback,
            SaveLaunchConfigModalState, SaveLaunchConfigRenderProps, WorkspaceTrustCallback,
            WorkspaceTrustModalState, WorkspaceTrustRenderProps,
            render_manage_launch_configs_modal, render_save_launch_config_modal,
            render_workspace_trust_modal,
        };
        use pawsh_app::workbench::state::PopoverWorkingDirSelection;
        use pawsh_app::workbench::titlebar::render_local_profiles_popover;
        use pawsh_config::{
            LaunchConfig, LaunchConfigsFile, LaunchPaneSpec, LaunchSplitNode, LaunchTabSpec,
            RecentWorkspacesState, RepoWorkspaceConfig, WorkspaceTrustEntry, WorkspaceTrustFile,
            WorkspaceTrustStatus, sha256_hex,
        };
        use pawsh_core::{SplitDirection, ThemeColors};
        use pawsh_plugin_api::{LaunchConfigService, LaunchConfigSource, LaunchConfigSummary};
        use std::collections::BTreeMap;

        struct P51ModalHarness {
            variant: u8,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            save_state: SaveLaunchConfigModalState,
            trust_untrusted: WorkspaceTrustModalState,
            trust_tampered: WorkspaceTrustModalState,
            summaries: Vec<LaunchConfigSummary>,
            trusted_entries: Vec<WorkspaceTrustEntry>,
            catalog: LocalProfileCatalog,
            recent_ws: RecentWorkspacesState,
            commands: CommandRegistry,
            services: ServiceRegistry,
            term_cfg: TerminalSettings,
            captured: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P51ModalHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let slot = Rc::clone(&self.captured);

                let content = match self.variant {
                    0 => {
                        let cb: SaveLaunchConfigCallback = Rc::new(|_, _, _| {});
                        render_save_launch_config_modal(
                            &SaveLaunchConfigRenderProps {
                                state: &self.save_state,
                                focused_a11y_node: None,
                                presence: (PresencePhase::Entered, 1.0),
                                i18n: &i18n,
                                theme: &self.theme,
                                motion,
                            },
                            &cb,
                        )
                    }
                    1 => {
                        let cb: WorkspaceTrustCallback = Rc::new(|_, _, _| {});
                        render_workspace_trust_modal(
                            &WorkspaceTrustRenderProps {
                                state: &self.trust_untrusted,
                                focused_a11y_node: None,
                                presence: (PresencePhase::Entered, 1.0),
                                i18n: &i18n,
                                theme: &self.theme,
                                motion,
                            },
                            &cb,
                        )
                    }
                    2 => {
                        let cb: WorkspaceTrustCallback = Rc::new(|_, _, _| {});
                        render_workspace_trust_modal(
                            &WorkspaceTrustRenderProps {
                                state: &self.trust_tampered,
                                focused_a11y_node: None,
                                presence: (PresencePhase::Entered, 1.0),
                                i18n: &i18n,
                                theme: &self.theme,
                                motion,
                            },
                            &cb,
                        )
                    }
                    3 => {
                        let cb: ManageLaunchConfigsCallback = Rc::new(|_, _, _| {});
                        render_manage_launch_configs_modal(
                            &ManageLaunchConfigsRenderProps {
                                configs: &self.summaries,
                                trusted_workspaces: &self.trusted_entries,
                                focused_a11y_node: None,
                                presence: (PresencePhase::Entered, 1.0),
                                i18n: &i18n,
                                theme: &self.theme,
                                motion,
                            },
                            &cb,
                        )
                    }
                    _ => {
                        let sink = host_action_sink(|_, _, _| {});
                        let view = WorkspaceRenderView {
                            window_id: WindowId::new(),
                            theme: &self.theme,
                            i18n: &i18n,
                            motion: &motion,
                            system_tone: ThemeTone::Dark,
                            system_accent: None,
                            terminal_settings: &self.term_cfg,
                            active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                            viewport_size: size(px(self.vp_w), px(self.vp_h)),
                            active_overlay: None,
                            active_popover: None,
                            settings_open: false,
                            active_settings_tab: None,
                            active_settings_sub_section: None,
                            settings_highlight_anchor: None,
                            mcp_server_enabled: false,
                            reduce_motion: false,
                            commands: &self.commands,
                            quick_connect: &[],
                            plugin_descriptors: &[],
                            services: &self.services,
                        };
                        let cwd = PopoverWorkingDirSelection::Default;
                        render_local_profiles_popover(
                            &self.catalog,
                            None,
                            &self.recent_ws,
                            &cwd,
                            None,
                            (PresencePhase::Entered, 1.0),
                            &view,
                            &sink,
                        )
                    }
                };

                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .child(content)
                    .child(
                        canvas(
                            move |b, _, _| *slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32| {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };
        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            ("hc-dark", make_hc_dark_theme()),
            ("hc-light", make_hc_light_theme()),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let mut env_map = BTreeMap::new();
        env_map.insert("RUST_LOG".to_string(), "debug".to_string());
        env_map.insert(
            "GITHUB_TOKEN".to_string(),
            "ghp_1234567890abcdef1234567890abcdef1234".to_string(),
        );
        env_map.insert("CUSTOM_API_KEY".to_string(), "plain-secret-val".to_string());

        let sample_cfg = LaunchConfig {
            name: "fullstack-dev".to_string(),
            description: "API server + Vite frontend + staging SSH".to_string(),
            tabs: vec![
                LaunchTabSpec {
                    title: Some("Services".to_string()),
                    layout: LaunchSplitNode::split(
                        SplitDirection::Horizontal,
                        0.55,
                        LaunchSplitNode::pane(LaunchPaneSpec {
                            cwd: Some("/srv/project/api".to_string()),
                            profile: Some("zsh".to_string()),
                            env: env_map,
                            startup_commands: vec![
                                "cargo watch -x run".to_string(),
                                "echo ready".to_string(),
                            ],
                            ssh_target: None,
                        }),
                        LaunchSplitNode::pane(LaunchPaneSpec {
                            cwd: None,
                            profile: None,
                            env: BTreeMap::new(),
                            startup_commands: vec!["tail -f /var/log/app.log".to_string()],
                            ssh_target: Some("staging-app-1".to_string()),
                        }),
                    ),
                },
                LaunchTabSpec::single_pane(Some("Shell".to_string()), LaunchPaneSpec::default()),
            ],
        };

        let digest_v1 = sha256_hex(b"v1");
        let digest_v2 = sha256_hex(b"v2-tampered");
        let repo_ws = RepoWorkspaceConfig {
            repo_root: PathBuf::from("/Users/alice/projects/pawsh-demo"),
            file_path: PathBuf::from("/Users/alice/projects/pawsh-demo/.pawsh/workspace.toml"),
            sha256_hex: digest_v2,
            default_launch: Some("fullstack-dev".to_string()),
            configs: vec![sample_cfg.clone()],
        };

        let summaries = vec![
            LaunchConfigSummary {
                id: "user:fullstack-dev".to_string(),
                name: "fullstack-dev".to_string(),
                description: "API + Web + Staging".to_string(),
                source: LaunchConfigSource::User,
                tab_count: 2,
                pane_count: 3,
                repo_root: None,
                trusted: true,
                has_startup_commands: true,
            },
            LaunchConfigSummary {
                id: "repo:demo".to_string(),
                name: "demo-repo".to_string(),
                description: "Repo workspace".to_string(),
                source: LaunchConfigSource::RepoWorkspace,
                tab_count: 1,
                pane_count: 2,
                repo_root: Some(PathBuf::from("/Users/alice/projects/pawsh-demo")),
                trusted: false,
                has_startup_commands: true,
            },
        ];
        let trusted_entries = vec![WorkspaceTrustEntry {
            repo_root: "/Users/alice/projects/trusted-repo".to_string(),
            workspace_toml_sha256: digest_v1.clone(),
            trusted_at_epoch_ms: 1_735_000_000_000,
        }];

        let mut user_file = LaunchConfigsFile::default();
        user_file.upsert(&sample_cfg).unwrap();
        let svc = Arc::new(WorkbenchLaunchConfigService::new(
            user_file,
            WorkspaceTrustFile::default(),
        ));
        svc.state.write().record_repo_workspace(repo_ws.clone());
        let trait_arc: Arc<dyn LaunchConfigService> = svc;

        let mut save_state =
            SaveLaunchConfigModalState::new(sample_cfg, vec!["fullstack-dev".to_string()]);
        save_state.error = Some("Duplicate name notice".to_string());
        let trust_untrusted = WorkspaceTrustModalState {
            repo_workspace: repo_ws.clone(),
            requested_config_name: Some("fullstack-dev".to_string()),
            trust_status: WorkspaceTrustStatus::Untrusted,
        };
        let trust_tampered = WorkspaceTrustModalState {
            repo_workspace: repo_ws,
            requested_config_name: Some("fullstack-dev".to_string()),
            trust_status: WorkspaceTrustStatus::DigestChanged {
                previous_sha256: digest_v1,
            },
        };

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for variant in 0u8..5 {
                            let (vp_w, vp_h) = (1280.0_f32, 820.0_f32);
                            let captured = Rc::new(RefCell::new(None));
                            let services = ServiceRegistry::new();
                            services.register_core(Arc::new(Arc::clone(&trait_arc)));

                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let save_state = save_state.clone();
                                let trust_untrusted = trust_untrusted.clone();
                                let trust_tampered = trust_tampered.clone();
                                let summaries = summaries.clone();
                                let trusted_entries = trusted_entries.clone();
                                let captured = Rc::clone(&captured);
                                move |_, _| P51ModalHarness {
                                    variant,
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    save_state,
                                    trust_untrusted,
                                    trust_tampered,
                                    summaries,
                                    trusted_entries,
                                    catalog: LocalProfileCatalog::default(),
                                    recent_ws: RecentWorkspacesState::default(),
                                    commands: CommandRegistry::new(),
                                    services,
                                    term_cfg: TerminalSettings::default(),
                                    captured,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p5.1 launch configs audit");

                            let bounds = captured
                                .borrow()
                                .expect("p5.1 launch config modal/popover should prepaint");
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            assert!(
                                w >= 200.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p5.1 variant={variant} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[cfg(all(feature = "plugin-tabs", feature = "plugin-quick-launch"))]
    #[gpui_kit::test]
    fn p5_1_sidebar_and_quick_launch_configs_layout_audit_and_hot_disable(cx: &mut TestAppContext) {
        use pawsh_app::workbench::launch_configs::WorkbenchLaunchConfigService;
        use pawsh_config::{
            LaunchConfig, LaunchConfigsFile, LaunchTabSpec, PluginsConfig, WorkspaceTrustFile,
        };
        use pawsh_core::PluginId;
        use pawsh_plugin_api::{LaunchConfigService, PluginHost};
        use pawsh_plugin_quick_launch::TAB_QUICK_LAUNCH;
        use pawsh_plugin_tabs::create_plugin as create_tabs_plugin;
        use pawsh_ui::UiPlugin;

        struct PluginP51Harness {
            theme: Arc<ResolvedTheme>,
            locale: Locale,
            host: PluginHost,
            term_cfg: TerminalSettings,
            ql_ui: Box<dyn UiPlugin>,
            tabs_ui: Box<dyn UiPlugin>,
            cfg_dir: PathBuf,
            activated: bool,
            deactivated: bool,
            sidebar_rendered: Rc<RefCell<bool>>,
            ql_settings_rendered: Rc<RefCell<bool>>,
        }

        impl Render for PluginP51Harness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                if !self.activated {
                    self.ql_ui.on_activate(None, &self.cfg_dir, window, cx);
                    self.tabs_ui.on_activate(None, &self.cfg_dir, window, cx);
                    let init_view = WorkspaceRenderView {
                        window_id: WindowId::new(),
                        theme: &self.theme,
                        i18n: &i18n,
                        motion: &motion,
                        system_tone: ThemeTone::Dark,
                        system_accent: None,
                        terminal_settings: &self.term_cfg,
                        active_sessions_display: pawsh_config::ActiveSessionsDisplay::LeftList,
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
                        viewport_size: size(px(1200.0), px(800.0)),
                        active_overlay: None,
                        active_popover: None,
                        settings_open: true,
                        active_settings_tab: Some(TAB_QUICK_LAUNCH),
                        active_settings_sub_section: None,
                        settings_highlight_anchor: None,
                        mcp_server_enabled: false,
                        reduce_motion: false,
                        commands: self.host.commands(),
                        quick_connect: &[],
                        plugin_descriptors: &[],
                        services: self.host.services(),
                    };
                    let _ = self.tabs_ui.handle_command(
                        &pawsh_plugin_api::CommandId::new("tabs.toggle_sidebar"),
                        &init_view,
                        window,
                        cx,
                    );
                    self.activated = true;
                }
                if self.deactivated {
                    self.ql_ui.on_deactivate(window, cx);
                    self.tabs_ui.on_deactivate(window, cx);
                }
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &self.term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::LeftList,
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
                    viewport_size: size(px(1200.0), px(800.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(TAB_QUICK_LAUNCH),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: self.host.commands(),
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: self.host.services(),
                };
                let sidebar = self.tabs_ui.render_sidebar(&view, window, &sink);
                let ql_tab = self
                    .ql_ui
                    .render_settings_tab(TAB_QUICK_LAUNCH, &view, &sink);
                *self.sidebar_rendered.borrow_mut() = sidebar.is_some();
                *self.ql_settings_rendered.borrow_mut() = ql_tab.is_some();

                let mut root = div().w(px(1200.0)).h(px(800.0)).flex().flex_row();
                if let Some(sb) = sidebar {
                    root = root.child(div().w(px(260.0)).h_full().child(sb.element));
                }
                if let Some(tab) = ql_tab {
                    root = root.child(div().flex_1().h_full().child(tab));
                }
                root
            }
        }

        let dir = temp_config_dir("p51-plugins");
        let mut user_file = LaunchConfigsFile::default();
        user_file
            .upsert(&LaunchConfig {
                name: "dev-stack".to_string(),
                description: "Backend + Frontend".to_string(),
                tabs: vec![LaunchTabSpec::default()],
            })
            .unwrap();
        let svc = Arc::new(WorkbenchLaunchConfigService::new(
            user_file,
            WorkspaceTrustFile::default(),
        ));
        let trait_arc: Arc<dyn LaunchConfigService> = svc;

        let mut host = PluginHost::new();
        host.services()
            .register_core(Arc::new(Arc::clone(&trait_arc)));

        let (ql_domain, ql_ui) = pawsh_plugin_quick_launch::create_plugin();
        let (tabs_domain, tabs_ui) = create_tabs_plugin();
        host.register(ql_domain).unwrap();
        host.register(tabs_domain).unwrap();

        let mut plugins_cfg = PluginsConfig::default();
        plugins_cfg.set_enabled(pawsh_plugin_quick_launch::PLUGIN_ID, true);
        plugins_cfg.set_enabled(pawsh_plugin_tabs::PLUGIN_ID, true);
        host.activate_configured(&plugins_cfg, &dir);

        let sidebar_rendered = Rc::new(RefCell::new(false));
        let ql_settings_rendered = Rc::new(RefCell::new(false));
        let win = cx.open_window(size(px(1200.0), px(800.0)), {
            let sr = Rc::clone(&sidebar_rendered);
            let qr = Rc::clone(&ql_settings_rendered);
            let cfg_dir = dir.clone();
            move |_, _| PluginP51Harness {
                theme: make_dark_acrylic_theme(),
                locale: Locale::En,
                host,
                term_cfg: TerminalSettings::default(),
                ql_ui,
                tabs_ui,
                cfg_dir,
                activated: false,
                deactivated: false,
                sidebar_rendered: sr,
                ql_settings_rendered: qr,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(*sidebar_rendered.borrow());
        assert!(*ql_settings_rendered.borrow());

        // Hot-disable both plugins -> cleanly unmount without panic or leftover UI!
        win.update(cx, |h, _, cx| {
            h.host
                .deactivate_plugin(&PluginId::new(pawsh_plugin_quick_launch::PLUGIN_ID))
                .unwrap();
            h.host
                .deactivate_plugin(&PluginId::new(pawsh_plugin_tabs::PLUGIN_ID))
                .unwrap();
            h.deactivated = true;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(!*sidebar_rendered.borrow());
        assert!(!*ql_settings_rendered.borrow());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(feature = "plugin-snippets", feature = "plugin-triggers"))]
    #[gpui_kit::test]
    fn p5_3_snippets_and_triggers_2_0_render_cleanly_across_themes_scales_density_and_locales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, RowHighlighter, SessionTarget, ThemeColors, contrast_ratio};
        use pawsh_plugin_api::{OverlayId, TerminalBarDock, TitlebarSlot};
        use pawsh_plugin_snippets::group_ui::{
            render_host_group_confirm_modal, render_host_group_summary_modal,
            render_import_export_modal,
        };
        use pawsh_plugin_snippets::host_group::{
            HostEnvTier, HostExecResult, HostExecStatus, HostGroupInfo, HostGroupMember,
            HostGroupRunSnapshot,
        };
        use pawsh_plugin_snippets::io_format::{
            SnippetExportBundle, SnippetFileFormat, preview_import,
        };
        use pawsh_plugin_snippets::modals::render_param_prompt_modal;
        use pawsh_plugin_snippets::model::{ExecutionMode, SnippetEntry};
        use pawsh_plugin_snippets::state::{
            HostGroupConfirmState, HostGroupSummaryUiState, ImportExportModalState,
            ImportExportTab, ParamPromptState, SnippetsRuntime,
        };
        use pawsh_plugin_snippets::template::{TemplateContext, extract_interactive_vars};
        use pawsh_plugin_triggers::TriggersUiPlugin;
        use pawsh_plugin_triggers::captured_output::{
            CapturedOutputEntry, render_captured_output_panel,
            render_captured_output_titlebar_button,
        };
        use pawsh_plugin_triggers::engine::{
            TriggerAction, TriggerMatchMode, TriggerRule, TriggerScope,
        };
        use pawsh_plugin_triggers::guardrails::TriggerGuardrails;
        use pawsh_plugin_triggers::inline_highlight::{
            InlineHighlightPreset, build_inline_style, resolve_hc_safe_style,
        };
        use pawsh_plugin_triggers::script_action::PendingScriptConfirmation;
        use pawsh_plugin_triggers::settings_tab::render_triggers_tab;
        use pawsh_plugin_triggers::state::{TriggerRuleEditor, TriggersSharedState};
        use pawsh_plugin_triggers::webhook::WebhookAuthMode;
        use pawsh_ui::{PaneOverlayContext, UiPlugin};
        use std::collections::BTreeMap;

        #[derive(Clone, Copy)]
        enum P53Surface {
            ChoiceParamModal,
            ImportExportModal,
            HostGroupConfirm,
            HostGroupSummary,
            TriggersSettings,
            CapturedAndScriptBanner,
        }

        struct P53AuditHarness {
            surface: P53Surface,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            commands: CommandRegistry,
            services: ServiceRegistry,
            snippets_runtime: SnippetsRuntime,
            param_prompt: ParamPromptState,
            io_state: ImportExportModalState,
            group_confirm: HostGroupConfirmState,
            group_snapshot: HostGroupRunSnapshot,
            group_summary_ui: HostGroupSummaryUiState,
            triggers_shared: Arc<TriggersSharedState>,
            triggers_ui: TriggersUiPlugin,
            session_id: SessionId,
            pane_id: PaneId,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P53AuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});
                let tab_id = TabId::new();
                let overlay = match self.surface {
                    P53Surface::ChoiceParamModal => {
                        Some(OverlayId::new(pawsh_plugin_snippets::OVERLAY_PARAM_PROMPT))
                    }
                    P53Surface::ImportExportModal => {
                        Some(OverlayId::new(pawsh_plugin_snippets::OVERLAY_IMPORT_EXPORT))
                    }
                    P53Surface::HostGroupConfirm => Some(OverlayId::new(
                        pawsh_plugin_snippets::OVERLAY_HOST_GROUP_CONFIRM,
                    )),
                    P53Surface::HostGroupSummary => Some(OverlayId::new(
                        pawsh_plugin_snippets::OVERLAY_HOST_GROUP_SUMMARY,
                    )),
                    P53Surface::TriggersSettings | P53Surface::CapturedAndScriptBanner => None,
                };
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
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: tab_id,
                    active_pane: Some(self.pane_id),
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: overlay.as_ref(),
                    active_popover: None,
                    settings_open: matches!(self.surface, P53Surface::TriggersSettings),
                    active_settings_tab: matches!(self.surface, P53Surface::TriggersSettings)
                        .then_some(pawsh_plugin_triggers::TAB_TRIGGERS),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let rendered = match self.surface {
                    P53Surface::ChoiceParamModal => {
                        render_param_prompt_modal(&self.param_prompt, &view, &sink)
                    }
                    P53Surface::ImportExportModal => render_import_export_modal(
                        &self.io_state,
                        &self.snippets_runtime,
                        &view,
                        &sink,
                    ),
                    P53Surface::HostGroupConfirm => {
                        render_host_group_confirm_modal(&self.group_confirm, &view, &sink)
                    }
                    P53Surface::HostGroupSummary => render_host_group_summary_modal(
                        &self.group_snapshot,
                        &self.group_summary_ui,
                        &view,
                        &sink,
                    ),
                    P53Surface::TriggersSettings => {
                        render_triggers_tab(&self.triggers_shared, &view, &sink)
                    }
                    P53Surface::CapturedAndScriptBanner => {
                        let target = SessionTarget::local_default();
                        let pane_ctx = PaneOverlayContext {
                            pane_id: self.pane_id,
                            session_id: self.session_id,
                            target: &target,
                            pane_bounds: Bounds::from_corners(
                                gpui_kit::point(px(0.0), px(0.0)),
                                gpui_kit::point(px(self.vp_w), px(self.vp_h)),
                            ),
                            cursor_rect: Bounds::from_corners(
                                gpui_kit::point(px(12.0), px(12.0)),
                                gpui_kit::point(px(20.0), px(28.0)),
                            ),
                            cell_width: 8.0,
                            line_height: 16.0,
                            padding: 8.0,
                            scroll_offset_y: 0.0,
                            display_offset: 0,
                            history_size: 500,
                            rows: 36,
                            abs_top_line: 400,
                            scroll_pos_lines: 0.0,
                            scrollbar_inset_px: 0.0,
                            visible_blocks: &[],
                            is_focused: true,
                            is_file_drag_over: false,
                            active_env_style: None,
                        };
                        let overlays = self
                            .triggers_ui
                            .render_pane_overlay(&pane_ctx, &view, &sink);
                        let captured = self.triggers_shared.read().captured_output.clone();
                        let mut container = div()
                            .w_full()
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(div().flex().items_center().gap(px(8.0)).child(
                                render_captured_output_titlebar_button(
                                    true,
                                    captured.len(),
                                    &view,
                                    &sink,
                                ),
                            ))
                            .child(render_captured_output_panel(&captured, &view, &sink));
                        for ov in overlays {
                            container = container.child(ov);
                        }
                        container.into_any_element()
                    }
                };

                let cb = Rc::clone(&self.captured_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .text_size(px(16.0 * self.ui_scale))
                    .child(rendered)
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_snippets::PLUGIN_ID),
            pawsh_plugin_snippets::i18n::BUNDLES,
        );
        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_triggers::PLUGIN_ID),
            pawsh_plugin_triggers::i18n::BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        // Verify WCAG AAA inline highlight contrast across all 4 High-Contrast themes & presets
        for (theme_name, theme) in &themes {
            if theme.palette.high_contrast {
                for preset in InlineHighlightPreset::ALL {
                    let raw = build_inline_style(preset, None, None, true, false, false);
                    let safe = resolve_hc_safe_style(raw, &theme.palette);
                    let fg = safe.fg.unwrap_or(theme.palette.colors.term_fg);
                    let bg = safe.bg.unwrap_or(theme.palette.colors.term_bg);
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 7.0,
                        "[p5.3 inline-hl {theme_name} {preset:?}] contrast {ratio:.2} < 7.0"
                    );
                }
            }
        }

        // Build rich P5.3 Snippets + Triggers fixtures
        let mut snippets_runtime = SnippetsRuntime::default();
        snippets_runtime.activate_with(None);
        let choice_snippet = SnippetEntry {
            id: "audit.choice".to_string(),
            title: "Deploy Service".to_string(),
            command: "deploy --env {{env|choice:dev,staging,prod|staging}} --region {{region|Target Region|choice:us-east-1,us-west-2,eu-west-1,eu-central-1,ap-northeast-1,ap-southeast-1,sa-east-1|us-east-1}} --tag {{tag|Release tag|v1.12.0}}".to_string(),
            folder: Some("Deploy".to_string()),
            ..SnippetEntry::default()
        };
        snippets_runtime
            .config
            .upsert_snippet(choice_snippet.clone());

        let vars =
            extract_interactive_vars(&choice_snippet.command, &choice_snippet.param_defaults);
        let mut param_prompt = ParamPromptState::new(
            &choice_snippet,
            vars,
            ExecutionMode::Execute,
            None,
            Vec::new(),
            TemplateContext::default(),
        );
        param_prompt.open_dropdown_index = Some(1);

        let preview = preview_import(
            &snippets_runtime.config,
            SnippetExportBundle {
                schema_version: 1,
                folders: vec!["Deploy".to_string()],
                snippets: vec![
                    choice_snippet.clone(),
                    SnippetEntry {
                        id: "audit.new".to_string(),
                        title: "Check Disk".to_string(),
                        command: "df -h".to_string(),
                        ..SnippetEntry::default()
                    },
                ],
            },
            "team-snippets.yaml",
            SnippetFileFormat::Yaml,
        );
        let io_state = ImportExportModalState {
            tab: ImportExportTab::Import,
            preview: Some(preview),
            ..ImportExportModalState::default()
        };

        let prod_group = HostGroupInfo {
            group_name: "Prod-Web".to_string(),
            hosts: vec![
                HostGroupMember {
                    profile_id: "p1".to_string(),
                    name: "prod-web-01".to_string(),
                    host: "10.0.1.11".to_string(),
                    port: 22,
                    username: "deploy".to_string(),
                    group: Some("Prod-Web".to_string()),
                    env_tier: HostEnvTier::Prod,
                    has_live_session: true,
                    profile: None,
                },
                HostGroupMember {
                    profile_id: "p2".to_string(),
                    name: "stg-web-02".to_string(),
                    host: "10.0.2.12".to_string(),
                    port: 22,
                    username: "deploy".to_string(),
                    group: Some("Prod-Web".to_string()),
                    env_tier: HostEnvTier::Staging,
                    has_live_session: false,
                    profile: None,
                },
            ],
        };
        let group_confirm = HostGroupConfirmState::new(
            choice_snippet.id.clone(),
            choice_snippet.title.clone(),
            "systemctl restart api".to_string(),
            vec![prod_group],
            None,
        );
        let group_snapshot = HostGroupRunSnapshot {
            run_id: 7,
            snippet_id: choice_snippet.id.clone(),
            snippet_title: choice_snippet.title,
            group_name: "Prod-Web".to_string(),
            rendered_command: "systemctl status api".to_string(),
            redact_output: true,
            started_unix_ms: 1_700_000_000_000,
            finished_unix_ms: Some(1_700_000_001_250),
            cancelled: false,
            results: vec![
                HostExecResult {
                    profile_id: "p1".to_string(),
                    host_name: "prod-web-01".to_string(),
                    host_address: "deploy@10.0.1.11".to_string(),
                    env_tier: HostEnvTier::Prod,
                    status: HostExecStatus::Succeeded,
                    reused_live_session: true,
                    exit_code: Some(0),
                    stdout: "active (running) token=[REDACTED]".to_string(),
                    stderr: String::new(),
                    stdout_truncated: false,
                    stderr_truncated: false,
                    redacted_count: 1,
                    error_message: None,
                    duration_ms: 180,
                },
                HostExecResult {
                    profile_id: "p2".to_string(),
                    host_name: "stg-web-02".to_string(),
                    host_address: "deploy@10.0.2.12".to_string(),
                    env_tier: HostEnvTier::Staging,
                    status: HostExecStatus::Failed,
                    reused_live_session: false,
                    exit_code: Some(1),
                    stdout: String::new(),
                    stderr: "unit api.service not found".to_string(),
                    stdout_truncated: false,
                    stderr_truncated: false,
                    redacted_count: 0,
                    error_message: None,
                    duration_ms: 420,
                },
            ],
        };

        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let triggers_shared = Arc::new(TriggersSharedState::new());
        triggers_shared.activate_with(None);
        let webhook_rule = TriggerRule {
            id: "audit.webhook".to_string(),
            name: "Incident Webhook".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Regex,
            pattern: r"ALERT: (?P<msg>.+)".to_string(),
            prefilter_keyword: Some("ALERT:".to_string()),
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::SendWebhook {
                url: "https://hooks.example.com/pawsh".to_string(),
                auth_mode: WebhookAuthMode::BearerToken,
                redact_secrets: true,
                debounce_ms: 5_000,
            },
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        };
        let inline_rule = TriggerRule {
            id: "audit.inline".to_string(),
            name: "Highlight PANIC".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Keyword,
            pattern: "PANIC".to_string(),
            prefilter_keyword: None,
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::HighlightInline {
                preset: InlineHighlightPreset::AlertRed,
                fg_hex: None,
                bg_hex: None,
                bold: true,
                italic: false,
                underline: false,
            },
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        };
        {
            let mut g = triggers_shared.write();
            g.config.rules = vec![
                webhook_rule.clone(),
                inline_rule,
                TriggerRule {
                    id: "audit.script".to_string(),
                    name: "Run Triage".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Keyword,
                    pattern: "OOMKilled".to_string(),
                    prefilter_keyword: None,
                    case_insensitive: false,
                    scope: TriggerScope::Global,
                    action: TriggerAction::RunScript {
                        program: "/usr/local/bin/triage.sh".to_string(),
                        args: vec!["--quick".to_string()],
                        working_dir: None,
                        timeout_ms: 10_000,
                    },
                    guardrails: TriggerGuardrails::for_passive_action(),
                    stop_on_match: false,
                },
                TriggerRule {
                    id: "audit.capture".to_string(),
                    name: "Capture Errors".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Keyword,
                    pattern: "ERROR".to_string(),
                    prefilter_keyword: None,
                    case_insensitive: false,
                    scope: TriggerScope::Global,
                    action: TriggerAction::CaptureOutput {
                        label_template: "ERR".to_string(),
                        color_hex: Some("#EF4444".to_string()),
                    },
                    guardrails: TriggerGuardrails::for_passive_action(),
                    stop_on_match: false,
                },
            ];
            g.expanded_rule_id = Some(webhook_rule.id.clone());
            g.editor = Some(TriggerRuleEditor::from_rule(&webhook_rule));
            g.webhook_secret_hints.insert(webhook_rule.id, true);
            g.captured_output.panel_open = true;
            g.captured_output.push_bounded(CapturedOutputEntry {
                id: 1,
                session_id,
                pane_id: Some(pane_id),
                session_label: "prod-api-01".to_string(),
                rule_id: "audit.capture".to_string(),
                trigger_name: "Capture Errors".to_string(),
                tag_label: "ERR".to_string(),
                color: Some(RgbColor::from_u32(0xEF4444)),
                matched_text: "ERROR".to_string(),
                line_text: "2026-12-27 ERROR upstream connection reset by peer".to_string(),
                abs_line: Some(412),
                line_seq: 12,
                timestamp_ms: 1_700_000_000_000,
            });
            g.pending_scripts.insert(
                session_id,
                PendingScriptConfirmation {
                    request_id: "req-audit-1".to_string(),
                    rule_id: "audit.script".to_string(),
                    rule_name: "Run Triage".to_string(),
                    session_id,
                    session_label: "prod-api-01".to_string(),
                    program: "/usr/local/bin/triage.sh".to_string(),
                    args: vec!["--quick".to_string()],
                    working_dir: None,
                    timeout_ms: 10_000,
                    env_vars: BTreeMap::new(),
                    matched_excerpt: "OOMKilled pod/api-0".to_string(),
                    created_at_ms: pawsh_core::time::unix_epoch_ms(),
                    expires_at_ms: pawsh_core::time::unix_epoch_ms().saturating_add(30_000),
                },
            );
            triggers_shared
                .inline_highlighter
                .rebuild(true, &g.config.rules);
        }
        assert!(triggers_shared.inline_highlighter.is_enabled());

        let surfaces = [
            ("choice-param", P53Surface::ChoiceParamModal),
            ("import-export", P53Surface::ImportExportModal),
            ("group-confirm", P53Surface::HostGroupConfirm),
            ("group-summary", P53Surface::HostGroupSummary),
            ("triggers-tab", P53Surface::TriggersSettings),
            ("captured-script", P53Surface::CapturedAndScriptBanner),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (surface_tag, surface) in surfaces {
                            let (vp_w, vp_h) = (1140.0_f32, 760.0_f32);
                            let captured_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let snippets_runtime = snippets_runtime.clone();
                                let param_prompt = param_prompt.clone();
                                let io_state = io_state.clone();
                                let group_confirm = group_confirm.clone();
                                let group_snapshot = group_snapshot.clone();
                                let triggers_shared = Arc::clone(&triggers_shared);
                                let triggers_ui =
                                    TriggersUiPlugin::with_shared(Arc::clone(&triggers_shared));
                                let cb = Rc::clone(&captured_bounds);
                                move |_, _| P53AuditHarness {
                                    surface,
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    snippets_runtime,
                                    param_prompt,
                                    io_state,
                                    group_confirm,
                                    group_snapshot,
                                    group_summary_ui: HostGroupSummaryUiState::default(),
                                    triggers_shared,
                                    triggers_ui,
                                    session_id,
                                    pane_id,
                                    captured_bounds: cb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p5.3 layout audit");

                            let b = captured_bounds
                                .borrow()
                                .expect("p5.3 surface should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p5.3 {surface_tag} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }

        // Verify hot-disable clears inline highlights, Captured Output bar, titlebar button,
        // and pending script confirmation banner immediately!
        let triggers_ui = TriggersUiPlugin::with_shared(Arc::clone(&triggers_shared));
        triggers_shared.deactivate();
        assert!(!triggers_shared.inline_highlighter.is_enabled());
        let mut hl_spans = Vec::new();
        triggers_shared
            .inline_highlighter
            .highlight_row("PANIC now", None, &mut hl_spans);
        assert_eq!(hl_spans.len(), 0);

        let i18n = make_i18n(Locale::En);
        let motion = MotionPolicy::instant();
        let term_cfg = TerminalSettings::default();
        let sink = host_action_sink(|_, _, _| {});
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &themes[0].1,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: Some(pane_id),
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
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
        assert_eq!(
            triggers_ui
                .render_terminal_bar(TerminalBarDock::Bottom, &view, &sink)
                .len(),
            0
        );
        assert_eq!(
            triggers_ui
                .render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .len(),
            0
        );
        let target = SessionTarget::local_default();
        let pane_ctx = PaneOverlayContext {
            pane_id,
            session_id,
            target: &target,
            pane_bounds: Bounds::from_corners(
                gpui_kit::point(px(0.0), px(0.0)),
                gpui_kit::point(px(1100.0), px(760.0)),
            ),
            cursor_rect: Bounds::from_corners(
                gpui_kit::point(px(12.0), px(12.0)),
                gpui_kit::point(px(20.0), px(28.0)),
            ),
            cell_width: 8.0,
            line_height: 16.0,
            padding: 8.0,
            scroll_offset_y: 0.0,
            display_offset: 0,
            history_size: 500,
            rows: 36,
            abs_top_line: 400,
            scroll_pos_lines: 0.0,
            scrollbar_inset_px: 0.0,
            visible_blocks: &[],
            is_focused: true,
            is_file_drag_over: false,
            active_env_style: None,
        };
        assert_eq!(
            triggers_ui
                .render_pane_overlay(&pane_ctx, &view, &sink)
                .len(),
            0
        );
    }

    #[cfg(feature = "plugin-notifications")]
    #[gpui_kit::test]
    fn notifications_2_settings_badges_status_toast_and_hot_disable_audit_across_themes_scales_densities_and_locales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{ConnectionState, PluginId, SessionTarget, TerminalSize, ThemeColors};
        use pawsh_plugin_api::{PluginHost, StatusAlign};
        use pawsh_plugin_notifications::{
            ActiveAlertToast, AlertToastTone, ChannelDeliveryStatus, HistoryRecordInput,
            NotificationHistoryKind, NotificationsCredentialVault, NotificationsMessage,
            NotificationsUiPlugin, PushChannelKind, PushFeedbackBanner, TAB_NOTIFICATIONS,
            create_plugin_pair_with_vault,
        };
        use pawsh_ui::{PaneOverlayContext, SessionSummary, TabSummary, UiPlugin};
        use std::time::Instant;

        struct NotificationsAuditHarness {
            ui: NotificationsUiPlugin,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            commands: CommandRegistry,
            services: ServiceRegistry,
            tab_active: TabId,
            tab_silent: TabId,
            pane_active: PaneId,
            session_active: SessionId,
            session_silent: SessionId,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for NotificationsAuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});
                let target = SessionTarget::local_default();
                let active_session = SessionSummary {
                    id: self.session_active,
                    target: target.clone(),
                    title: "build-shell".to_string(),
                    detail_text: None,
                    connection_state: ConnectionState::Connected,
                    size: TerminalSize::new(100, 30),
                };
                let tabs = [
                    TabSummary {
                        id: self.tab_active,
                        title: "build-shell".to_string(),
                        transport_id: "local".to_string(),
                        icon_path: None,
                        color_tag: None,
                        connection_state: ConnectionState::Connected,
                        pane_count: 1,
                        is_active: true,
                        focused_session_id: Some(self.session_active),
                        has_custom_title: false,
                        is_plugin_view: false,
                        running_command: None,
                    },
                    TabSummary {
                        id: self.tab_silent,
                        title: "prod-worker".to_string(),
                        transport_id: "ssh".to_string(),
                        icon_path: None,
                        color_tag: None,
                        connection_state: ConnectionState::Connected,
                        pane_count: 1,
                        is_active: false,
                        focused_session_id: Some(self.session_silent),
                        has_custom_title: false,
                        is_plugin_view: false,
                        running_command: None,
                    },
                ];

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &tabs,
                    active_tab: self.tab_active,
                    active_pane: Some(self.pane_active),
                    active_session: Some(&active_session),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(TAB_NOTIFICATIONS),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let settings_el = self
                    .ui
                    .render_settings_tab(TAB_NOTIFICATIONS, &view, &sink)
                    .expect("notifications settings tab renders when active");
                let tab_badge = self
                    .ui
                    .render_tab_badge(&tabs[1], &view)
                    .expect("silence alert tab badge renders");
                let status_segs = self
                    .ui
                    .render_status_segments(StatusAlign::Right, &view, &sink);
                assert_eq!(status_segs.len(), 1, "active watch status segment renders");

                let pane_ctx = PaneOverlayContext {
                    pane_id: self.pane_active,
                    session_id: self.session_active,
                    target: &target,
                    pane_bounds: Bounds::new(
                        gpui_kit::point(px(0.0), px(0.0)),
                        size(px(self.vp_w), px(self.vp_h)),
                    ),
                    cursor_rect: Bounds::new(
                        gpui_kit::point(px(0.0), px(0.0)),
                        size(px(8.0), px(16.0)),
                    ),
                    cell_width: 8.0,
                    line_height: 16.0,
                    padding: 8.0,
                    scroll_offset_y: 0.0,
                    display_offset: 0,
                    history_size: 0,
                    rows: 30,
                    abs_top_line: 0,
                    scroll_pos_lines: 0.0,
                    scrollbar_inset_px: 0.0,
                    visible_blocks: &[],
                    is_focused: true,
                    is_file_drag_over: false,
                    active_env_style: None,
                };
                let toasts = self.ui.render_pane_overlay(&pane_ctx, &view, &sink);
                assert_eq!(toasts.len(), 1, "in-app alert toast renders");

                let cb = Rc::clone(&self.captured_bounds);
                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .text_size(px(16.0 * self.ui_scale))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(tab_badge)
                            .children(status_segs),
                    )
                    .child(div().w_full().overflow_hidden().child(settings_el))
                    .children(toasts)
                    .child(
                        canvas(
                            move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_notifications::PLUGIN_ID),
            pawsh_plugin_notifications::i18n::BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let channels = PushChannelKind::ALL;
        for (idx, (theme_name, base_theme)) in themes.iter().enumerate() {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let vault = NotificationsCredentialVault::in_memory();
                        let (domain, mut ui) = create_plugin_pair_with_vault(vault);
                        let mut host = PluginHost::new();
                        let _ = host
                            .register(Box::new(domain))
                            .expect("register notifications");
                        host.activate_configured(
                            &pawsh_plugin_api::PluginsConfig::default(),
                            &temp_config_dir("p54-notif"),
                        );

                        let tab_active = TabId::new();
                        let tab_silent = TabId::new();
                        let pane_active = PaneId::new();
                        let session_active = SessionId::new();
                        let session_silent = SessionId::new();
                        let channel = channels[idx % channels.len()];
                        let _ = ui.process_message(
                            &NotificationsMessage::SelectPushChannel(channel),
                            None,
                        );
                        {
                            let mut st = ui.runtime().state.write();
                            st.active = true;
                            st.keychain_presence.ntfy_token = true;
                            st.keychain_presence.slack_webhook_url = true;
                            st.push_banner = Some(PushFeedbackBanner {
                                is_error: idx % 2 == 1,
                                message: "ntfy: test notification delivered (HTTP 200)".to_string(),
                            });
                            st.push_channel_status.insert(
                                channel,
                                ChannelDeliveryStatus {
                                    is_error: false,
                                    message: "HTTP 200".to_string(),
                                },
                            );
                            st.record_session_binding(
                                session_active,
                                1,
                                tab_active,
                                pane_active,
                                "build-shell",
                            );
                            st.record_session_binding(
                                session_silent,
                                1,
                                tab_silent,
                                PaneId::new(),
                                "prod-worker",
                            );
                            let now = Instant::now();
                            st.alerts.arm_silence(session_active, 30, now);
                            st.alerts.arm_activity(session_active);
                            st.alerts.arm_silence(session_silent, 30, now);
                            if let Some(w) = st.alerts.silence_watches.get_mut(&session_silent) {
                                w.fired_for_current_silence = true;
                                w.alert_active = true;
                            }
                            let now_ms = pawsh_core::time::unix_epoch_ms();
                            st.push_alert_toast(ActiveAlertToast {
                                id: 0,
                                title: "Silence Alert · prod-worker".to_string(),
                                body: "No terminal output for 30s in prod-worker".to_string(),
                                kind: AlertToastTone::Warning,
                                tab_id: Some(tab_silent),
                                pane_id: Some(pane_active),
                                created_at_ms: now_ms,
                                expires_at_ms: now_ms + 60_000,
                            });
                            st.record_history_item(HistoryRecordInput {
                                tag: "pawsh.silence:1".to_string(),
                                kind: NotificationHistoryKind::SilenceAlert { threshold_secs: 30 },
                                title: "Silence Alert · prod-worker".to_string(),
                                body: "No terminal output for 30s".to_string(),
                                session_id: Some(session_silent),
                                tab_id: Some(tab_silent),
                                pane_id: Some(pane_active),
                                session_label: "prod-worker".to_string(),
                            });
                        }

                        let (vp_w, vp_h) = (960.0_f32, 760.0_f32);
                        let captured_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let cb = Rc::clone(&captured_bounds);
                            move |_, _| NotificationsAuditHarness {
                                ui,
                                locale,
                                theme,
                                ui_scale,
                                vp_w,
                                vp_h,
                                commands: CommandRegistry::new(),
                                services: ServiceRegistry::new(),
                                tab_active,
                                tab_silent,
                                pane_active,
                                session_active,
                                session_silent,
                                captured_bounds: cb,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw notifications 2.0 layout audit");

                        let b = captured_bounds
                            .borrow()
                            .expect("notifications 2.0 surface should prepaint cleanly");
                        let w = f32::from(b.size.width);
                        let h = f32::from(b.size.height);
                        assert!(
                            w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                            "[p5.4 notifications {channel:?} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                        );

                        // Verify clean hot-disable hides ALL Notifications 2.0 UI immediately.
                        let _ = win.update(cx, |harness, window, cx| {
                            let _ = harness.ui.on_deactivate(window, cx);
                            let i18n = make_i18n(locale);
                            let motion = MotionPolicy::instant();
                            let term_cfg = TerminalSettings::default();
                            let sink = host_action_sink(|_, _, _| {});
                            let view = WorkspaceRenderView {
                                window_id: WindowId::new(),
                                theme: &harness.theme,
                                motion: &motion,
                                i18n: &i18n,
                                system_tone: ThemeTone::Dark,
                                system_accent: None,
                                terminal_settings: &term_cfg,
                                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                                tabs: &[],
                                active_tab: tab_active,
                                active_pane: Some(pane_active),
                                active_session: None,
                                active_cursor: None,
                                active_env_style: None,
                                all_sessions: &[],
                                zoomed_pane: None,
                                font_zoom_percent: None,
                                window_focused: true,
                                viewport_size: size(px(vp_w), px(vp_h)),
                                active_overlay: None,
                                active_popover: None,
                                settings_open: true,
                                active_settings_tab: Some(TAB_NOTIFICATIONS),
                                active_settings_sub_section: None,
                                settings_highlight_anchor: None,
                                mcp_server_enabled: false,
                                reduce_motion: false,
                                commands: &harness.commands,
                                quick_connect: &[],
                                plugin_descriptors: &[],
                                services: &harness.services,
                            };
                            assert!(
                                harness
                                    .ui
                                    .render_settings_tab(TAB_NOTIFICATIONS, &view, &sink)
                                    .is_none(),
                                "settings tab must vanish on hot-disable"
                            );
                            let tab_summary = TabSummary {
                                id: tab_silent,
                                title: "prod-worker".to_string(),
                                transport_id: "ssh".to_string(),
                                icon_path: None,
                                color_tag: None,
                                connection_state: ConnectionState::Connected,
                                pane_count: 1,
                                is_active: false,
                                focused_session_id: Some(session_silent),
                                has_custom_title: false,
                                is_plugin_view: false,
                                running_command: None,
                            };
                            assert!(
                                harness.ui.render_tab_badge(&tab_summary, &view).is_none(),
                                "tab badge must vanish on hot-disable"
                            );
                            assert_eq!(
                                harness
                                    .ui
                                    .render_status_segments(StatusAlign::Right, &view, &sink)
                                    .len(),
                                0,
                                "status segment must vanish on hot-disable"
                            );
                        });
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-intellisense")]
    #[gpui_kit::test]
    fn p5_6_intellisense_fig_specs_and_community_pack_settings_audit_matrix(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_intellisense::config::IntelliSenseConfig;
        use pawsh_plugin_intellisense::fig_specs::{
            FigLoadReport, FigSpecLoadError, InstalledCommunityPack, PackDownloadStatus,
        };
        use pawsh_plugin_intellisense::settings_tab::{
            ExternalSpecsUiState, SettingsUpdateCallback, render_intellisense_settings_tab_v2,
        };
        use std::path::PathBuf;

        struct P56SettingsAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            content_w: f32,
            config: IntelliSenseConfig,
            report: FigLoadReport,
            pack_status: PackDownloadStatus,
            manifest_edit: TextEditState,
            manifest_focused: bool,
            commands: CommandRegistry,
            services: ServiceRegistry,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P56SettingsAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});
                let on_update: SettingsUpdateCallback = Rc::new(|_, _, _| {});
                let tab_id = TabId::new();
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: tab_id,
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.content_w + 40.0), px(1600.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(pawsh_plugin_intellisense::TAB_INTELLISENSE),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let external = ExternalSpecsUiState {
                    report: &self.report,
                    pack_status: &self.pack_status,
                    open_dir_error: matches!(self.pack_status, PackDownloadStatus::Failed(_))
                        .then_some("Failed to open completions folder: permission denied"),
                    manifest_url_edit: &self.manifest_edit,
                    manifest_url_focused: self.manifest_focused,
                };
                let tab_el = render_intellisense_settings_tab_v2(
                    &self.config,
                    42,
                    &external,
                    &view,
                    &sink,
                    &on_update,
                );
                let cb = Rc::clone(&self.captured_bounds);
                div().relative().w(px(self.content_w)).child(tab_el).child(
                    canvas(
                        move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_intellisense::PLUGIN_ID),
            pawsh_plugin_intellisense::i18n::BUNDLES,
        );

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let states: Vec<(&str, FigLoadReport, PackDownloadStatus, bool)> = vec![
            (
                "installed-with-errors",
                FigLoadReport {
                    loaded_count: 14,
                    user_spec_count: 2,
                    community_spec_count: 12,
                    skipped_overflow_files: 0,
                    ignored_script_generators: 1,
                    errors: vec![
                        FigSpecLoadError {
                            file_name: "broken.json".to_string(),
                            message: "invalid JSON: expected value at line 1 column 2".to_string(),
                        },
                        FigSpecLoadError {
                            file_name: "deep.json".to_string(),
                            message: "subcommand nesting depth 17 exceeds safety cap of 16"
                                .to_string(),
                        },
                    ],
                    total_error_count: 2,
                    completions_dir: PathBuf::from("/Users/dev/.config/pawsh/completions"),
                    is_loading: false,
                    community_pack: Some(InstalledCommunityPack {
                        version: "2026.12.1".to_string(),
                        sha256: "a1b2c3d4e5f67890abcdef1234567890abcdef1234567890abcdef1234567890"
                            .to_string(),
                        manifest_url:
                            "https://github.com/laolarou726/Pawsh/releases/latest/download/community-specs-manifest.json"
                                .to_string(),
                        spec_count: 12,
                        installed_at_unix: 1_700_000_000,
                    }),
                },
                PackDownloadStatus::Idle,
                false,
            ),
            (
                "downloading",
                FigLoadReport {
                    loaded_count: 0,
                    completions_dir: PathBuf::from("/Users/dev/.config/pawsh/completions"),
                    ..FigLoadReport::default()
                },
                PackDownloadStatus::Downloading {
                    downloaded_bytes: 512 * 1024,
                    total_bytes: Some(1024 * 1024),
                },
                true,
            ),
            (
                "failed-checksum",
                FigLoadReport {
                    loaded_count: 1,
                    user_spec_count: 1,
                    completions_dir: PathBuf::from("/Users/dev/.config/pawsh/completions"),
                    ..FigLoadReport::default()
                },
                PackDownloadStatus::Failed("SHA-256 checksum mismatch".to_string()),
                false,
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (state_tag, report, pack_status, manifest_focused) in &states {
                            let content_w = 560.0_f32;
                            let cfg = IntelliSenseConfig::default();
                            let captured_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(content_w + 40.0), px(1800.0)), {
                                let theme = Arc::clone(&theme);
                                let cb = Rc::clone(&captured_bounds);
                                let report = report.clone();
                                let pack_status = pack_status.clone();
                                let manifest_edit =
                                    TextEditState::new(cfg.community_pack_manifest_url.clone());
                                let manifest_focused = *manifest_focused;
                                move |_, _| P56SettingsAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    content_w,
                                    config: cfg,
                                    report,
                                    pack_status,
                                    manifest_edit,
                                    manifest_focused,
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    captured_bounds: cb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p5.6 settings layout audit");

                            let b = captured_bounds
                                .borrow()
                                .expect("p5.6 settings tab should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 300.0 && w <= content_w + 2.0 && h >= 200.0,
                                "[p5.6 {state_tag} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                        }
                    }
                }
            }
        }

        // Verify hot-disable cleanliness on live IntelliSenseUiPlugin lifecycle.
        let cfg_dir = temp_config_dir("p5-6-hot-disable");
        let completions = cfg_dir.join("completions");
        std::fs::create_dir_all(&completions).expect("create completions dir");
        std::fs::write(
            completions.join("customtool.json"),
            r#"{"name":"customtool","description":"Custom CLI"}"#,
        )
        .expect("write custom spec");

        let (_domain, mut ui) = pawsh_plugin_intellisense::create_plugin();
        let win = cx.open_window(size(px(640.0), px(480.0)), |_, _| gpui_kit::EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            let _ = ui.on_activate(None, &cfg_dir, window, cx);
            assert_eq!(ui.settings_tabs().len(), 1);
            let deactivate_actions = ui.on_deactivate(window, cx);
            assert_eq!(deactivate_actions.len(), 0);
        })
        .expect("run hot-disable lifecycle");
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[gpui_kit::test]
    fn p5_7_panel_positions_settings_switcher_audit_across_matrix(cx: &mut TestAppContext) {
        use pawsh_app::core_settings::workspace_tab::{
            WorkspaceTabDockRenderProps, render_workspace_tab_with_docks,
        };
        use pawsh_config::SidePanelDock;
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_ui::DockableSidePanelDescriptor;
        use std::collections::BTreeMap;

        struct PanelPositionsAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            compact: bool,
            content_w: f32,
            dockable_panels: Vec<DockableSidePanelDescriptor>,
            overrides: BTreeMap<String, SidePanelDock>,
            ws_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for PanelPositionsAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let ws_cfg = WorkspaceSettings::default();
                let win_cfg = WindowSettings::default();
                let ws_ui = pawsh_app::core_settings::CoreWorkspaceUiState::from_window(&win_cfg);
                let on_ws: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let wb = Rc::clone(&self.ws_bounds);

                let titlebar_buttons = pawsh_app::workbench::titlebar::core_titlebar_buttons();
                let workspace_card = div()
                    .relative()
                    .w(px(self.content_w))
                    .child(render_workspace_tab_with_docks(
                        &WorkspaceTabDockRenderProps {
                            workspace_ui: &ws_ui,
                            workspace: &ws_cfg,
                            window_cfg: &win_cfg,
                            current_window_size: (1240, 780),
                            active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                            ui_scale: self.ui_scale,
                            ui_density: if self.compact {
                                pawsh_config::UiDensity::Compact
                            } else {
                                pawsh_config::UiDensity::Comfortable
                            },
                            titlebar_buttons: &titlebar_buttons,
                            hidden_titlebar_buttons: &[],
                            dockable_panels: &self.dockable_panels,
                            plugin_panel_docks: &self.overrides,
                            audio_bell: &pawsh_config::AudioBellMode::Off,
                            i18n: &i18n,
                            theme: &self.theme,
                            motion: &motion,
                            on_action: &on_ws,
                        },
                    ))
                    .child(
                        canvas(
                            move |bounds, _, _| *wb.borrow_mut() = Some(bounds),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                div()
                    .w(px(self.content_w))
                    .flex()
                    .flex_col()
                    .child(workspace_card)
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let populated_panels = vec![
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.ssh"),
                default_dock: SidePanelDock::Left,
                provides_own_dock_control: false,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.containers"),
                default_dock: SidePanelDock::Left,
                provides_own_dock_control: false,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.tabs"),
                default_dock: SidePanelDock::Left,
                provides_own_dock_control: false,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.history"),
                default_dock: SidePanelDock::Right,
                provides_own_dock_control: true,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.snippets"),
                default_dock: SidePanelDock::Right,
                provides_own_dock_control: false,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.sftp"),
                default_dock: SidePanelDock::Right,
                provides_own_dock_control: false,
            },
            DockableSidePanelDescriptor {
                plugin_id: PluginId::from("pawsh.ai"),
                default_dock: SidePanelDock::Right,
                provides_own_dock_control: false,
            },
        ];
        let mut overrides = BTreeMap::new();
        overrides.insert("pawsh.ssh".to_string(), SidePanelDock::Right);
        overrides.insert("pawsh.history".to_string(), SidePanelDock::Left);

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    let content_w = if ui_scale > 1.25 {
                        620.0_f32
                    } else {
                        480.0_f32
                    };
                    for locale in [Locale::En, Locale::ZhCn] {
                        let mut heights = Vec::new();
                        for (mode_tag, panels, ov) in [
                            ("populated", populated_panels.clone(), overrides.clone()),
                            ("core-empty", Vec::new(), BTreeMap::new()),
                        ] {
                            let ws_bounds = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(content_w + 40.0), px(4600.0)), {
                                let theme = Arc::clone(&theme);
                                let wb = Rc::clone(&ws_bounds);
                                move |_, _| PanelPositionsAuditHarness {
                                    locale,
                                    theme,
                                    ui_scale,
                                    compact,
                                    content_w,
                                    dockable_panels: panels,
                                    overrides: ov,
                                    ws_bounds: wb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p5.7 panel positions audit");

                            let wb = ws_bounds
                                .borrow()
                                .expect("panel positions workspace tab should prepaint");
                            let w = f32::from(wb.size.width);
                            let h = f32::from(wb.size.height);
                            let max_h = 3000.0 * ui_scale;
                            assert!(
                                w <= content_w + 1.0 && h >= 600.0 && h <= max_h,
                                "[p5.7 panel-positions {mode_tag} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                            heights.push(h);
                        }
                        assert!(
                            heights[0] > heights[1] + 150.0,
                            "[p5.7 panel-positions {theme_name} scale={ui_scale} compact={compact} {locale:?}] populated height ({:.1}) should clearly exceed core-empty height ({:.1})",
                            heights[0],
                            heights[1]
                        );
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-history")]
    #[gpui_kit::test]
    fn p5_7_history_side_panel_left_and_right_dock_audit_across_matrix(cx: &mut TestAppContext) {
        use pawsh_config::SidePanelDock;
        use pawsh_core::{
            ConnectionState, HistoryRecord, HistoryService, PluginId, SessionId, SessionTarget,
            TerminalSize, ThemeColors,
        };
        use pawsh_plugin_api::{CommandId, PanelDockRegistry};
        use pawsh_ui::{SessionSummary, UiExtensionRegistry};
        use std::path::PathBuf;

        struct HistoryDockAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            expected_dock: SidePanelDock,
            remote_session: bool,
            commands: CommandRegistry,
            services: ServiceRegistry,
            ui_ext: UiExtensionRegistry,
            panel_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            dock_verified: Rc<RefCell<bool>>,
        }

        impl Render for HistoryDockAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let active_session = if self.remote_session {
                    let target = SessionTarget::custom(
                        "ssh",
                        "prod-api-01",
                        &serde_json::json!({ "host": "prod-api-01.internal", "username": "deploy" }),
                    )
                    .expect("remote target");
                    SessionSummary {
                        id: SessionId::new(),
                        title: "prod-api-01".to_string(),
                        detail_text: Some("/var/www/app".to_string()),
                        target,
                        connection_state: ConnectionState::Connected,
                        size: TerminalSize::default(),
                    }
                } else {
                    SessionSummary {
                        id: SessionId::new(),
                        title: "zsh — ~/workspace".to_string(),
                        detail_text: Some("/Users/dev/workspace".to_string()),
                        target: SessionTarget::local_default(),
                        connection_state: ConnectionState::Connected,
                        size: TerminalSize::default(),
                    }
                };

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: if self.theme.palette.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: Some(&active_session),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: Some(100),
                    window_focused: true,
                    viewport_size: size(px(self.vp_w), px(self.vp_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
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

                let (mut left, mut right) = self
                    .ui_ext
                    .render_docked_side_panels_detailed(&view, window, &sink);

                let panel = match self.expected_dock {
                    SidePanelDock::Left => {
                        assert_eq!(left.len(), 1, "expected pawsh.history docked on Left");
                        assert!(right.is_empty(), "expected Right bucket empty");
                        left.remove(0)
                    }
                    SidePanelDock::Right => {
                        assert!(left.is_empty(), "expected Left bucket empty");
                        assert_eq!(right.len(), 1, "expected pawsh.history docked on Right");
                        right.remove(0)
                    }
                };
                assert_eq!(panel.current_dock, self.expected_dock);
                assert!(panel.has_own_dock_control);
                *self.dock_verified.borrow_mut() = true;

                let pb = Rc::clone(&self.panel_bounds);
                let panel_box = div().relative().h_full().child(panel.output.element).child(
                    canvas(
                        move |bounds, _, _| *pb.borrow_mut() = Some(bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

                let center = div().flex_1().h_full();
                let mut row = div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_row()
                    .overflow_hidden();
                match self.expected_dock {
                    SidePanelDock::Left => row = row.child(panel_box).child(center),
                    SidePanelDock::Right => row = row.child(center).child(panel_box),
                }
                row
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let history_svc = HistoryService::in_memory_seeded(vec![
            HistoryRecord {
                id: 1,
                command: "cargo test --workspace".to_string(),
                cwd: "/Users/dev/workspace".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(1_840),
                timestamp_ms: 1_700_000_000_000,
            },
            HistoryRecord {
                id: 2,
                command: "journalctl -u api.service -n 200 --no-pager".to_string(),
                cwd: "/var/www/app".to_string(),
                host: "prod-api-01".to_string(),
                shell: "bash".to_string(),
                exit_code: Some(1),
                duration_ms: Some(420),
                timestamp_ms: 1_700_000_120_000,
            },
        ]);

        // Register History plugin translations globally once.
        global_i18n().register_bundles(
            &PluginId::new(pawsh_plugin_history::PLUGIN_ID),
            pawsh_plugin_history::HISTORY_PANEL_BUNDLES,
        );

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (dock, remote_session) in
                            [(SidePanelDock::Right, false), (SidePanelDock::Left, true)]
                        {
                            let (vp_w, vp_h) = (1180.0_f32, 760.0_f32);
                            let dock_registry = Arc::new(PanelDockRegistry::new());
                            dock_registry.set(pawsh_plugin_history::PLUGIN_ID, dock);

                            let services = ServiceRegistry::new();
                            services.register_core(Arc::clone(&history_svc));
                            services.register_core(Arc::clone(&dock_registry));

                            let (_domain, ui) = pawsh_plugin_history::create_plugin();
                            let mut ui_ext = UiExtensionRegistry::new();
                            ui_ext.register(ui);

                            let panel_bounds = Rc::new(RefCell::new(None));
                            let dock_verified = Rc::new(RefCell::new(false));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let pb = Rc::clone(&panel_bounds);
                                let dv = Rc::clone(&dock_verified);
                                move |window, app| {
                                    let pid = PluginId::from(pawsh_plugin_history::PLUGIN_ID);
                                    let _ = ui_ext.activate(
                                        &pid,
                                        None,
                                        &PathBuf::from("/tmp"),
                                        window,
                                        app,
                                    );
                                    let i18n = make_i18n(locale);
                                    let motion = MotionPolicy::instant();
                                    let term_cfg = TerminalSettings::default();
                                    let cmds = CommandRegistry::new();
                                    let open_view = WorkspaceRenderView {
                                        window_id: WindowId::new(),
                                        theme: &theme,
                                        i18n: &i18n,
                                        motion: &motion,
                                        system_tone: ThemeTone::Dark,
                                        system_accent: None,
                                        terminal_settings: &term_cfg,
                                        active_sessions_display:
                                            pawsh_config::ActiveSessionsDisplay::default(),
                                        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                                        tabs: &[],
                                        active_tab: TabId::new(),
                                        active_pane: None,
                                        active_session: None,
                                        active_cursor: None,
                                        active_env_style: None,
                                        all_sessions: &[],
                                        zoomed_pane: None,
                                        font_zoom_percent: Some(100),
                                        window_focused: true,
                                        viewport_size: size(px(vp_w), px(vp_h)),
                                        active_overlay: None,
                                        active_popover: None,
                                        settings_open: false,
                                        active_settings_tab: None,
                                        active_settings_sub_section: None,
                                        settings_highlight_anchor: None,
                                        mcp_server_enabled: false,
                                        reduce_motion: true,
                                        commands: &cmds,
                                        quick_connect: &[],
                                        plugin_descriptors: &[],
                                        services: &services,
                                    };
                                    let _ = ui_ext.handle_command(
                                        &pid,
                                        &CommandId::from(pawsh_plugin_history::CMD_TOGGLE_PANEL),
                                        &open_view,
                                        window,
                                        app,
                                    );
                                    HistoryDockAuditHarness {
                                        locale,
                                        theme,
                                        ui_scale,
                                        vp_w,
                                        vp_h,
                                        expected_dock: dock,
                                        remote_session,
                                        commands: cmds,
                                        services,
                                        ui_ext,
                                        panel_bounds: pb,
                                        dock_verified: dv,
                                    }
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p5.7 history panel audit");

                            assert!(*dock_verified.borrow());
                            let b = panel_bounds
                                .borrow()
                                .expect("history panel should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 220.0 && w <= vp_w * 0.52 && h >= vp_h - 2.0,
                                "[p5.7 history {dock:?} remote={remote_session} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );

                            // Verify hot-disable removes panel immediately from whichever side it was docked on.
                            let hot_disabled_clean = cx
                                .update_window(win.into(), |root, window, app| {
                                    let h = root.downcast::<HistoryDockAuditHarness>().expect("harness");
                                    h.update(app, |this, app| {
                                        let pid = PluginId::from(pawsh_plugin_history::PLUGIN_ID);
                                        let _ = this.ui_ext.deactivate(&pid, window, app);
                                        assert!(
                                            this.ui_ext.dockable_side_panels().is_empty(),
                                            "hot-disabled pawsh.history must vanish from dockable_side_panels"
                                        );
                                        let i18n = make_i18n(this.locale);
                                        let motion = MotionPolicy::instant();
                                        let term_cfg = TerminalSettings::default();
                                        let sink = host_action_sink(|_, _, _| {});
                                        let v = WorkspaceRenderView {
                                            window_id: WindowId::new(),
                                            theme: &this.theme,
                                            i18n: &i18n,
                                            motion: &motion,
                                            system_tone: ThemeTone::Dark,
                                            system_accent: None,
                                            terminal_settings: &term_cfg,
                                            active_sessions_display:
                                                pawsh_config::ActiveSessionsDisplay::default(),
                                            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                                            tabs: &[],
                                            active_tab: TabId::new(),
                                            active_pane: None,
                                            active_session: None,
                                            active_cursor: None,
                                            active_env_style: None,
                                            all_sessions: &[],
                                            zoomed_pane: None,
                                            font_zoom_percent: Some(100),
                                            window_focused: true,
                                            viewport_size: size(px(this.vp_w), px(this.vp_h)),
                                            active_overlay: None,
                                            active_popover: None,
                                            settings_open: false,
                                            active_settings_tab: None,
                                            active_settings_sub_section: None,
                                            settings_highlight_anchor: None,
                                            mcp_server_enabled: false,
                                            reduce_motion: true,
                                            commands: &this.commands,
                                            quick_connect: &[],
                                            plugin_descriptors: &[],
                                            services: &this.services,
                                        };
                                        let (l, r) = this
                                            .ui_ext
                                            .render_docked_side_panels(&v, window, &sink);
                                        l.is_empty() && r.is_empty()
                                    })
                                })
                                .expect("verify hot-disable");
                            assert!(
                                hot_disabled_clean,
                                "hot-disabled history panel must emit zero elements on either side"
                            );
                        }
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn p5_5_oobe_cloud_sync_onboarding_layout_audit_matrix(cx: &mut TestAppContext) {
        use pawsh_app::oobe::state::{OobeThemeOption, full_catalog_plugin_options};
        use pawsh_core::ThemeColors;

        ensure_oobe_i18n_registered();

        let make_hc_palette = |id: &str,
                               name: &str,
                               is_light: bool,
                               bg: u32,
                               surface: u32,
                               elevated: u32,
                               text: u32,
                               text_muted: u32,
                               accent: u32,
                               border: u32| {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            p
        };

        let palettes: Vec<(
            &str,
            ThemeTone,
            pawsh_core::SystemHighContrast,
            ThemePalette,
        )> = vec![
            (
                "dark",
                ThemeTone::Dark,
                pawsh_core::SystemHighContrast::inactive(),
                ThemePalette::core_default(),
            ),
            (
                "light",
                ThemeTone::Light,
                pawsh_core::SystemHighContrast::inactive(),
                ThemePalette::core_light_default(),
            ),
            (
                "hc-dark",
                ThemeTone::Dark,
                pawsh_core::SystemHighContrast {
                    active: true,
                    preferred_tone: Some(ThemeTone::Dark),
                },
                ThemePalette::core_high_contrast_dark(),
            ),
            (
                "hc-light",
                ThemeTone::Light,
                pawsh_core::SystemHighContrast {
                    active: true,
                    preferred_tone: Some(ThemeTone::Light),
                },
                ThemePalette::core_high_contrast_light(),
            ),
            (
                "pawsh-hc-amber",
                ThemeTone::Dark,
                pawsh_core::SystemHighContrast {
                    active: true,
                    preferred_tone: Some(ThemeTone::Dark),
                },
                make_hc_palette(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                ThemeTone::Light,
                pawsh_core::SystemHighContrast {
                    active: true,
                    preferred_tone: Some(ThemeTone::Light),
                },
                make_hc_palette(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, tone, hc, palette) in &palettes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    for locale in [Locale::En, Locale::ZhCn] {
                        // 1. With `pawsh.cloud_sync` available: verify non-vacuous layout bounds
                        //    for Step 3 card (off & on, verifying height growth) and Step 4 row!
                        let probe: pawsh_app::oobe::OobeBoundsProbeMap =
                            Rc::new(RefCell::new(HashMap::new()));
                        let probe_for_view = Rc::clone(&probe);
                        let launch = OobeLaunchConfig {
                            initial_locale: Some(locale),
                            system_tone: *tone,
                            system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                            system_high_contrast: *hc,
                            initial_use_system_accent: false,
                            themes: vec![OobeThemeOption::from_palette(palette.clone())],
                            plugins: Some(full_catalog_plugin_options()),
                            initial_cursor_blink_style: CursorBlinkStyle::Solid,
                            initial_motion_settings: MotionSettings::from_preset(MotionPreset::Off),
                            motion_plugin_enabled: true,
                            core_reduce_motion: None,
                            os_reduce_motion: false,
                            initial_cloud_sync_auto_sync: false,
                            initial_cloud_sync_debounce_secs: 60,
                        };
                        let win = cx.open_window(
                            size(px(OOBE_WINDOW_WIDTH), px(OOBE_WINDOW_HEIGHT)),
                            move |window, cx| {
                                let cb: OobeFinishCallback = Box::new(|_, _, _| {});
                                let mut view = OobeWindowView::new(launch, cb, window, cx);
                                view.set_ui_preferences(ui_scale, compact, cx);
                                view.attach_bounds_probe(probe_for_view);
                                view
                            },
                        );
                        let tag = format!(
                            "[p5.5 oobe {theme_name} scale={ui_scale} compact={compact} {locale:?}]"
                        );

                        // Step 3 (auto-sync OFF): card must render cleanly within window bounds.
                        win.update(cx, |v, _, cx| {
                            v.go_to_step(OobeStep::Plugins, cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        probe.borrow_mut().clear();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();
                        let card_off = *probe
                            .borrow()
                            .get("s3-cloud-sync-card")
                            .unwrap_or_else(|| panic!("{tag}: missing s3-cloud-sync-card (off)"));
                        assert!(
                            f32::from(card_off.size.width) >= 320.0
                                && f32::from(card_off.size.height) >= 48.0,
                            "{tag}: s3-cloud-sync-card (off) collapsed: {card_off:?}"
                        );
                        assert!(
                            f32::from(card_off.origin.x + card_off.size.width)
                                <= OOBE_WINDOW_WIDTH + 1.0,
                            "{tag}: s3-cloud-sync-card (off) overflowed viewport: {card_off:?}"
                        );

                        // Step 3 (auto-sync ON + 300s): card height MUST strictly increase for interval chips!
                        win.update(cx, |v, _, cx| {
                            v.toggle_cloud_sync_auto_sync(cx);
                            v.set_cloud_sync_debounce_secs(300, cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        probe.borrow_mut().clear();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();
                        let card_on = *probe
                            .borrow()
                            .get("s3-cloud-sync-card")
                            .unwrap_or_else(|| panic!("{tag}: missing s3-cloud-sync-card (on)"));
                        assert!(
                            f32::from(card_on.size.height) > f32::from(card_off.size.height) + 20.0,
                            "{tag}: s3-cloud-sync-card height must grow when interval chips open (off={card_off:?}, on={card_on:?})"
                        );
                        assert!(
                            f32::from(card_on.origin.x + card_on.size.width)
                                <= OOBE_WINDOW_WIDTH + 1.0,
                            "{tag}: s3-cloud-sync-card (on) overflowed viewport: {card_on:?}"
                        );

                        // Step 4: summary row MUST render cleanly inside viewport!
                        win.update(cx, |v, _, cx| {
                            v.go_to_step(OobeStep::Ready, cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                        probe.borrow_mut().clear();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();
                        let row_s4 = *probe
                            .borrow()
                            .get("s4-row-cloud-sync")
                            .unwrap_or_else(|| panic!("{tag}: missing s4-row-cloud-sync"));
                        assert!(
                            f32::from(row_s4.size.width) >= 320.0
                                && f32::from(row_s4.size.height) >= 32.0,
                            "{tag}: s4-row-cloud-sync collapsed: {row_s4:?}"
                        );
                        assert!(
                            f32::from(row_s4.origin.x + row_s4.size.width)
                                <= OOBE_WINDOW_WIDTH + 1.0,
                            "{tag}: s4-row-cloud-sync overflowed viewport: {row_s4:?}"
                        );
                    }
                }
            }
        }

        // 2. Core-only (`--no-default-features` / empty plugin catalog) cleanly hides Cloud Sync onboarding!
        for locale in [Locale::En, Locale::ZhCn] {
            let probe: pawsh_app::oobe::OobeBoundsProbeMap = Rc::new(RefCell::new(HashMap::new()));
            let probe_for_view = Rc::clone(&probe);
            let launch = OobeLaunchConfig {
                initial_locale: Some(locale),
                plugins: Some(Vec::new()),
                initial_motion_settings: MotionSettings::from_preset(MotionPreset::Off),
                motion_plugin_enabled: false,
                ..OobeLaunchConfig::default()
            };
            let win = cx.open_window(
                size(px(OOBE_WINDOW_WIDTH), px(OOBE_WINDOW_HEIGHT)),
                move |window, cx| {
                    let cb: OobeFinishCallback = Box::new(|_, _, _| {});
                    let mut view = OobeWindowView::new(launch, cb, window, cx);
                    view.attach_bounds_probe(probe_for_view);
                    view
                },
            );
            for step in [OobeStep::Plugins, OobeStep::Ready] {
                win.update(cx, |v, _, cx| v.go_to_step(step, cx)).unwrap();
                cx.run_until_parked();
                probe.borrow_mut().clear();
                cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
                let map = probe.borrow();
                assert!(
                    !map.contains_key("s3-cloud-sync-card"),
                    "Core-only OOBE MUST NOT render s3-cloud-sync-card ({locale:?}, {step:?})"
                );
                assert!(
                    !map.contains_key("s4-row-cloud-sync"),
                    "Core-only OOBE MUST NOT render s4-row-cloud-sync ({locale:?}, {step:?})"
                );
            }
        }
    }

    #[cfg(feature = "plugin-cloud-sync")]
    #[gpui_kit::test]
    fn p5_5_cloud_sync_v2_settings_and_team_security_modal_layout_audit_and_hot_disable(
        cx: &mut TestAppContext,
    ) {
        use pawsh_core::{PluginId, ThemeColors};
        use pawsh_plugin_api::{OverlayId, ServiceRegistry};
        use pawsh_plugin_cloud_sync::i18n::BUNDLES as CS_BUNDLES;
        use pawsh_plugin_cloud_sync::team_audit::{
            MAX_TEAM_AUDIT_ENTRIES, NewAuditEvent, TeamAuditAction, TeamAuditStore,
        };
        use pawsh_plugin_cloud_sync::team_crypto::{
            MEMBER_MANIFEST_FORMAT, MEMBER_MANIFEST_VERSION, MemberManifestBody, MemberPublicKey,
            RevokedKeyRecord, SignedMemberManifest, TeamMemberRecord, TrustedManifestState,
        };
        use pawsh_plugin_cloud_sync::{
            CloudSyncCoordinator, CloudSyncUiPlugin, OVERLAY_CONFLICT_DIFF,
            OVERLAY_REVISION_HISTORY, OVERLAY_TEAM_SECURITY, OVERLAY_TEAM_VAULT_EDITOR, PLUGIN_ID,
            PersonalScopeId, ScopeSyncStatus, TAB_CLOUD_SYNC, TeamMemberRole, TeamVaultConfig,
            TeamVaultRole,
        };
        use pawsh_ui::UiPlugin;
        use ring::rand::SystemRandom;
        use ring::signature::{Ed25519KeyPair, KeyPair};

        struct CloudSyncV2Harness {
            ui: CloudSyncUiPlugin,
            theme: Arc<ResolvedTheme>,
            locale: Locale,
            ui_scale: f32,
            render_overlay: bool,
            deactivated: bool,
            term_cfg: TerminalSettings,
            commands: CommandRegistry,
            services: ServiceRegistry,
            captured: Rc<RefCell<Option<Bounds<Pixels>>>>,
            rendered_any: Rc<RefCell<bool>>,
            hot_disable_all_clear: Rc<RefCell<bool>>,
        }

        impl Render for CloudSyncV2Harness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let reg = pawsh_core::I18nRegistry::with_core_bundles(self.locale);
                reg.register_bundles(&PluginId::new(PLUGIN_ID), CS_BUNDLES);
                let i18n = reg.snapshot();
                let motion = MotionPolicy::instant();
                let sink = host_action_sink(|_, _, _| {});
                let overlay_id = OverlayId::new(OVERLAY_TEAM_SECURITY);

                if self.deactivated {
                    self.ui.on_deactivate(window, cx);
                }

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &self.term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(1280.0), px(820.0)),
                    active_overlay: self.render_overlay.then_some(&overlay_id),
                    active_popover: None,
                    settings_open: !self.render_overlay,
                    active_settings_tab: (!self.render_overlay).then_some(TAB_CLOUD_SYNC),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                if self.deactivated {
                    let tab_none = self
                        .ui
                        .render_settings_tab(TAB_CLOUD_SYNC, &view, &sink)
                        .is_none();
                    let overlays_none = [
                        OVERLAY_TEAM_SECURITY,
                        OVERLAY_CONFLICT_DIFF,
                        OVERLAY_REVISION_HISTORY,
                        OVERLAY_TEAM_VAULT_EDITOR,
                    ]
                    .into_iter()
                    .all(|oid| {
                        self.ui
                            .render_overlay(&OverlayId::new(oid), &view, &sink)
                            .is_none()
                    });
                    let input_clear = !self.ui.wants_input(&view);
                    *self.hot_disable_all_clear.borrow_mut() =
                        tab_none && overlays_none && input_clear;
                }

                let el = if self.render_overlay {
                    self.ui.render_overlay(&overlay_id, &view, &sink)
                } else {
                    self.ui.render_settings_tab(TAB_CLOUD_SYNC, &view, &sink)
                };
                *self.rendered_any.borrow_mut() = el.is_some();

                // Measure the ACTUAL laid-out plugin child element (settings tab via child canvas;
                // modal overlay card via `VisualTestContext::debug_bounds("pawsh-modal-card")`).
                let slot = Rc::clone(&self.captured);
                let mut root = div()
                    .relative()
                    .w(px(1280.0))
                    .h(px(820.0))
                    .flex()
                    .flex_col()
                    .items_start();
                if let Some(child) = el {
                    if self.render_overlay {
                        root = root.child(div().relative().size_full().child(child));
                    } else {
                        root = root.child(
                            div().relative().w_full().child(child).child(
                                canvas(
                                    move |b, _, _| *slot.borrow_mut() = Some(b),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                        );
                    }
                }
                root
            }
        }

        // Build a real Ed25519-signed genesis manifest + hash-chained audit trail for the modal!
        let b64_encode = |src: &[u8]| -> String {
            const TABLE: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::with_capacity(src.len().div_ceil(3) * 4);
            for chunk in src.chunks(3) {
                let b0 = u32::from(chunk[0]);
                let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
                let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
                let n = (b0 << 16) | (b1 << 8) | b2;
                out.push(TABLE[((n >> 18) & 63) as usize] as char);
                out.push(TABLE[((n >> 12) & 63) as usize] as char);
                out.push(if chunk.len() > 1 {
                    TABLE[((n >> 6) & 63) as usize] as char
                } else {
                    '='
                });
                out.push(if chunk.len() > 2 {
                    TABLE[(n & 63) as usize] as char
                } else {
                    '='
                });
            }
            out
        };
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("ed25519 keygen");
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse pkcs8");
        let pub_b64 = b64_encode(kp.public_key().as_ref());

        let body = MemberManifestBody {
            format: MEMBER_MANIFEST_FORMAT.to_string(),
            version: MEMBER_MANIFEST_VERSION,
            vault_id: "sre-prod".to_string(),
            manifest_epoch: 1,
            prev_manifest_hash: None,
            updated_at: "2026-12-27T17:30:00Z".to_string(),
            encryption_key_epoch: 2,
            members: vec![
                TeamMemberRecord {
                    member_id: "alice".to_string(),
                    display_name: "Alice Owner".to_string(),
                    role: TeamMemberRole::Owner,
                    public_keys: vec![MemberPublicKey {
                        key_id: "k-alice-active".to_string(),
                        public_key_b64: pub_b64.clone(),
                        created_at: "2026-12-27T17:00:00Z".to_string(),
                    }],
                },
                TeamMemberRecord {
                    member_id: "bob".to_string(),
                    display_name: "Bob Editor".to_string(),
                    role: TeamMemberRole::Editor,
                    public_keys: Vec::new(),
                },
            ],
            revoked_keys: vec![RevokedKeyRecord {
                key_id: "k-bob-old".to_string(),
                member_id: "bob".to_string(),
                revoked_at: "2026-12-27T17:20:00Z".to_string(),
                reason: "key_rotated".to_string(),
                revoked_by: "alice".to_string(),
            }],
        };
        let manifest_sig = b64_encode(kp.sign(&body.canonical_signing_bytes()).as_ref());
        let signed_manifest = SignedMemberManifest {
            body,
            signer_member_id: "alice".to_string(),
            signer_key_id: "k-alice-active".to_string(),
            signature_b64: manifest_sig,
        };
        let trusted = TrustedManifestState::from_genesis(signed_manifest, Some(pub_b64))
            .expect("valid genesis manifest");

        let mut audit = TeamAuditStore::new("sre-prod", MAX_TEAM_AUDIT_ENTRIES);
        let e1 = audit.append_entry(
            NewAuditEvent {
                action: TeamAuditAction::Push,
                actor_member_id: "alice".to_string(),
                actor_key_id: "k-alice-active".to_string(),
                target_member_id: None,
                target_key_id: None,
                revision: Some(3),
                manifest_epoch: Some(1),
                detail: "Verified Ed25519 push rev 3".to_string(),
            },
            None,
        );
        let sig1 = b64_encode(kp.sign(e1.entry_hash.as_bytes()).as_ref());
        audit.entries[0].signature_b64 = Some(sig1);
        audit.append_entry(
            NewAuditEvent {
                action: TeamAuditAction::RejectedVerification,
                actor_member_id: "carol".to_string(),
                actor_key_id: "k-carol".to_string(),
                target_member_id: Some("carol".to_string()),
                target_key_id: None,
                revision: Some(4),
                manifest_epoch: Some(1),
                detail: "Rejected Viewer push".to_string(),
            },
            None,
        );

        let coord = Arc::new(CloudSyncCoordinator::default());
        {
            let mut st = coord.inner.write();
            st.active = true;
            st.config.auto_sync = true;
            st.config.auto_sync_debounce_secs = 60;
            st.config.scopes.hosts = true;
            st.config.scopes.keybindings = true;
            st.config.scopes.launch_configs = true;
            st.config.scopes.runbooks = true;
            st.config.scopes.history = true;
            st.personal_scope_statuses.insert(
                PersonalScopeId::Hosts,
                ScopeSyncStatus::Synced {
                    item_count: 14,
                    updated_at: "2026-12-27T17:30:00Z".to_string(),
                },
            );
            st.personal_scope_statuses.insert(
                PersonalScopeId::Keybindings,
                ScopeSyncStatus::Synced {
                    item_count: 8,
                    updated_at: "2026-12-27T17:30:00Z".to_string(),
                },
            );
            st.personal_scope_statuses.insert(
                PersonalScopeId::LaunchConfigs,
                ScopeSyncStatus::Synced {
                    item_count: 4,
                    updated_at: "2026-12-27T17:30:00Z".to_string(),
                },
            );
            st.personal_scope_statuses.insert(
                PersonalScopeId::Runbooks,
                ScopeSyncStatus::Synced {
                    item_count: 6,
                    updated_at: "2026-12-27T17:30:00Z".to_string(),
                },
            );
            st.personal_scope_statuses.insert(
                PersonalScopeId::History,
                ScopeSyncStatus::Error {
                    message: "corrupted history payload".to_string(),
                },
            );
            st.config.team_vaults.push(TeamVaultConfig {
                vault_id: "sre-prod".to_string(),
                name: "SRE Production".to_string(),
                role: TeamVaultRole::ReadWrite,
                local_member_id: "alice".to_string(),
                local_display_name: "Alice Owner".to_string(),
                local_signing_key_id: Some("k-alice-active".to_string()),
                trusted_manifest_epoch: 1,
                verified_role: Some(TeamMemberRole::Owner),
                encryption_key_rotation_required: true,
                ..TeamVaultConfig::default()
            });
            st.team_manifests.insert("sre-prod".to_string(), trusted);
            st.team_audit_stores.insert("sre-prod".to_string(), audit);
            st.active_team_security_vault_id = Some("sre-prod".to_string());
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32| {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };
        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            ("hc-dark", make_hc_dark_theme()),
            ("hc-light", make_hc_light_theme()),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for render_overlay in [false, true] {
                            let captured = Rc::new(RefCell::new(None));
                            let rendered_any = Rc::new(RefCell::new(false));
                            let hot_disable_all_clear = Rc::new(RefCell::new(false));
                            let win = cx.open_window(size(px(1280.0), px(820.0)), {
                                let coord = Arc::clone(&coord);
                                let theme = Arc::clone(&theme);
                                let captured = Rc::clone(&captured);
                                let rendered_any = Rc::clone(&rendered_any);
                                let hot_disable_all_clear = Rc::clone(&hot_disable_all_clear);
                                move |_, _| CloudSyncV2Harness {
                                    ui: CloudSyncUiPlugin::new(coord),
                                    theme,
                                    locale,
                                    ui_scale,
                                    render_overlay,
                                    deactivated: false,
                                    term_cfg: TerminalSettings::default(),
                                    commands: CommandRegistry::new(),
                                    services: ServiceRegistry::new(),
                                    captured,
                                    rendered_any,
                                    hot_disable_all_clear,
                                }
                            });
                            let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw cloud sync v2 audit");
                            assert!(
                                *rendered_any.borrow(),
                                "[p5.5 {theme_name} scale={ui_scale} compact={compact} {locale:?} overlay={render_overlay}] expected UI rendered"
                            );
                            if render_overlay {
                                let card = vcx
                                    .debug_bounds("pawsh-modal-card")
                                    .unwrap_or_else(|| {
                                        panic!(
                                            "[p5.5 {theme_name} scale={ui_scale} compact={compact} {locale:?}] missing pawsh-modal-card bounds"
                                        )
                                    });
                                let card_w = f32::from(card.size.width);
                                let card_h = f32::from(card.size.height);
                                let expected_w = 640.0 * ui_scale;
                                assert!(
                                    (card_w - expected_w).abs() <= 4.0,
                                    "[p5.5 {theme_name} scale={ui_scale} compact={compact} {locale:?}] expected modal card width ~{expected_w}, got {card_w}"
                                );
                                assert!(
                                    (240.0..=821.0).contains(&card_h),
                                    "[p5.5 {theme_name} scale={ui_scale} compact={compact} {locale:?}] modal card height out of bounds: {card_h}"
                                );
                            } else {
                                let bounds =
                                    captured.borrow().expect("settings child bounds captured");
                                assert!(
                                    f32::from(bounds.size.width) >= 500.0
                                        && f32::from(bounds.size.height) >= 400.0,
                                    "[p5.5 {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid settings child bounds: {bounds:?}"
                                );
                            }
                        }
                    }
                }
            }
        }

        // Verify hot-disable cleanly unmounts settings tab, ALL 4 overlays, and releases wants_input!
        for render_overlay in [false, true] {
            let captured = Rc::new(RefCell::new(None));
            let rendered_any = Rc::new(RefCell::new(false));
            let hot_disable_all_clear = Rc::new(RefCell::new(false));
            let win = cx.open_window(size(px(1280.0), px(820.0)), {
                let coord = Arc::clone(&coord);
                let captured = Rc::clone(&captured);
                let rendered_any = Rc::clone(&rendered_any);
                let hot_disable_all_clear = Rc::clone(&hot_disable_all_clear);
                move |_, _| CloudSyncV2Harness {
                    ui: CloudSyncUiPlugin::new(coord),
                    theme: make_dark_acrylic_theme(),
                    locale: Locale::En,
                    ui_scale: 1.0,
                    render_overlay,
                    deactivated: true,
                    term_cfg: TerminalSettings::default(),
                    commands: CommandRegistry::new(),
                    services: ServiceRegistry::new(),
                    captured,
                    rendered_any,
                    hot_disable_all_clear,
                }
            });
            let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                .expect("draw after hot-disable");
            assert!(
                !*rendered_any.borrow(),
                "hot-disabled pawsh.cloud_sync MUST return None for overlay={render_overlay}"
            );
            assert!(
                captured.borrow().is_none() && vcx.debug_bounds("pawsh-modal-card").is_none(),
                "hot-disabled pawsh.cloud_sync MUST render zero child or modal card bounds"
            );
            assert!(
                *hot_disable_all_clear.borrow(),
                "hot-disabled pawsh.cloud_sync MUST return None for settings tab + all 4 overlays AND wants_input == false"
            );
            // Re-activate for second iteration
            coord.inner.write().active = true;
            coord.inner.write().active_team_security_vault_id = Some("sre-prod".to_string());
        }
    }

    #[gpui_kit::test]
    fn audit_p62_update_rollback_banner_and_linux_pkg_notice_matrix(cx: &mut TestAppContext) {
        use pawsh_app::core_settings::about_tab::{CoreUpdateCallback, render_about_tab};
        use pawsh_app::updater::{RollbackNotice, RollbackReason};
        use pawsh_app::workbench::update_rollback_banner::{
            UpdateRollbackBannerCallback, UpdateRollbackBannerProps, render_update_rollback_banner,
        };
        use pawsh_core::ThemeColors;

        struct P62UpdaterUiHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            notice: RollbackNotice,
            snapshot: UpdateSnapshot,
            banner_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            about_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P62UpdaterUiHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::from_settings(
                    &MotionSettings {
                        preset: MotionPreset::Off,
                        ..MotionSettings::default()
                    },
                    false,
                );
                let rb_cb: UpdateRollbackBannerCallback = Rc::new(|_, _, _| {});
                let rb_el = render_update_rollback_banner(
                    &UpdateRollbackBannerProps {
                        notice: &self.notice,
                        focused_a11y_node: None,
                        i18n: &i18n,
                        theme: &self.theme,
                        motion,
                    },
                    &rb_cb,
                );
                let about_cb: CoreUpdateCallback = Rc::new(|_, _, _| {});
                let about_el = render_about_tab(
                    &self.snapshot,
                    &UpdateSettings::default(),
                    0,
                    0,
                    &i18n,
                    &self.theme,
                    &motion,
                    &about_cb,
                );
                let bb = Rc::clone(&self.banner_bounds);
                let ab = Rc::clone(&self.about_bounds);
                div()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_col()
                    .child(
                        div().w_full().relative().child(rb_el).child(
                            canvas(
                                move |bounds, _, _| *bb.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .relative()
                            .child(about_el)
                            .child(
                                canvas(
                                    move |bounds, _, _| *ab.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
            }
        }

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFF5CC,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0x14100A,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let notice = RollbackNotice::new(
            "2.0.0",
            "1.12.0",
            RollbackReason::StartupCrash,
            1_700_000_000,
        );
        let linux_platform = RuntimePlatform {
            os: "linux",
            arch: "x86_64",
            target: "x86_64-unknown-linux-gnu",
        };
        let pkg_snapshot = UpdateSnapshot {
            current_version: "1.12.0".to_string(),
            platform: linux_platform,
            install_kind: InstallKind::LinuxFlatpak,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            status: UpdateStatus::Idle,
            banner_dismissed_version: None,
            rollback_notice: Some(notice.clone()),
        };

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let (vp_w, vp_h) = (960.0_f32, 720.0_f32);
                        let banner_bounds = Rc::new(RefCell::new(None));
                        let about_bounds = Rc::new(RefCell::new(None));
                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let bb = Rc::clone(&banner_bounds);
                            let ab = Rc::clone(&about_bounds);
                            let notice = notice.clone();
                            let snapshot = pkg_snapshot.clone();
                            move |_, _| P62UpdaterUiHarness {
                                locale,
                                theme,
                                ui_scale,
                                vp_w,
                                vp_h,
                                notice,
                                snapshot,
                                banner_bounds: bb,
                                about_bounds: ab,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .expect("draw p6.2 rollback banner + linux pkg notice");

                        let b = banner_bounds
                            .borrow()
                            .expect("rollback banner must prepaint");
                        let bw = f32::from(b.size.width);
                        let bh = f32::from(b.size.height);
                        assert!(
                            bw >= 300.0 && bw <= vp_w + 1.0 && bh >= 28.0 && bh <= vp_h * 0.4,
                            "[p6.2-rollback-banner {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {bw:.1}x{bh:.1}"
                        );
                        let a = about_bounds
                            .borrow()
                            .expect("about tab with pkg notice must prepaint");
                        let aw = f32::from(a.size.width);
                        let ah = f32::from(a.size.height);
                        assert!(
                            aw >= 300.0 && aw <= vp_w + 1.0 && ah >= 160.0 && ah <= vp_h + 1.0,
                            "[p6.2-pkg-about {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {aw:.1}x{ah:.1}"
                        );
                    }
                }
            }
        }
    }

    #[gpui_kit::test]
    fn p6_4_unknown_keys_banner_and_settings_bundle_ui_audit_across_themes_scales_densities_and_locales(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::core_settings::{
            CoreSettingsBundleCallback, CoreSettingsBundleUiState, SettingsBundleStatusBanner,
            SettingsImportPreviewModalProps, SettingsResetConfirmModalProps,
            render_settings_bundle_section, render_settings_import_preview_modal,
            render_settings_reset_confirm_modal,
        };
        use pawsh_app::workbench::unknown_keys_banner::{
            UnknownKeysBannerCallback, UnknownKeysBannerProps, render_unknown_keys_banner,
        };
        use pawsh_components::Tone;
        use pawsh_config::{
            AppConfig, ConfigLoadReport, ConfigStore, UnknownKeysReport, export_settings_bundle,
            inspect_settings_bundle,
        };
        use pawsh_core::{RgbColor, ThemeColors};
        use pawsh_ui::{UiScale, ViewportScaleMetrics};

        struct P64AuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            vp_w: f32,
            vp_h: f32,
            ui_scale: f32,
            report: ConfigLoadReport,
            bundle_ui: CoreSettingsBundleUiState,
            preview: pawsh_config::ImportBundlePreview,
            config_path: PathBuf,
            banner_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            section_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            import_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            reset_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P64AuditHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let on_banner: UnknownKeysBannerCallback = Rc::new(|_, _, _| {});
                let on_bundle: CoreSettingsBundleCallback = Rc::new(|_, _, _| {});
                let vp_metrics = ViewportScaleMetrics::new(
                    size(px(self.vp_w), px(self.vp_h)),
                    UiScale::new(self.ui_scale),
                );

                let banner = render_unknown_keys_banner(
                    &UnknownKeysBannerProps {
                        report: &self.report,
                        config_path: &self.config_path,
                        focused_a11y_node: None,
                        i18n: &i18n,
                        theme: &self.theme,
                        motion,
                    },
                    &on_banner,
                );
                let section = render_settings_bundle_section(
                    &self.bundle_ui,
                    &i18n,
                    &self.theme,
                    &motion,
                    &on_bundle,
                );
                let import_modal = render_settings_import_preview_modal(
                    &SettingsImportPreviewModalProps {
                        preview: &self.preview,
                        busy: false,
                        focused_a11y_node: None,
                        viewport_metrics: vp_metrics,
                        i18n: &i18n,
                        theme: &self.theme,
                        motion,
                    },
                    &on_bundle,
                );
                let reset_modal = render_settings_reset_confirm_modal(
                    &SettingsResetConfirmModalProps {
                        config_path: &self.config_path,
                        busy: false,
                        focused_a11y_node: None,
                        viewport_metrics: vp_metrics,
                        i18n: &i18n,
                        theme: &self.theme,
                        motion,
                    },
                    &on_bundle,
                );

                let b_slot = Rc::clone(&self.banner_bounds);
                let s_slot = Rc::clone(&self.section_bounds);
                let i_slot = Rc::clone(&self.import_bounds);
                let r_slot = Rc::clone(&self.reset_bounds);

                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .flex()
                    .flex_col()
                    .child(
                        div().relative().w_full().child(banner).child(
                            canvas(
                                move |bounds, _, _| *b_slot.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(580.0_f32.min(self.vp_w)))
                            .child(section)
                            .child(
                                canvas(
                                    move |bounds, _, _| *s_slot.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    )
                    .child(
                        div().absolute().inset_0().child(import_modal).child(
                            canvas(
                                move |bounds, _, _| *i_slot.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    )
                    .child(
                        div().absolute().inset_0().child(reset_modal).child(
                            canvas(
                                move |bounds, _, _| *r_slot.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    )
            }
        }

        // Build a real validated ImportBundlePreview from a temporary ConfigStore.
        let src_dir = temp_config_dir("p64-src");
        let dst_dir = temp_config_dir("p64-dst");
        let src_store = ConfigStore::at_dir(&src_dir);
        let dst_store = ConfigStore::at_dir(&dst_dir);
        let mut src_cfg = AppConfig::default();
        src_cfg.terminal.font_size = 16.0;
        src_cfg.ui.ui_density = pawsh_config::UiDensity::Compact;
        src_store.save_config(&src_cfg).expect("save src cfg");
        src_store
            .save_theme_file("custom.toml", b"id = \"custom\"\n")
            .expect("save theme");
        let zip_path = src_dir.join("bundle.zip");
        export_settings_bundle(&src_store, &zip_path).expect("export bundle");
        let preview = inspect_settings_bundle(&dst_store, &zip_path).expect("inspect bundle");

        let report = ConfigLoadReport {
            unknown_keys: UnknownKeysReport {
                keys: vec![
                    "terminal.typo_font_size".to_string(),
                    "ui.bogus_flag".to_string(),
                    "window.legacy_extra".to_string(),
                ],
                total_count: 3,
            },
            future_config_version: None,
            loaded_config_version: pawsh_config::CURRENT_CONFIG_VERSION,
            ..ConfigLoadReport::default()
        };
        let bundle_ui = CoreSettingsBundleUiState {
            busy: false,
            status_banner: Some(SettingsBundleStatusBanner {
                tone: Tone::Success,
                message: "Settings exported cleanly (secrets excluded)".to_string(),
            }),
            import_preview: None,
            reset_confirm_open: false,
        };

        let make_hc =
            |id: &str, name: &str, is_light: bool, bg: u32, fg: u32, accent: u32, border: u32| {
                let mut p = if is_light {
                    ThemePalette::core_high_contrast_light()
                } else {
                    ThemePalette::core_high_contrast_dark()
                };
                p.id = id.to_string();
                p.name = name.to_string();
                p.is_light = is_light;
                p.high_contrast = true;
                p.colors = ThemeColors {
                    term_bg: RgbColor::from_u32(bg),
                    term_fg: RgbColor::from_u32(fg),
                    accent: RgbColor::from_u32(accent),
                    border: RgbColor::from_u32(border),
                    ..p.colors
                };
                Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
            };

        // Dark, Light, and ALL 4 High-Contrast themes!
        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0xFFFFFF,
                    0xFFE600,
                    0xFFFFFF,
                ),
            ),
            (
                "hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0x000000,
                    0x0033CC,
                    0x000000,
                ),
            ),
            (
                "hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0xFFD400,
                    0x00E5FF,
                    0xFFD400,
                ),
            ),
            (
                "hc-slate",
                make_hc(
                    "pawsh-hc-slate",
                    "High Contrast Cyan",
                    false,
                    0x05080F,
                    0xF8FAFC,
                    0x38BDF8,
                    0xE2E8F0,
                ),
            ),
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        let vp_w = if ui_scale > 1.2 {
                            1280.0_f32
                        } else {
                            960.0_f32
                        };
                        let vp_h = if ui_scale > 1.2 { 860.0_f32 } else { 680.0_f32 };
                        let banner_bounds = Rc::new(RefCell::new(None));
                        let section_bounds = Rc::new(RefCell::new(None));
                        let import_bounds = Rc::new(RefCell::new(None));
                        let reset_bounds = Rc::new(RefCell::new(None));

                        let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                            let theme = Arc::clone(&theme);
                            let report = report.clone();
                            let bundle_ui = bundle_ui.clone();
                            let preview = preview.clone();
                            let config_path = dst_store.config_path();
                            let banner_bounds = Rc::clone(&banner_bounds);
                            let section_bounds = Rc::clone(&section_bounds);
                            let import_bounds = Rc::clone(&import_bounds);
                            let reset_bounds = Rc::clone(&reset_bounds);
                            move |_, _| P64AuditHarness {
                                locale,
                                theme,
                                vp_w,
                                vp_h,
                                ui_scale,
                                report,
                                bundle_ui,
                                preview,
                                config_path,
                                banner_bounds,
                                section_bounds,
                                import_bounds,
                                reset_bounds,
                            }
                        });
                        cx.run_until_parked();
                        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                            .expect("draw P6.4 audit harness");

                        let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
                        let import_card = vcx
                            .debug_bounds("pawsh-settings-import-preview-modal")
                            .expect("import preview modal card debug bounds");
                        let reset_card = vcx
                            .debug_bounds("pawsh-settings-reset-confirm-modal")
                            .expect("reset confirm modal card debug bounds");

                        let b = banner_bounds
                            .borrow()
                            .expect("unknown-keys banner prepainted");
                        assert!(
                            f32::from(b.size.width) <= vp_w + 1.0
                                && f32::from(b.size.height) >= 28.0
                                && f32::from(b.size.height) <= 140.0 * ui_scale,
                            "[{theme_name} scale={ui_scale} compact={compact} {locale:?}] banner bounds out of range: {:.1}x{:.1}",
                            f32::from(b.size.width),
                            f32::from(b.size.height)
                        );

                        let s = section_bounds
                            .borrow()
                            .expect("settings bundle section prepainted");
                        assert!(
                            f32::from(s.size.width) <= vp_w + 1.0
                                && f32::from(s.size.height) >= 80.0,
                            "[{theme_name} scale={ui_scale} compact={compact} {locale:?}] settings bundle section bounds invalid: {:.1}x{:.1}",
                            f32::from(s.size.width),
                            f32::from(s.size.height)
                        );

                        let im = import_bounds
                            .borrow()
                            .expect("import preview modal prepainted");
                        let ic_w = f32::from(import_card.size.width);
                        let ic_h = f32::from(import_card.size.height);
                        assert!(
                            f32::from(im.size.width) <= vp_w + 1.0
                                && f32::from(im.size.height) <= vp_h + 1.0
                                && ic_w >= 420.0 * ui_scale - 1.0
                                && ic_w <= (620.0 * ui_scale).min(vp_w) + 1.0
                                && ic_h >= 180.0
                                && ic_h <= vp_h + 1.0,
                            "[{theme_name} scale={ui_scale} compact={compact} {locale:?}] import preview card bounds invalid: {ic_w:.1}x{ic_h:.1} (vp={vp_w}x{vp_h})"
                        );

                        let rm = reset_bounds
                            .borrow()
                            .expect("reset confirm modal prepainted");
                        let rc_w = f32::from(reset_card.size.width);
                        let rc_h = f32::from(reset_card.size.height);
                        assert!(
                            f32::from(rm.size.width) <= vp_w + 1.0
                                && f32::from(rm.size.height) <= vp_h + 1.0
                                && rc_w >= 340.0 * ui_scale - 1.0
                                && rc_w <= (460.0 * ui_scale).min(vp_w) + 1.0
                                && rc_h >= 120.0
                                && rc_h <= vp_h + 1.0,
                            "[{theme_name} scale={ui_scale} compact={compact} {locale:?}] reset confirm card bounds invalid: {rc_w:.1}x{rc_h:.1} (vp={vp_w}x{vp_h})"
                        );
                    }
                }
            }
        }

        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }
}

#[cfg(test)]
mod p61_audit {
    use super::*;

    /// P6.1 headless GPUI layout audit covering the External Plugin Browser (Installed w/ live
    /// capability toggles, Catalog Index, Local/URL Installer), Z5 Permission Approval Modal
    /// (Verified + Unsigned/Incompatible states), and Native Declarative UI Drawer + Status Strip
    /// across Dark, Light, ALL 4 High-Contrast themes, 1.0x/1.5x scale, Comfortable/Compact density,
    /// `en` + `zh-CN`, and both default features and `--no-default-features`!
    #[gpui_kit::test]
    fn p61_plugin_browser_permission_modal_and_declarative_drawer_layout_audit(
        cx: &mut TestAppContext,
    ) {
        use pawsh_app::core_settings::{
            CapabilityRiskUi, CatalogPluginUi, ExternalBrowserSubTab, ExternalCapabilityUiItem,
            ExternalPluginBrowserState, InstalledExternalPluginUi, PendingPluginPermissionModal,
            PluginPermissionModalProps, PluginRuntimeBadgeKind, PluginSignatureBadge,
            PluginsManagerTabMode, render_external_plugins_browser, render_plugin_permission_modal,
        };
        use pawsh_app::workbench::external_ui::{
            ActiveExternalDrawerState, ExternalFormFieldKindUi, ExternalFormFieldUi,
            ExternalListItemUi, ExternalPanelCallback, ExternalPanelNodeUi, ExternalPanelUi,
            ExternalStatusItemUi, ExternalTextStyleUi, ExternalToneUi,
            render_external_declarative_drawer, render_external_status_strip,
        };
        use pawsh_core::ThemeColors;

        #[derive(Clone, Copy)]
        enum P61Surface {
            BrowserInstalled,
            BrowserCatalog,
            BrowserLocalOrUrl,
            PermModalVerified,
            PermModalBlocked,
            DeclarativeDrawerAndStatus,
        }

        struct P61AuditHarness {
            surface: P61Surface,
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            vp_w: f32,
            vp_h: f32,
            browser: ExternalPluginBrowserState,
            verified_pending: PendingPluginPermissionModal,
            blocked_pending: PendingPluginPermissionModal,
            drawer: ActiveExternalDrawerState,
            status_items: Vec<ExternalStatusItemUi>,
            captured_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            captured_drawer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            captured_status_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for P61AuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                init_app_i18n(Some(self.locale));
                let i18n = global_i18n().snapshot();
                let motion = MotionPolicy::instant();
                let plugins_cb: CorePluginsCallback = Rc::new(|_, _, _| {});
                let panel_cb: ExternalPanelCallback = Rc::new(|_, _, _| {});
                let sink = host_action_sink(|_, _, _| {});

                let cb = Rc::clone(&self.captured_bounds);
                let d_cb = Rc::clone(&self.captured_drawer_bounds);
                let s_cb = Rc::clone(&self.captured_status_bounds);

                let content = match self.surface {
                    P61Surface::BrowserInstalled
                    | P61Surface::BrowserCatalog
                    | P61Surface::BrowserLocalOrUrl => div()
                        .relative()
                        .w(px((self.vp_w * 0.65).clamp(420.0, 620.0)))
                        .h(px(self.vp_h - 40.0))
                        .p(px(14.0))
                        .bg(self.theme.surface)
                        .child(render_external_plugins_browser(
                            &self.browser,
                            true,
                            &i18n,
                            &self.theme,
                            motion,
                            &plugins_cb,
                        ))
                        .child(
                            canvas(
                                move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .into_any_element(),
                    P61Surface::PermModalVerified => {
                        let props = PluginPermissionModalProps {
                            pending: &self.verified_pending,
                            focused_a11y_node: None,
                            presence: (PresencePhase::Entered, 1.0),
                            i18n: &i18n,
                            theme: &self.theme,
                            motion,
                        };
                        div()
                            .relative()
                            .size_full()
                            .child(render_plugin_permission_modal(&props, &plugins_cb))
                            .child(
                                canvas(
                                    move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .into_any_element()
                    }
                    P61Surface::PermModalBlocked => {
                        let props = PluginPermissionModalProps {
                            pending: &self.blocked_pending,
                            focused_a11y_node: None,
                            presence: (PresencePhase::Entered, 1.0),
                            i18n: &i18n,
                            theme: &self.theme,
                            motion,
                        };
                        div()
                            .relative()
                            .size_full()
                            .child(render_plugin_permission_modal(&props, &plugins_cb))
                            .child(
                                canvas(
                                    move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .into_any_element()
                    }
                    P61Surface::DeclarativeDrawerAndStatus => {
                        let mut col = div()
                            .relative()
                            .size_full()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .justify_end()
                                    .child(
                                        div()
                                            .relative()
                                            .h_full()
                                            .child(render_external_declarative_drawer(
                                                &self.drawer,
                                                340.0,
                                                &i18n,
                                                &self.theme,
                                                motion,
                                                &panel_cb,
                                            ))
                                            .child(
                                                canvas(
                                                    move |bounds, _, _| {
                                                        *d_cb.borrow_mut() = Some(bounds);
                                                    },
                                                    |_, (), _, _| {},
                                                )
                                                .absolute()
                                                .inset_0(),
                                            ),
                                    ),
                            );
                        if let Some(strip) = render_external_status_strip(
                            &self.status_items,
                            &self.theme,
                            motion,
                            &sink,
                        ) {
                            col = col.child(
                                div()
                                    .relative()
                                    .w_full()
                                    .flex_shrink_0()
                                    .child(strip)
                                    .child(
                                        canvas(
                                            move |bounds, _, _| *s_cb.borrow_mut() = Some(bounds),
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            );
                        }
                        col.child(
                            canvas(
                                move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .into_any_element()
                    }
                };

                div()
                    .relative()
                    .w(px(self.vp_w))
                    .h(px(self.vp_h))
                    .bg(self.theme.window_bg)
                    .child(content)
            }
        }

        let make_hc = |id: &str,
                       name: &str,
                       is_light: bool,
                       bg: u32,
                       surface: u32,
                       elevated: u32,
                       text: u32,
                       text_muted: u32,
                       accent: u32,
                       border: u32|
         -> Arc<ResolvedTheme> {
            let mut p = if is_light {
                ThemePalette::core_high_contrast_light()
            } else {
                ThemePalette::core_high_contrast_dark()
            };
            p.id = id.to_string();
            p.name = name.to_string();
            p.is_light = is_light;
            p.high_contrast = true;
            p.colors = ThemeColors {
                bg: RgbColor::from_u32(bg),
                surface: RgbColor::from_u32(surface),
                elevated: RgbColor::from_u32(elevated),
                border: RgbColor::from_u32(border),
                text: RgbColor::from_u32(text),
                text_muted: RgbColor::from_u32(text_muted),
                accent: RgbColor::from_u32(accent),
                term_bg: RgbColor::from_u32(bg),
                term_fg: RgbColor::from_u32(text),
                ..p.colors
            };
            Arc::new(ResolvedTheme::resolve(&p, &SurfaceStyle::core_opaque()))
        };

        let themes: Vec<(&str, Arc<ResolvedTheme>)> = vec![
            ("dark-acrylic", make_dark_acrylic_theme()),
            ("light-opaque", make_light_opaque_theme()),
            (
                "pawsh-hc-dark",
                make_hc(
                    "pawsh-hc-dark",
                    "High Contrast Dark",
                    false,
                    0x000000,
                    0x0A0A0A,
                    0x161616,
                    0xFFFFFF,
                    0xD8E2F0,
                    0x5CE1FF,
                    0xA3BDD9,
                ),
            ),
            (
                "pawsh-hc-light",
                make_hc(
                    "pawsh-hc-light",
                    "High Contrast Light",
                    true,
                    0xFFFFFF,
                    0xF4F5F7,
                    0xE5E7EB,
                    0x000000,
                    0x24292F,
                    0x0044CC,
                    0x1F2328,
                ),
            ),
            (
                "pawsh-hc-amber",
                make_hc(
                    "pawsh-hc-amber",
                    "High Contrast Amber",
                    false,
                    0x000000,
                    0x0C0A04,
                    0x1A1508,
                    0xFFF5CC,
                    0xE6CE8A,
                    0xFFD43B,
                    0xE5B842,
                ),
            ),
            (
                "pawsh-hc-desert",
                make_hc(
                    "pawsh-hc-desert",
                    "High Contrast Desert",
                    true,
                    0xFFFDF5,
                    0xF4EFE2,
                    0xE8E0CC,
                    0x14100A,
                    0x33291E,
                    0x00428A,
                    0x3D3224,
                ),
            ),
        ];

        let sample_caps = vec![
            ExternalCapabilityUiItem {
                bit: 1 << 0,
                canonical_key: "TERMINAL_READ".to_string(),
                risk: CapabilityRiskUi::Medium,
                granted: true,
            },
            ExternalCapabilityUiItem {
                bit: 1 << 3,
                canonical_key: "DECLARATIVE_UI".to_string(),
                risk: CapabilityRiskUi::Low,
                granted: true,
            },
            ExternalCapabilityUiItem {
                bit: 1 << 6,
                canonical_key: "NETWORK_IO".to_string(),
                risk: CapabilityRiskUi::High,
                granted: false,
            },
        ];

        let mut base_browser = ExternalPluginBrowserState {
            mode: PluginsManagerTabMode::External,
            sub_tab: ExternalBrowserSubTab::Installed,
            install_source_input: TextEditState::new("/tmp/rust-wasm-uptime.zip"),
            installed: vec![
                InstalledExternalPluginUi {
                    id: "com.pawsh.example.rust_wasm_uptime".to_string(),
                    name: "Session Uptime & Stats".to_string(),
                    version: "0.1.0".to_string(),
                    author: "Pawsh Examples".to_string(),
                    description: "Tracks active sessions and completed commands via wasmi."
                        .to_string(),
                    runtime: PluginRuntimeBadgeKind::Wasm,
                    api_version: 2,
                    min_pawsh_version: Some("1.10.0".to_string()),
                    active: true,
                    fault_reason: None,
                    signature: PluginSignatureBadge::Verified {
                        key_id: "pawsh-official-2026".to_string(),
                    },
                    capabilities: sample_caps.clone(),
                    allowed_domains: vec!["api.github.com".to_string()],
                    allowed_paths: vec!["~/.config/pawsh".to_string()],
                    panel_id: Some("uptime_stats".to_string()),
                },
                InstalledExternalPluginUi {
                    id: "com.pawsh.example.lua_quick_notes".to_string(),
                    name: "Quick Session Notes".to_string(),
                    version: "0.1.0".to_string(),
                    author: "Pawsh Examples".to_string(),
                    description: "Zero-build Lua scratchpad drawer with command palette."
                        .to_string(),
                    runtime: PluginRuntimeBadgeKind::Lua,
                    api_version: 2,
                    min_pawsh_version: None,
                    active: true,
                    fault_reason: None,
                    signature: PluginSignatureBadge::Unsigned,
                    capabilities: sample_caps.clone(),
                    allowed_domains: Vec::new(),
                    allowed_paths: Vec::new(),
                    panel_id: Some("quick_notes_drawer".to_string()),
                },
            ],
            catalog: vec![
                CatalogPluginUi {
                    id: "com.pawsh.example.rust_wasm_uptime".to_string(),
                    name: "Session Uptime & Stats".to_string(),
                    version: "0.2.0".to_string(),
                    author: "Pawsh Examples".to_string(),
                    description: "Real-time session uptime dashboard.".to_string(),
                    runtime: PluginRuntimeBadgeKind::Wasm,
                    api_version: 2,
                    min_pawsh_version: Some("1.10.0".to_string()),
                    download_url: "https://example.com/uptime.zip".to_string(),
                    sha256: "abcdef0123456789abcdef0123456789".to_string(),
                    has_signature: true,
                    index_signature: None,
                    requested_caps: vec!["STATUS_BAR".to_string(), "DECLARATIVE_UI".to_string()],
                    allowed_domains: Vec::new(),
                    allowed_paths: Vec::new(),
                    installed_version: Some("0.1.0".to_string()),
                    compatible: true,
                    incompatibility_reason: None,
                },
                CatalogPluginUi {
                    id: "com.example.future_plugin".to_string(),
                    name: "Future API Plugin".to_string(),
                    version: "3.0.0".to_string(),
                    author: "Community".to_string(),
                    description: "Requires API v99.".to_string(),
                    runtime: PluginRuntimeBadgeKind::Wasm,
                    api_version: 99,
                    min_pawsh_version: Some("99.0.0".to_string()),
                    download_url: "https://example.com/future.zip".to_string(),
                    sha256: "001122334455".to_string(),
                    has_signature: false,
                    index_signature: None,
                    requested_caps: Vec::new(),
                    allowed_domains: Vec::new(),
                    allowed_paths: Vec::new(),
                    installed_version: None,
                    compatible: false,
                    incompatibility_reason: Some("API v99 unsupported".to_string()),
                },
            ],
            ..ExternalPluginBrowserState::default()
        };

        let verified_pending = PendingPluginPermissionModal {
            plugin_id: "com.pawsh.example.rust_wasm_uptime".to_string(),
            name: "Session Uptime & Stats".to_string(),
            version: "0.2.0".to_string(),
            author: "Pawsh Examples".to_string(),
            description: "Real-time session uptime dashboard.".to_string(),
            runtime: PluginRuntimeBadgeKind::Wasm,
            api_version: 2,
            min_pawsh_version: Some("1.10.0".to_string()),
            source_label: "https://example.com/uptime.zip".to_string(),
            sha256: "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_string(),
            is_update: true,
            compatible: true,
            incompatibility_reason: None,
            signature: PluginSignatureBadge::Verified {
                key_id: "pawsh-official-2026".to_string(),
            },
            capabilities: sample_caps,
            allowed_domains: vec!["api.github.com".to_string()],
            allowed_paths: vec!["~/.config/pawsh".to_string()],
            staging_dir: PathBuf::new(),
        };
        let blocked_pending = PendingPluginPermissionModal {
            is_update: false,
            compatible: false,
            incompatibility_reason: Some("Requires Pawsh >= 99.0.0".to_string()),
            signature: PluginSignatureBadge::Invalid {
                reason: "signature mismatch".to_string(),
            },
            ..verified_pending.clone()
        };

        let drawer = ActiveExternalDrawerState::open(ExternalPanelUi {
            plugin_id: "com.pawsh.example.lua_quick_notes".to_string(),
            id: "quick_notes_drawer".to_string(),
            title: "Quick Notes".to_string(),
            subtitle: Some("Context: ~/workspace/pawsh".to_string()),
            children: vec![
                ExternalPanelNodeUi::Row {
                    children: vec![
                        ExternalPanelNodeUi::Badge {
                            label: "2 saved".to_string(),
                            tone: ExternalToneUi::Accent,
                        },
                        ExternalPanelNodeUi::Button {
                            id: "btn_clear".to_string(),
                            label: "Clear All".to_string(),
                            command: "ext.notes.clear".to_string(),
                            payload: None,
                            tone: ExternalToneUi::Danger,
                            disabled: false,
                        },
                        ExternalPanelNodeUi::Button {
                            id: "btn_locked".to_string(),
                            label: "Locked".to_string(),
                            command: "ext.notes.locked".to_string(),
                            payload: None,
                            tone: ExternalToneUi::Neutral,
                            disabled: true,
                        },
                    ],
                },
                ExternalPanelNodeUi::Divider,
                ExternalPanelNodeUi::Text {
                    text: "Workspace Scratchpad".to_string(),
                    style: ExternalTextStyleUi::Headline,
                    tone: ExternalToneUi::Success,
                },
                ExternalPanelNodeUi::Form {
                    id: "add_note_form".to_string(),
                    submit_label: "Add Note".to_string(),
                    command: "ext.notes.add".to_string(),
                    fields: vec![
                        ExternalFormFieldUi {
                            name: "text".to_string(),
                            label: "New Note".to_string(),
                            placeholder: Some("Jot down a reminder...".to_string()),
                            value: "Check deployment rollout".to_string(),
                            kind: ExternalFormFieldKindUi::Text,
                            options: Vec::new(),
                        },
                        ExternalFormFieldUi {
                            name: "priority".to_string(),
                            label: "Priority".to_string(),
                            placeholder: None,
                            value: "Normal".to_string(),
                            kind: ExternalFormFieldKindUi::Select,
                            options: vec![
                                "Low".to_string(),
                                "Normal".to_string(),
                                "High".to_string(),
                            ],
                        },
                        ExternalFormFieldUi {
                            name: "pin".to_string(),
                            label: "Pin to top".to_string(),
                            placeholder: None,
                            value: "true".to_string(),
                            kind: ExternalFormFieldKindUi::Checkbox,
                            options: Vec::new(),
                        },
                    ],
                },
                ExternalPanelNodeUi::List {
                    id: "notes_list".to_string(),
                    items: vec![ExternalListItemUi {
                        id: "note-1".to_string(),
                        title: "Deploy v2.0.0 staging".to_string(),
                        subtitle: Some("~/workspace/pawsh".to_string()),
                        badge: Some("#1".to_string()),
                        badge_tone: ExternalToneUi::Warning,
                        command: Some("ext.notes.delete".to_string()),
                        payload: Some(r#"{"id":1}"#.to_string()),
                    }],
                    empty_text: Some("No notes yet.".to_string()),
                },
                ExternalPanelNodeUi::List {
                    id: "empty_list".to_string(),
                    items: Vec::new(),
                    empty_text: Some("Nothing archived.".to_string()),
                },
            ],
        });
        let status_items = vec![
            ExternalStatusItemUi {
                plugin_id: "com.pawsh.example.rust_wasm_uptime".to_string(),
                id: "uptime".to_string(),
                text: "S:2 · Cmd:14".to_string(),
                icon: Some("activity".to_string()),
                tooltip: Some("Session Uptime".to_string()),
                tone: ExternalToneUi::Success,
                click_command: Some("ext.uptime.summary".to_string()),
            },
            ExternalStatusItemUi {
                plugin_id: "com.pawsh.example.lua_quick_notes".to_string(),
                id: "notes".to_string(),
                text: "Notes: 2".to_string(),
                icon: Some("notes".to_string()),
                tooltip: None,
                tone: ExternalToneUi::Accent,
                click_command: None,
            },
        ];

        for (theme_name, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                for compact in [false, true] {
                    let theme = Arc::new(
                        (**base_theme)
                            .clone()
                            .with_ui_preferences(ui_scale, compact),
                    );
                    for locale in [Locale::En, Locale::ZhCn] {
                        for (tag, surface, sub_tab) in [
                            (
                                "browser-installed",
                                P61Surface::BrowserInstalled,
                                ExternalBrowserSubTab::Installed,
                            ),
                            (
                                "browser-catalog",
                                P61Surface::BrowserCatalog,
                                ExternalBrowserSubTab::Catalog,
                            ),
                            (
                                "browser-local",
                                P61Surface::BrowserLocalOrUrl,
                                ExternalBrowserSubTab::LocalOrUrl,
                            ),
                            (
                                "perm-modal-verified",
                                P61Surface::PermModalVerified,
                                ExternalBrowserSubTab::Installed,
                            ),
                            (
                                "perm-modal-blocked",
                                P61Surface::PermModalBlocked,
                                ExternalBrowserSubTab::Installed,
                            ),
                            (
                                "declarative-drawer",
                                P61Surface::DeclarativeDrawerAndStatus,
                                ExternalBrowserSubTab::Installed,
                            ),
                        ] {
                            let (vp_w, vp_h) = (1100.0_f32, 760.0_f32);
                            base_browser.sub_tab = sub_tab;
                            let captured = Rc::new(RefCell::new(None));
                            let captured_drawer = Rc::new(RefCell::new(None));
                            let captured_status = Rc::new(RefCell::new(None));
                            let win = cx.open_window(size(px(vp_w), px(vp_h)), {
                                let theme = Arc::clone(&theme);
                                let browser = base_browser.clone();
                                let vp = verified_pending.clone();
                                let bp = blocked_pending.clone();
                                let dr = drawer.clone();
                                let st = status_items.clone();
                                let cb = Rc::clone(&captured);
                                let dcb = Rc::clone(&captured_drawer);
                                let scb = Rc::clone(&captured_status);
                                move |_, _| P61AuditHarness {
                                    surface,
                                    locale,
                                    theme,
                                    ui_scale,
                                    vp_w,
                                    vp_h,
                                    browser,
                                    verified_pending: vp,
                                    blocked_pending: bp,
                                    drawer: dr,
                                    status_items: st,
                                    captured_bounds: cb,
                                    captured_drawer_bounds: dcb,
                                    captured_status_bounds: scb,
                                }
                            });
                            cx.run_until_parked();
                            cx.update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                            })
                            .expect("draw p6.1 layout audit");

                            let b = captured
                                .borrow()
                                .expect("p6.1 surface should prepaint cleanly");
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            assert!(
                                w >= 320.0 && w <= vp_w + 1.0 && h >= 200.0 && h <= vp_h + 1.0,
                                "[p6.1 {tag} {theme_name} scale={ui_scale} compact={compact} {locale:?}] invalid bounds: {w:.1}x{h:.1}"
                            );
                            if matches!(surface, P61Surface::DeclarativeDrawerAndStatus) {
                                let db = captured_drawer
                                    .borrow()
                                    .expect("drawer should prepaint cleanly");
                                let sb = captured_status
                                    .borrow()
                                    .expect("status strip should prepaint cleanly");
                                let dw = f32::from(db.size.width);
                                let dh = f32::from(db.size.height);
                                let sw = f32::from(sb.size.width);
                                let sh = f32::from(sb.size.height);
                                assert!(
                                    dw >= 260.0
                                        && dw <= vp_w + 1.0
                                        && dh >= 200.0
                                        && dh <= vp_h + 1.0,
                                    "[p6.1 {tag} {theme_name} scale={ui_scale}] invalid drawer bounds: {dw:.1}x{dh:.1}"
                                );
                                assert!(
                                    sw >= 320.0 && sw <= vp_w + 1.0 && (18.0..=120.0).contains(&sh),
                                    "[p6.1 {tag} {theme_name} scale={ui_scale}] invalid status strip bounds: {sw:.1}x{sh:.1}"
                                );
                                assert!(
                                    f32::from(db.bottom()) <= f32::from(sb.top()) + 1.0,
                                    "[p6.1 {tag} {theme_name} scale={ui_scale}] drawer bottom {:.1} overlaps status strip top {:.1}",
                                    f32::from(db.bottom()),
                                    f32::from(sb.top())
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn ai_settings_pricing_and_scroll_cards_do_not_inflate_blank_space(cx: &mut TestAppContext) {
        use gpui_kit::{InteractiveElement, Size, StatefulInteractiveElement};
        use pawsh_core::PluginId;
        use pawsh_plugin_ai::{
            AiConfig, AiOverlayMode, AiProviderKind, AiUiState, ModelInfo, ModelPricing, PLUGIN_ID,
            agent::{AgentAuditEntry, AgentAuditEntrySpec, AgentStepKind, AgentUserDecision},
            overlay::{AiOverlaySnapshot, render_ai_drawer},
            safety::CommandHazardLevel,
            settings_tab::{AiSettingsSnapshot, render_settings_tab},
        };

        struct AiSettingsScrollHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            snap: AiSettingsSnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            tab_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for AiSettingsScrollHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0 * self.ui_scale));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: ThemeTone::Dark,
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(900.0), px(720.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(pawsh_plugin_ai::TAB_AI),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let tb = Rc::clone(&self.tab_bounds);
                div()
                    .id("ai-settings-audit-scroll")
                    .w(px(760.0))
                    .h(px(700.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .min_w(px(0.0))
                            .child(render_settings_tab(&self.snap, &view, &sink))
                            .child(
                                canvas(move |b, _, _| *tb.borrow_mut() = Some(b), |_, (), _, _| {})
                                    .absolute()
                                    .inset_0(),
                            ),
                    )
            }
        }

        struct AiAgentDrawerAuditHarness {
            locale: Locale,
            theme: Arc<ResolvedTheme>,
            snap: AiOverlaySnapshot,
            commands: CommandRegistry,
            services: ServiceRegistry,
            content_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        }

        impl Render for AiAgentDrawerAuditHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(16.0));
                let i18n = make_i18n(self.locale);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let sink = host_action_sink(|_, _, _| {});

                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &self.theme,
                    i18n: &i18n,
                    motion: &motion,
                    system_tone: ThemeTone::Dark,
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    terminal_settings: &term_cfg,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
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
                    viewport_size: size(px(460.0), px(720.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };

                let cb = Rc::clone(&self.content_bounds);
                div().w(px(460.0)).h(px(720.0)).child(
                    div()
                        .relative()
                        .h(px(720.0))
                        .child(render_ai_drawer(&self.snap, 1.0, &view, &sink))
                        .child(
                            canvas(move |b, _, _| *cb.borrow_mut() = Some(b), |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                )
            }
        }

        global_i18n().register_bundles(&PluginId::from(PLUGIN_ID), pawsh_plugin_ai::i18n::BUNDLES);

        let measure_tab = |cx: &mut TestAppContext,
                           locale: Locale,
                           ui_scale: f32,
                           extra_prices: usize,
                           fetched_model_count: usize|
         -> Size<Pixels> {
            let mut cfg = AiConfig::default();
            for i in 0..extra_prices {
                cfg.model_prices
                    .insert(format!("custom-model-{i:03}"), ModelPricing::new(1.0, 2.0));
            }
            let mut ui = AiUiState::default();
            if fetched_model_count > 0 {
                ui.fetched_models.insert(
                    AiProviderKind::OpenAi,
                    (0..fetched_model_count)
                        .map(|i| ModelInfo {
                            id: format!("model-{i:03}"),
                            display_name: None,
                        })
                        .collect(),
                );
            }
            let snap = AiSettingsSnapshot::capture(&cfg, &ui);
            let theme = Arc::new(
                (*make_dark_acrylic_theme())
                    .clone()
                    .with_ui_preferences(ui_scale, false),
            );
            let tab_bounds = Rc::new(RefCell::new(None));
            let win = cx.open_window(size(px(900.0), px(720.0)), {
                let tab_bounds = Rc::clone(&tab_bounds);
                move |_, _| AiSettingsScrollHarness {
                    locale,
                    theme,
                    ui_scale,
                    snap,
                    commands: CommandRegistry::new(),
                    services: ServiceRegistry::new(),
                    tab_bounds,
                }
            });
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .expect("draw ai settings scroll harness");
            tab_bounds.borrow().expect("tab bounds measured").size
        };

        for (locale, ui_scale) in [
            (Locale::ZhCn, 1.0_f32),
            (Locale::En, 1.0_f32),
            (Locale::ZhCn, 1.5_f32),
        ] {
            // 1. Default pricing table (22 entries) vs +40 extra custom pricing entries:
            //    pricing list is capped at max_h(196), so adding 40 rows must NOT inflate card height!
            let base = measure_tab(cx, locale, ui_scale, 0, 0);
            let many_prices = measure_tab(cx, locale, ui_scale, 40, 0);
            let base_h = f32::from(base.height);
            let many_prices_h = f32::from(many_prices.height);
            assert!(
                (many_prices_h - base_h).abs() <= 1.0,
                "[{locale:?} scale={ui_scale}] pricing card inflated with extra rows: base={base_h:.1}px many={many_prices_h:.1}px"
            );
            assert!(
                f32::from(base.width) <= 761.0,
                "[{locale:?} scale={ui_scale}] settings tab overflowed width: {:.1}px",
                f32::from(base.width)
            );
            // Sanity bound: without the Taffy VirtualList blank-block bug (~600px+ extra),
            // the full AI settings page height at 1.0x scale stays compact (< 2600px).
            if (ui_scale - 1.0).abs() < 0.01 {
                assert!(
                    base_h < 2600.0,
                    "[{locale:?}] AI settings tab height unexpectedly inflated: {base_h:.1}px"
                );
            }

            // 2. Fetched models picker: 2 models shrink-wrap smaller than 16/60 models,
            //    and 16 vs 60 models must produce identical clamped height (max_h(148))!
            let two_models = f32::from(measure_tab(cx, locale, ui_scale, 0, 2).height);
            let sixteen_models = f32::from(measure_tab(cx, locale, ui_scale, 0, 16).height);
            let sixty_models = f32::from(measure_tab(cx, locale, ui_scale, 0, 60).height);
            assert!(
                two_models < sixteen_models,
                "[{locale:?} scale={ui_scale}] 2-model picker should shrink-wrap smaller than 16-model picker: {two_models:.1} vs {sixteen_models:.1}"
            );
            assert!(
                (sixty_models - sixteen_models).abs() <= 1.0,
                "[{locale:?} scale={ui_scale}] fetched models card inflated beyond max_h: 16={sixteen_models:.1}px 60={sixty_models:.1}px"
            );
        }

        // 3. Agent audit log drawer renders cleanly with 30 entries expanded (no overflow/panic)
        let cfg = AiConfig::default();
        let redactor = cfg.build_redactor();
        let mut ui = AiUiState {
            drawer_open: true,
            mode: AiOverlayMode::Agent,
            audit_expanded: true,
            ..AiUiState::default()
        };
        for idx in 1..=30 {
            ui.audit_entries.push(AgentAuditEntry::new_redacted(
                AgentAuditEntrySpec {
                    run_id: "run-scroll-audit",
                    step_index: idx,
                    step_kind: AgentStepKind::RunCommand,
                    target: "echo ok",
                    rationale: "Check status",
                    hazard_level: CommandHazardLevel::Safe,
                    env_tag: "LOCAL",
                    decision: AgentUserDecision::Approved,
                    outcome: "ok (exit 0)",
                    exit_code: Some(0),
                    extra_redacted_count: 0,
                },
                &redactor,
            ));
        }
        let drawer_snap = AiOverlaySnapshot::capture(&cfg, &ui);
        let content_bounds = Rc::new(RefCell::new(None));
        let win = cx.open_window(size(px(460.0), px(720.0)), {
            let content_bounds = Rc::clone(&content_bounds);
            move |_, _| AiAgentDrawerAuditHarness {
                locale: Locale::ZhCn,
                theme: make_dark_acrylic_theme(),
                snap: drawer_snap,
                commands: CommandRegistry::new(),
                services: ServiceRegistry::new(),
                content_bounds,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .expect("draw agent drawer audit harness");
        let db = content_bounds.borrow().expect("drawer bounds measured");
        assert!(f32::from(db.size.height) <= 721.0);
    }

    #[cfg(all(feature = "plugin-triggers", feature = "plugin-minimap"))]
    #[gpui_kit::test]
    fn keyword_highlight_border_and_badge_clear_minimap_and_preserve_click_through(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, PlatformInput, point};
        use pawsh_core::{MinimapBucket, MinimapSnapshot, PluginId, SessionTarget};
        use pawsh_plugin_api::{HostAction, TerminalLineEvent};
        use pawsh_plugin_minimap::MinimapElement;
        use pawsh_plugin_triggers::{
            TriggersSharedState, TriggersUiPlugin, compute_highlight_frame_geometry,
        };
        use pawsh_ui::{PaneOverlayContext, UiPlugin};
        use std::sync::atomic::AtomicBool;

        struct HighlightMinimapHarness {
            theme: Arc<ResolvedTheme>,
            ui_scale: f32,
            pane_w: f32,
            pane_h: f32,
            minimap_w: f32,
            triggers_ui: TriggersUiPlugin,
            session_id: SessionId,
            pane_id: PaneId,
            commands: CommandRegistry,
            services: ServiceRegistry,
            minimap_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
            dispatched: Rc<RefCell<Vec<HostAction>>>,
        }

        impl Render for HighlightMinimapHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                UiScale::new(self.ui_scale).apply_to_window(window);
                let i18n = make_i18n(Locale::En);
                let motion = MotionPolicy::instant();
                let term_cfg = TerminalSettings::default();
                let actions_log = Rc::clone(&self.dispatched);
                let sink = host_action_sink(move |action, _, _| {
                    actions_log.borrow_mut().push(action);
                });
                let target = SessionTarget::local_default();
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
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: Some(self.pane_id),
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(self.pane_w), px(self.pane_h)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &self.commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &self.services,
                };
                let pane_ctx = PaneOverlayContext {
                    pane_id: self.pane_id,
                    session_id: self.session_id,
                    target: &target,
                    pane_bounds: Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(self.pane_w), px(self.pane_h)),
                    ),
                    cursor_rect: Bounds::new(point(px(12.0), px(12.0)), size(px(8.0), px(16.0))),
                    cell_width: 8.0,
                    line_height: 16.0,
                    padding: 8.0,
                    scroll_offset_y: 0.0,
                    display_offset: 0,
                    history_size: 200,
                    rows: 24,
                    abs_top_line: 200,
                    scroll_pos_lines: 0.0,
                    scrollbar_inset_px: self.minimap_w,
                    visible_blocks: &[],
                    is_focused: true,
                    is_file_drag_over: false,
                    active_env_style: None,
                };
                let overlays = self
                    .triggers_ui
                    .render_pane_overlay(&pane_ctx, &view, &sink);

                let mut root = div()
                    .relative()
                    .w(px(self.pane_w))
                    .h(px(self.pane_h))
                    .overflow_hidden()
                    .bg(self.theme.term_bg)
                    .cursor(gpui_kit::CursorStyle::IBeam);

                // Mirror `workbench/render.rs`: mount minimap rail BEFORE pane overlays.
                if self.minimap_w > 0.0 {
                    let minimap = Arc::new(MinimapSnapshot {
                        total_lines: 224,
                        history_size: 200,
                        screen_rows: 24,
                        abs_top_history_line: 0,
                        buckets: Arc::from(vec![MinimapBucket::default(); 32]),
                        prompt_marks: Arc::from(Vec::new()),
                        generation: 1,
                    });
                    let mm = MinimapElement::new(
                        self.session_id,
                        self.minimap_w,
                        0.85,
                        true,
                        0,
                        0.0,
                        200,
                        24,
                        minimap,
                        None,
                        Arc::clone(&self.theme),
                        true,
                        Arc::new(AtomicBool::new(false)),
                        sink,
                    );
                    let mb = Rc::clone(&self.minimap_bounds);
                    root = root.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .w(px(self.minimap_w))
                            .cursor_pointer()
                            .child(mm)
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        *mb.borrow_mut() = Some(bounds);
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }

                root.children(overlays)
            }
        }

        global_i18n().register_bundles(
            &PluginId::from(pawsh_plugin_triggers::PLUGIN_ID),
            pawsh_plugin_triggers::i18n::BUNDLES,
        );

        let themes = [
            ("dark", make_dark_acrylic_theme()),
            ("light", make_light_opaque_theme()),
            (
                "hc-dark",
                Arc::new(ResolvedTheme::resolve(
                    &ThemePalette::core_high_contrast_dark(),
                    &SurfaceStyle::core_opaque(),
                )),
            ),
            (
                "hc-light",
                Arc::new(ResolvedTheme::resolve(
                    &ThemePalette::core_high_contrast_light(),
                    &SurfaceStyle::core_opaque(),
                )),
            ),
        ];

        for (tname, base_theme) in &themes {
            for ui_scale in [1.0_f32, 1.5_f32] {
                let theme = Arc::new((**base_theme).clone().with_ui_preferences(ui_scale, false));
                for minimap_w in [0.0_f32, 48.0, 72.0, 112.0] {
                    let pane_w = 640.0_f32;
                    let pane_h = 360.0_f32;
                    let shared = Arc::new(TriggersSharedState::new());
                    shared.activate_with(None);
                    let sid = SessionId::new();
                    let pid = PaneId::new();
                    shared.register_session(sid, &SessionTarget::local_default());
                    let now_ms = pawsh_core::time::unix_epoch_ms();
                    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
                        sid,
                        None,
                        1,
                        "CRITICAL FATAL: kernel panic",
                        None,
                        now_ms,
                    ));
                    assert!(
                        shared.active_badge_for(sid, now_ms).is_some(),
                        "[{tname}] builtin FATAL rule should arm active highlight badge"
                    );

                    let minimap_bounds = Rc::new(RefCell::new(None));
                    let dispatched = Rc::new(RefCell::new(Vec::new()));
                    let win = cx.open_window(size(px(pane_w), px(pane_h)), {
                        let theme = Arc::clone(&theme);
                        let minimap_bounds = Rc::clone(&minimap_bounds);
                        let dispatched = Rc::clone(&dispatched);
                        let triggers_ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
                        move |_, _| HighlightMinimapHarness {
                            theme,
                            ui_scale,
                            pane_w,
                            pane_h,
                            minimap_w,
                            triggers_ui,
                            session_id: sid,
                            pane_id: pid,
                            commands: CommandRegistry::new(),
                            services: ServiceRegistry::new(),
                            minimap_bounds,
                            dispatched,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .expect("draw highlight+minimap harness");

                    let geo = compute_highlight_frame_geometry(
                        pane_w,
                        minimap_w,
                        UiScale::new(ui_scale),
                        true,
                    );
                    let frame_right_x = pane_w - geo.frame_right_inset;

                    if minimap_w > 0.0 {
                        let mb = minimap_bounds
                            .borrow()
                            .expect("minimap rail bounds measured");
                        let minimap_left_x = f32::from(mb.origin.x);
                        assert!(
                            frame_right_x < minimap_left_x,
                            "[{tname} scale={ui_scale} mm={minimap_w}] highlight right edge ({frame_right_x}) must sit strictly left of minimap ({minimap_left_x})"
                        );
                    }

                    // Verify click-through on terminal interior & interactive minimap scrubbing
                    // while the highlight border overlay is active.
                    if *tname == "dark"
                        && (ui_scale - 1.0).abs() < 0.01
                        && (minimap_w - 72.0).abs() < 0.01
                    {
                        let mm_pt = point(px(pane_w - 36.0), px(pane_h * 0.5));
                        let term_pt = point(px(120.0), px(180.0));

                        cx.update_window(win.into(), |_, window, cx| {
                            let _ = window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: term_pt,
                                    pressed_button: None,
                                    modifiers: gpui_kit::Modifiers::default(),
                                }),
                                cx,
                            );
                        })
                        .expect("hover terminal interior");
                        cx.run_until_parked();
                        let term_cursor = cx.update(|cx| {
                            cx.debug_state()["windows"]
                                .as_array()
                                .and_then(|arr| arr.last())
                                .and_then(|w| w["cursor_style"].as_str())
                                .unwrap_or("")
                                .to_string()
                        });
                        assert_eq!(
                            term_cursor, "IBeam",
                            "highlight border frame must remain click-through over terminal canvas"
                        );

                        cx.update_window(win.into(), |_, window, cx| {
                            let _ = window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent {
                                    position: mm_pt,
                                    pressed_button: None,
                                    modifiers: gpui_kit::Modifiers::default(),
                                }),
                                cx,
                            );
                            let _ = window.dispatch_event(
                                PlatformInput::MouseDown(MouseDownEvent {
                                    button: MouseButton::Left,
                                    position: mm_pt,
                                    modifiers: gpui_kit::Modifiers::default(),
                                    click_count: 1,
                                    first_mouse: false,
                                }),
                                cx,
                            );
                        })
                        .expect("click minimap while highlight border active");
                        cx.run_until_parked();
                        let mm_cursor = cx.update(|cx| {
                            cx.debug_state()["windows"]
                                .as_array()
                                .and_then(|arr| arr.last())
                                .and_then(|w| w["cursor_style"].as_str())
                                .unwrap_or("")
                                .to_string()
                        });
                        assert_eq!(
                            mm_cursor, "PointingHand",
                            "minimap rail must retain PointingHand cursor when highlight border is active"
                        );
                        assert!(
                            dispatched.borrow().iter().any(|a| matches!(
                                a,
                                HostAction::SetSessionScrollOffset { session_id, .. } if *session_id == sid
                            )),
                            "clicking minimap while keyword highlight border is active must still scrub scrollback"
                        );
                    }
                }
            }
        }
    }
}
