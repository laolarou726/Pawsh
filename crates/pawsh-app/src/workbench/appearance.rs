//! Theme, motion policy, OS appearance probe, highlighter, environment style, local profile
//! appearance editor, UI scale/density, and side-panel dock helpers for [`PawshWorkbench`].

use super::services::{
    resolve_effective_row_highlighter, resolve_visual_effects_from_host,
    resolve_workbench_motion_policy,
};
use super::{PawshWorkbench, a11y, actions, pane_appearance};
use crate::workspace_hub::AppSharedContext;
use gpui_kit::{BorrowAppContext, Context, Window};
use pawsh_config::{SidePanelDock, UiDensity};
use pawsh_core::{
    BackdropMode, PaneId, PluginId, RgbColor, SessionId, SessionTarget, SystemHighContrast,
};
use pawsh_motion::system::detect_os_reduce_motion_cached;
use pawsh_plugin_api::HostEvent;
use pawsh_ui::MotionPolicy;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

impl PawshWorkbench {
    /// Applies updated OS reduced-motion, system-accent, and high-contrast probe results gathered
    /// off the UI thread.
    pub(super) fn apply_os_probe_updates(
        &mut self,
        next_reduce: bool,
        next_accent: Option<RgbColor>,
        next_high_contrast: SystemHighContrast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reduce_changed = self.chrome.os_reduce_motion != next_reduce;
        let accent_changed = self.chrome.system_accent != next_accent;
        let hc_changed = self.chrome.system_high_contrast != next_high_contrast;
        if !reduce_changed && !accent_changed && !hc_changed {
            return;
        }
        let mut follow = VecDeque::new();
        if reduce_changed {
            self.chrome.os_reduce_motion = next_reduce;
        }
        if accent_changed {
            self.chrome.system_accent = next_accent;
            self.broadcast_host_event(
                &HostEvent::SystemAccentChanged {
                    accent: next_accent,
                },
                &mut follow,
                window,
                cx,
            );
        }
        if hc_changed {
            self.chrome.system_high_contrast = next_high_contrast;
            self.broadcast_host_event(
                &HostEvent::SystemHighContrastChanged {
                    state: next_high_contrast,
                },
                &mut follow,
                window,
                cx,
            );
        }
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Recomputes `Arc<ResolvedTheme>` + `MotionPolicy` from active plugins (honoring OS
    /// `system_tone`, `system_accent`, and `os_reduce_motion`), syncs GPUI global motion state,
    /// updates the OS window backdrop, and pushes the new appearance to every isolated
    /// `TerminalPaneView`.
    pub fn refresh_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.os_reduce_motion = detect_os_reduce_motion_cached();
        let ui_scale = pawsh_ui::UiScale::new(self.state.config.ui.resolved_ui_scale());
        ui_scale.apply_to_window(window);
        self.chrome.theme = Arc::new(
            self.services
                .ui_extensions
                .resolve_appearance_for_system(
                    self.chrome.system_tone,
                    self.chrome.system_accent,
                    self.chrome.system_high_contrast,
                )
                .with_ui_preferences(
                    ui_scale.factor(),
                    self.state.config.ui.ui_density.is_compact(),
                ),
        );
        self.chrome.motion = resolve_workbench_motion_policy(
            &self.services.ui_extensions,
            self.chrome.os_reduce_motion,
            self.state.config.ui.reduce_motion,
        );
        cx.set_global(self.chrome.motion);
        cx.set_reduce_motion(self.chrome.motion.effective_reduced_motion);
        self.overlays
            .settings_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .close_confirm_motion
            .sync_overlay_policy(&self.chrome.motion);
        let backdrop_tier = pawsh_ui::BackdropQualityTier::from_policy(
            &self.chrome.motion,
            self.chrome.theme.palette.high_contrast,
        );
        if self.chrome.theme.palette.high_contrast {
            pawsh_ui::apply_opaque_surface(window);
        } else {
            self.services.ui_extensions.apply_window_surface_with_tier(
                window,
                self.chrome.theme.palette.is_light,
                backdrop_tier,
            );
        }
        pawsh_ui::sync_gpui_kit_theme(&self.chrome.theme, Some(self.chrome.motion), cx);
        pawsh_ui::sync_root_backdrop_deferred(
            self.chrome.theme.palette.high_contrast
                || self.chrome.theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            self.chrome.theme.window_bg,
            window,
            cx,
        );
        self.chrome.visual_effects = resolve_visual_effects_from_host(&self.services.plugin_host);
        self.push_appearance_to_all_panes(cx);
        self.bump_plugin_window_revision();
        cx.notify();
    }

    /// Re-reads wallpaper & visual shader descriptors from `pawsh.window_effects` and pushes
    /// updates to every open terminal pane (no-op when unchanged).
    pub(super) fn refresh_visual_effects(&mut self, cx: &mut Context<Self>) {
        let next = resolve_visual_effects_from_host(&self.services.plugin_host);
        if self.chrome.visual_effects != next {
            self.chrome.visual_effects = next;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    /// Applies cross-window motion & appearance config changes published via [`AppSharedContext`]
    /// from a sibling window without triggering an echo loop.
    #[allow(
        clippy::too_many_arguments,
        reason = "cross-window appearance sync passes each independent shared context field"
    )]
    pub(super) fn apply_cross_window_appearance_sync(
        &mut self,
        shared_motion: Option<MotionPolicy>,
        shared_ui_reduce: Option<bool>,
        shared_ui_scale: f32,
        shared_ui_density: UiDensity,
        shared_system_accent: Option<RgbColor>,
        shared_system_high_contrast: SystemHighContrast,
        shared_configs: Vec<(String, toml::Value)>,
        cx: &mut Context<Self>,
    ) {
        self.state.config.ui.reduce_motion = shared_ui_reduce;
        let ui_scale = pawsh_config::UiSettings::clamp_ui_scale(shared_ui_scale);
        self.state.config.ui.ui_scale = ui_scale;
        self.state.config.ui.ui_density = shared_ui_density;
        for (pid, cfg) in shared_configs {
            self.state.config.plugins.set_raw(&pid, cfg.clone());
            self.services
                .plugin_host
                .notify_config_changed(&PluginId::new(pid), &cfg);
        }
        if shared_system_accent.is_some() && self.chrome.system_accent != shared_system_accent {
            self.chrome.system_accent = shared_system_accent;
            let _ =
                self.services
                    .plugin_host
                    .dispatch_host_event(&HostEvent::SystemAccentChanged {
                        accent: self.chrome.system_accent,
                    });
        }
        if self.chrome.system_high_contrast != shared_system_high_contrast {
            self.chrome.system_high_contrast = shared_system_high_contrast;
            let _ = self.services.plugin_host.dispatch_host_event(
                &HostEvent::SystemHighContrastChanged {
                    state: self.chrome.system_high_contrast,
                },
            );
        }
        self.chrome.os_reduce_motion = detect_os_reduce_motion_cached();
        self.chrome.theme = Arc::new(
            self.services
                .ui_extensions
                .resolve_appearance_for_system(
                    self.chrome.system_tone,
                    self.chrome.system_accent,
                    self.chrome.system_high_contrast,
                )
                .with_ui_preferences(ui_scale, shared_ui_density.is_compact()),
        );
        let resolved_motion = resolve_workbench_motion_policy(
            &self.services.ui_extensions,
            self.chrome.os_reduce_motion,
            self.state.config.ui.reduce_motion,
        );
        self.chrome.motion = shared_motion.unwrap_or(resolved_motion);
        cx.set_global(self.chrome.motion);
        cx.set_reduce_motion(self.chrome.motion.effective_reduced_motion);
        pawsh_ui::sync_gpui_kit_theme(&self.chrome.theme, Some(self.chrome.motion), cx);
        self.overlays
            .settings_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .close_confirm_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.chrome.visual_effects = resolve_visual_effects_from_host(&self.services.plugin_host);
        self.push_appearance_to_all_panes(cx);
    }

    /// Applies a live OS system accent color update across domain/UI plugins, theme tokens,
    /// terminal panes, window surfaces, and sibling windows.
    pub(super) fn handle_system_accent_changed(
        &mut self,
        next_accent: Option<RgbColor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chrome.system_accent == next_accent {
            return;
        }
        self.chrome.system_accent = next_accent;
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::SystemAccentChanged {
                accent: next_accent,
            },
            &mut follow,
            window,
            cx,
        );
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Applies a live OS High Contrast state update across domain/UI plugins, theme tokens,
    /// terminal panes, window surfaces, and sibling windows.
    pub(super) fn handle_system_high_contrast_changed(
        &mut self,
        next_hc: SystemHighContrast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chrome.system_high_contrast == next_hc {
            return;
        }
        self.chrome.system_high_contrast = next_hc;
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::SystemHighContrastChanged { state: next_hc },
            &mut follow,
            window,
            cx,
        );
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Refreshes the active custom [`pawsh_core::RowHighlighter`] and pushes it to all open
    /// terminal panes.
    pub fn refresh_highlighter(&mut self, cx: &mut Context<Self>) {
        self.sessions.active_highlighter = resolve_effective_row_highlighter(
            &self.services.ui_extensions,
            &self.services.plugin_host,
        );
        self.sessions
            .highlighter_mirror
            .write()
            .clone_from(&self.sessions.active_highlighter);
        let hl = self.sessions.active_highlighter.clone();
        for pane in self.sessions.pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_highlighter(hl.clone(), cx);
            });
        }
        cx.notify();
    }

    /// Re-evaluates [`pawsh_core::EnvironmentVisualStyle`] and per-pane appearance across all open
    /// panes and titlebar chrome (ensuring env-isolation auto-theme / background tint toggles and
    /// plugin hot-disable immediately apply or revert cleanly).
    pub fn refresh_environment_styles(&mut self, cx: &mut Context<Self>) {
        let motion = self.chrome.motion;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                let target = self.state.sessions.get(&sid).map(|m| m.target.clone());
                if let Some(target) = target {
                    let resolved = self.resolve_pane_appearance(sid, &target);
                    if let Some(pane) = self.sessions.pane_views.get(&pid) {
                        pane.update(cx, |pane, cx| {
                            pane.set_env_style(resolved.env_style, cx);
                            pane.update_appearance(
                                resolved.theme,
                                motion,
                                resolved.terminal_settings,
                                bold_as_bright,
                                cx,
                            );
                            pane.set_visual_effects(resolved.visual_effects, cx);
                        });
                    }
                }
            }
        }
        self.sync_workspace_hub();
        cx.notify();
    }

    /// Synchronizes persisted `[profile_appearances]` from `config` onto discovered
    /// `LocalTerminalProfile` entries so both Preferences badges and newly launched local tabs
    /// reflect live overrides.
    pub(crate) fn sync_local_profile_appearances(&mut self) {
        for profile in &mut self.state.local_profiles.profiles {
            profile.appearance = self
                .state
                .config
                .profile_appearances
                .get(&profile.id)
                .cloned();
        }
    }

    /// Resolves the effective per-pane theme, terminal typography/cursor settings, visual
    /// effects, and environment style for `(session_id, target)`.
    pub(crate) fn resolve_pane_appearance(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> pane_appearance::ResolvedPaneAppearance {
        let env_style = self.resolve_env_style_for_session(session_id, target);
        pane_appearance::resolve_pane_appearance_bundle(
            &self.chrome.theme,
            &self.state.config.terminal,
            &self.chrome.visual_effects,
            &self.state.config.profile_appearances,
            self.services.plugin_host.services(),
            target,
            env_style,
        )
    }

    /// Opens the centered Z5 Local Terminal Profile Appearance editor dialog for `profile_id`.
    pub fn open_profile_appearance_editor(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(profile) = self
            .state
            .local_profiles
            .profiles
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(profile_id))
            .cloned()
        else {
            return;
        };
        let overrides = self
            .state
            .config
            .profile_appearances
            .get(&profile.id)
            .cloned();
        let editor = crate::core_settings::CoreProfileEditorState::from_profile(
            &profile,
            overrides.as_ref(),
        );
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        let i18n = self.i18n_snapshot();
        let title = i18n.fmt(crate::i18n::AppSettingsKey::profile_appearance_title(
            editor.profile_name.as_str(),
        ));
        let cancel_label = i18n.msg(crate::i18n::AppSettingsKey::ProfileAppearanceCancel);
        let save_label = i18n.msg(crate::i18n::AppSettingsKey::ProfileAppearanceSave);
        a11y::push_profile_editor_modal_scope(
            &mut self.overlays.a11y,
            title.as_str(),
            cancel_label.as_str(),
            save_label.as_str(),
            i18n.locale(),
        );
        self.overlays.profile_editor = Some(editor);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Closes the Local Terminal Profile Appearance editor dialog without saving.
    pub fn close_profile_appearance_editor(&mut self, cx: &mut Context<Self>) {
        if self.overlays.profile_editor.take().is_some() {
            a11y::pop_modal_scope_with_nodes(
                &mut self.overlays.a11y,
                a11y::FOCUS_SCOPE_PROFILE_EDITOR,
                a11y::A11Y_NODE_PROFILE_EDITOR_DIALOG,
            );
            self.sync_pane_scroll_suppression(cx);
            cx.notify();
        }
    }

    /// Handles actions emitted by the Local Terminal Profile Appearance editor dialog.
    pub fn handle_profile_editor_action(
        &mut self,
        action: crate::core_settings::CoreProfileEditorAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::core_settings::CoreProfileEditorAction;
        match action {
            CoreProfileEditorAction::Cancel => {
                self.close_profile_appearance_editor(cx);
            }
            CoreProfileEditorAction::Save => {
                if let Some(editor) = self.overlays.profile_editor.take() {
                    let overrides = editor.appearance.to_overrides();
                    self.state
                        .config
                        .profile_appearances
                        .set(editor.profile_id, overrides);
                    self.sync_local_profile_appearances();
                    a11y::pop_modal_scope_with_nodes(
                        &mut self.overlays.a11y,
                        a11y::FOCUS_SCOPE_PROFILE_EDITOR,
                        a11y::A11Y_NODE_PROFILE_EDITOR_DIALOG,
                    );
                    self.sync_pane_scroll_suppression(cx);
                    self.push_appearance_to_all_panes(cx);
                    self.schedule_debounced_save(cx);
                    cx.notify();
                }
            }
            CoreProfileEditorAction::SetBackgroundImagePath(path) => {
                if let Some(editor) = self.overlays.profile_editor.as_mut() {
                    editor.appearance.background_image.set_text(path);
                    cx.notify();
                }
            }
            CoreProfileEditorAction::Appearance(app_action) => {
                let mut open_picker = false;
                if let Some(editor) = self.overlays.profile_editor.as_mut() {
                    match &app_action {
                        pawsh_ui::AppearanceEditorAction::FocusField(field) => {
                            editor.focused_field = Some(*field);
                        }
                        pawsh_ui::AppearanceEditorAction::SetFieldSelection {
                            field,
                            anchor,
                            cursor,
                        } => {
                            editor.focused_field = Some(*field);
                            let _ = editor
                                .appearance
                                .apply_action(&app_action, &self.state.config.terminal);
                            let _ = (anchor, cursor);
                        }
                        _ => {
                            open_picker = editor
                                .appearance
                                .apply_action(&app_action, &self.state.config.terminal);
                        }
                    }
                }
                if open_picker {
                    let prompt = pawsh_ui::I18nUiExt::msg_shared(
                        self.i18n_snapshot().as_ref(),
                        crate::i18n::AppSettingsKey::ProfileAppearanceBgPickerPrompt,
                    );
                    let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some(prompt),
                    });
                    let win_handle = window.window_handle();
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await
                            && let Some(path) = paths.into_iter().next()
                        {
                            let chosen = path.to_string_lossy().into_owned();
                            let _ = win_handle.update(cx, |_, window, cx| {
                                let _ = this.update(cx, |wb, cx| {
                                    wb.handle_profile_editor_action(
                                        CoreProfileEditorAction::SetBackgroundImagePath(chosen),
                                        window,
                                        cx,
                                    );
                                    window.activate_window();
                                });
                            });
                        }
                    })
                    .detach();
                }
                cx.notify();
            }
        }
    }

    pub fn push_appearance_to_all_panes(&mut self, cx: &mut Context<Self>) {
        let global_theme = Arc::clone(&self.chrome.theme);
        let motion = self.chrome.motion;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let mut pane_sessions: HashMap<PaneId, SessionId> = HashMap::new();
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                pane_sessions.insert(pid, sid);
            }
        }
        for (&pid, pane) in &self.sessions.pane_views {
            let sid = pane_sessions
                .get(&pid)
                .copied()
                .unwrap_or_else(|| pane.read(cx).session_id());
            if let Some(target) = self.state.sessions.get(&sid).map(|m| m.target.clone()) {
                let resolved = self.resolve_pane_appearance(sid, &target);
                pane.update(cx, |pane, cx| {
                    pane.set_env_style(resolved.env_style, cx);
                    pane.update_appearance(
                        resolved.theme,
                        motion,
                        resolved.terminal_settings,
                        bold_as_bright,
                        cx,
                    );
                    pane.set_visual_effects(resolved.visual_effects, cx);
                });
            } else {
                let term = self.state.config.terminal.clone();
                let visual_effects = self.chrome.visual_effects.clone();
                pane.update(cx, |pane, cx| {
                    pane.update_appearance(
                        Arc::clone(&global_theme),
                        motion,
                        term,
                        bold_as_bright,
                        cx,
                    );
                    pane.set_visual_effects(visual_effects, cx);
                });
            }
        }
        for pane in self.sessions.desktop_pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_appearance(Arc::clone(&global_theme), motion, cx);
            });
        }
    }

    pub fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.state.config.terminal.font_size + delta).clamp(10.0, 24.0);
        if (next - self.state.config.terminal.font_size).abs() > 0.01 {
            self.state.config.terminal.font_size = next;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    pub fn reset_font_zoom(&mut self, cx: &mut Context<Self>) {
        let base = self.state.base_font_size.clamp(10.0, 24.0);
        if (self.state.config.terminal.font_size - base).abs() > 0.01 {
            self.state.config.terminal.font_size = base;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    pub fn set_ui_scale(&mut self, scale: f32, window: &mut Window, cx: &mut Context<Self>) {
        let next = pawsh_config::UiSettings::clamp_ui_scale(scale);
        if (self.state.config.ui.resolved_ui_scale() - next).abs() > 0.001 {
            self.state.config.ui.ui_scale = next;
            self.refresh_appearance(window, cx);
            self.bump_shared_appearance_revision(cx);
            self.schedule_debounced_save(cx);
        }
    }

    pub fn adjust_ui_scale(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.state.config.ui.resolved_ui_scale() + delta;
        self.set_ui_scale(next, window, cx);
    }

    pub fn set_ui_density(
        &mut self,
        density: UiDensity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.config.ui.ui_density != density {
            self.state.config.ui.ui_density = density;
            self.refresh_appearance(window, cx);
            self.bump_shared_appearance_revision(cx);
            self.schedule_debounced_save(cx);
        }
    }

    pub fn toggle_ui_density(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if self.state.config.ui.ui_density.is_compact() {
            UiDensity::Comfortable
        } else {
            UiDensity::Compact
        };
        self.set_ui_density(next, window, cx);
    }

    /// Synchronizes dynamic Command Palette panel-dock actions with currently active dockable
    /// side-panel plugins and the active UI locale.
    pub(crate) fn sync_panel_dock_commands(&mut self) {
        let i18n = self.i18n_snapshot();
        actions::sync_panel_dock_commands(
            self.services.plugin_host.commands_mut(),
            self.services.ui_extensions.dockable_side_panels(),
            &i18n,
        );
    }

    /// Updates a plugin's side-panel dock side (`Left` or `Right`), syncs the lock-free
    /// [`pawsh_plugin_api::PanelDockRegistry`] + sibling windows, persists atomically off the UI
    /// thread, and immediately refreshes layout.
    pub(crate) fn set_plugin_panel_dock(
        &mut self,
        plugin_id: &str,
        dock: SidePanelDock,
        cx: &mut Context<Self>,
    ) {
        if !self.state.config.ui.set_plugin_panel_dock(plugin_id, dock) {
            return;
        }
        self.layout
            .panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.publish_panel_docks_to_siblings(cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    /// Toggles `plugin_id`'s side panel between `Left` and `Right` based on its effective dock.
    pub(crate) fn toggle_plugin_panel_dock(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let default_dock = self
            .services
            .ui_extensions
            .dockable_side_panels()
            .iter()
            .find(|d| d.plugin_id.as_str() == plugin_id)
            .map_or(SidePanelDock::Left, |d| d.default_dock);
        let current = self
            .state
            .config
            .ui
            .effective_panel_dock(plugin_id, default_dock);
        self.set_plugin_panel_dock(plugin_id, current.toggled(), cx);
    }

    /// Clears all custom per-plugin side-panel dock overrides back to plugin defaults.
    pub(crate) fn reset_plugin_panel_docks(&mut self, cx: &mut Context<Self>) {
        if !self.state.config.ui.reset_plugin_panel_docks() {
            return;
        }
        self.layout
            .panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.publish_panel_docks_to_siblings(cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    pub(crate) fn publish_panel_docks_to_siblings(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.services.last_seen_panel_docks_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            let docks = self.state.config.ui.plugin_panel_docks.clone();
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.publish_plugin_panel_docks(&docks);
                next_rev = shared.panel_docks_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_panel_docks_rev = next_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }
    }
}
