//! Per-pane runtime appearance resolution combining live global settings,
//! per-profile / per-SSH-host [`AppearanceOverrides`], and optional env-isolation
//! automatic theme / subtle background tinting (`P2.3`).
//!
//! Strict precedence:
//! `global settings` < `profile / SSH host AppearanceOverrides` < `env-isolation auto-theme & tint`
//! with unconditional High Contrast protection so WCAG AAA contrast is never broken.

use crate::terminal_pane::effects::{
    TerminalVisualEffects, WallpaperEffectsSpec, WallpaperFitMode,
};
use pawsh_config::{
    AppearanceOverrides, BackgroundImageFit, ProfileAppearancesConfig, TerminalSettings,
    apply_resolved_to_terminal_settings, global_baseline_from_terminal,
};
use pawsh_core::{EnvironmentVisualStyle, SessionTarget};
use pawsh_plugin_api::{ProfileAppearanceLookup, ProfileAppearanceProvider, ServiceRegistry};
use pawsh_ui::{ResolvedTheme, resolve_theme_palette_by_id};
use std::sync::Arc;

/// Fully resolved per-pane visual bundle pushed to a single [`crate::terminal_pane::TerminalPaneView`].
#[derive(Clone, Debug)]
pub struct ResolvedPaneAppearance {
    pub theme: Arc<ResolvedTheme>,
    pub terminal_settings: TerminalSettings,
    pub visual_effects: TerminalVisualEffects,
    pub env_style: Option<EnvironmentVisualStyle>,
}

fn map_bg_fit_to_wallpaper_fit(fit: BackgroundImageFit) -> WallpaperFitMode {
    match fit {
        BackgroundImageFit::Cover => WallpaperFitMode::Cover,
        BackgroundImageFit::Contain => WallpaperFitMode::Contain,
        BackgroundImageFit::Fill => WallpaperFitMode::Fill,
        BackgroundImageFit::Tile => WallpaperFitMode::Tile,
        BackgroundImageFit::Center => WallpaperFitMode::Center,
    }
}

fn map_wallpaper_fit_to_bg_fit(fit: WallpaperFitMode) -> BackgroundImageFit {
    match fit {
        WallpaperFitMode::Cover => BackgroundImageFit::Cover,
        WallpaperFitMode::Contain => BackgroundImageFit::Contain,
        WallpaperFitMode::Fill => BackgroundImageFit::Fill,
        WallpaperFitMode::Tile => BackgroundImageFit::Tile,
        WallpaperFitMode::Center => BackgroundImageFit::Center,
    }
}

/// Looks up the active [`AppearanceOverrides`] for `target`, preferring live persisted
/// overrides (from `config.profile_appearances` for local profiles or [`ProfileAppearanceProvider`]
/// for remote transport profiles such as SSH) so editing a profile updates open panes immediately.
#[must_use]
pub fn lookup_live_target_appearance_overrides(
    target: &SessionTarget,
    profile_appearances: &ProfileAppearancesConfig,
    services: &ServiceRegistry,
) -> Option<AppearanceOverrides> {
    if target.is_local() {
        if let Some(pid) = target.profile_id() {
            return profile_appearances
                .get(pid)
                .and_then(AppearanceOverrides::normalized);
        }
        return target.appearance_overrides();
    }

    if let Some(pid) = target.profile_id()
        && let Some(provider) = services.get::<Arc<dyn ProfileAppearanceProvider>>()
    {
        match provider.appearance_for_profile(&target.transport_id, pid) {
            ProfileAppearanceLookup::Overrides(live) => return live.normalized(),
            ProfileAppearanceLookup::Inherit => return None,
            ProfileAppearanceLookup::Unknown => {}
        }
    }
    target.appearance_overrides()
}

/// Resolves the effective per-pane [`ResolvedPaneAppearance`] for `target` and `env_style`.
///
/// Fast-path: when a pane has no profile/host overrides and no env-isolation theme/tint
/// adjustments, shares `Arc::clone(global_theme)` directly with zero palette recomputation.
#[must_use]
pub fn resolve_pane_appearance_bundle(
    global_theme: &Arc<ResolvedTheme>,
    global_terminal: &TerminalSettings,
    global_visual_effects: &TerminalVisualEffects,
    profile_appearances: &ProfileAppearancesConfig,
    services: &ServiceRegistry,
    target: &SessionTarget,
    env_style: Option<EnvironmentVisualStyle>,
) -> ResolvedPaneAppearance {
    let env_style = env_style.map(|s| s.clamped());
    let overrides = lookup_live_target_appearance_overrides(target, profile_appearances, services);

    let env_has_appearance = !global_theme.palette.high_contrast
        && env_style.as_ref().is_some_and(|e| {
            e.terminal_theme_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                || (e.terminal_bg_tint.is_some() && e.terminal_bg_tint_alpha > 0.001)
        });

    // Zero-allocation fast-path for non-overridden panes.
    if overrides.is_none() && !env_has_appearance {
        return ResolvedPaneAppearance {
            theme: Arc::clone(global_theme),
            terminal_settings: global_terminal.clone(),
            visual_effects: global_visual_effects.clone(),
            env_style,
        };
    }

    let global_wp_path = global_visual_effects
        .wallpaper
        .as_ref()
        .map(|wp| wp.path.to_string_lossy().into_owned());
    let global_wp_opacity = global_visual_effects.wallpaper.as_ref().map_or(
        AppearanceOverrides::DEFAULT_BACKGROUND_IMAGE_OPACITY,
        |wp| wp.opacity,
    );
    let global_wp_fit = global_visual_effects
        .wallpaper
        .as_ref()
        .map_or(BackgroundImageFit::Cover, |wp| {
            map_wallpaper_fit_to_bg_fit(wp.fit)
        });

    let baseline = global_baseline_from_terminal(
        global_terminal,
        global_theme.palette.id.clone(),
        global_theme.eff_window_opacity,
        global_theme.palette.high_contrast,
        global_wp_path.as_deref(),
        global_wp_opacity,
        global_wp_fit,
    );
    let ov = overrides.unwrap_or_default();
    let resolved = ov.resolve_with_env(&baseline, env_style.as_ref());

    // 1. Resolve effective pane theme (theme override -> opacity override -> subtle env bg tint).
    //    When global High Contrast mode is active, only High Contrast theme overrides are
    //    permitted so WCAG AAA legibility is never degraded.
    let mut pane_theme: Option<ResolvedTheme> = if resolved.theme_overridden {
        resolve_theme_palette_by_id(services, &resolved.theme_id)
            .filter(|palette| !global_theme.palette.high_contrast || palette.high_contrast)
            .map(|palette| {
                ResolvedTheme::resolve(&palette, &global_theme.surface_style).with_ui_preferences(
                    global_theme.components.ui_scale,
                    global_theme.components.compact,
                )
            })
    } else {
        None
    };

    if resolved.opacity_overridden {
        let base = pane_theme.as_ref().unwrap_or_else(|| global_theme.as_ref());
        pane_theme = Some(base.with_pane_terminal_opacity(resolved.opacity));
    }

    if let Some(tint_rgb) = resolved.bg_tint
        && resolved.bg_tint_alpha > 0.001
    {
        let base = pane_theme.as_ref().unwrap_or_else(|| global_theme.as_ref());
        pane_theme = Some(base.with_pane_bg_tint(tint_rgb, resolved.bg_tint_alpha));
    }

    let effective_theme = pane_theme.map_or_else(|| Arc::clone(global_theme), Arc::new);

    // 2. Resolve effective per-pane TerminalSettings (font family/size/line-height, cursor)
    let effective_terminal = apply_resolved_to_terminal_settings(global_terminal, &resolved);

    // 3. Resolve effective per-pane visual effects (per-pane wallpaper overrides global wallpaper;
    //    suppressed under High Contrast themes to preserve WCAG AAA text contrast; shaders inherit
    //    cleanly from global visual effects)
    let effective_visual_effects = if effective_theme.palette.high_contrast {
        TerminalVisualEffects {
            wallpaper: None,
            shader: global_visual_effects.shader,
        }
    } else if resolved.background_image_overridden {
        let wallpaper = resolved.background_image.map(|path| WallpaperEffectsSpec {
            path,
            fit: map_bg_fit_to_wallpaper_fit(resolved.background_image_fit),
            opacity: resolved.background_image_opacity,
            blur_radius: 0.0,
            tint_rgb: resolved.bg_tint,
            tint_opacity: resolved.bg_tint_alpha,
        });
        TerminalVisualEffects {
            wallpaper,
            shader: global_visual_effects.shader,
        }
    } else {
        global_visual_effects.clone()
    };

    ResolvedPaneAppearance {
        theme: effective_theme,
        terminal_settings: effective_terminal,
        visual_effects: effective_visual_effects,
        env_style,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{CursorShape, RgbColor, ThemePalette};
    use pawsh_plugin_api::{ThemeCatalogEntry, ThemeCatalogProvider};

    struct StubThemes;

    impl ThemeCatalogProvider for StubThemes {
        fn list_themes(&self) -> Vec<ThemeCatalogEntry> {
            vec![
                ThemeCatalogEntry {
                    id: "custom-prod".to_string(),
                    name: "Custom Prod".to_string(),
                    is_light: false,
                    high_contrast: false,
                    bg: RgbColor::from_u32(0x1E1216),
                    fg: RgbColor::from_u32(0xF8FAFC),
                    accent: RgbColor::from_u32(0xEF4444),
                },
                ThemeCatalogEntry {
                    id: "custom-dev".to_string(),
                    name: "Custom Dev".to_string(),
                    is_light: false,
                    high_contrast: false,
                    bg: RgbColor::from_u32(0x0F172A),
                    fg: RgbColor::from_u32(0xE2E8F0),
                    accent: RgbColor::from_u32(0x38BDF8),
                },
            ]
        }

        fn resolve_theme(&self, id_or_name: &str) -> Option<ThemePalette> {
            match id_or_name {
                "custom-prod" => {
                    let mut p = ThemePalette::core_default();
                    p.id = "custom-prod".to_string();
                    p.name = "Custom Prod".to_string();
                    p.colors.term_bg = RgbColor::from_u32(0x1E1216);
                    Some(p)
                }
                "custom-dev" => {
                    let mut p = ThemePalette::core_default();
                    p.id = "custom-dev".to_string();
                    p.name = "Custom Dev".to_string();
                    p.colors.term_bg = RgbColor::from_u32(0x0F172A);
                    Some(p)
                }
                _ => None,
            }
        }
    }

    struct StubProfileProvider(ProfileAppearanceLookup);

    impl ProfileAppearanceProvider for StubProfileProvider {
        fn appearance_for_profile(
            &self,
            transport_id: &str,
            profile_id: &str,
        ) -> ProfileAppearanceLookup {
            if transport_id == "ssh" && profile_id == "ssh-prod-1" {
                self.0.clone()
            } else {
                ProfileAppearanceLookup::Unknown
            }
        }
    }

    #[test]
    fn non_overridden_pane_reuses_global_theme_arc_directly() {
        let global_theme = ResolvedTheme::core_default();
        let global_term = TerminalSettings::default();
        let global_fx = TerminalVisualEffects::default();
        let profile_apps = ProfileAppearancesConfig::default();
        let services = ServiceRegistry::new();
        let target = SessionTarget::local_default();

        let bundle = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &target,
            None,
        );
        assert!(Arc::ptr_eq(&bundle.theme, &global_theme));
        assert_eq!(bundle.terminal_settings.font_size, global_term.font_size);
    }

    #[test]
    fn split_panes_resolve_distinct_local_and_ssh_appearances_and_respect_precedence() {
        let global_theme = ResolvedTheme::core_default();
        let mut global_term = TerminalSettings {
            font_size: 13.5,
            ..TerminalSettings::default()
        };
        let global_fx = TerminalVisualEffects::default();

        let services = ServiceRegistry::new();
        let catalog: Arc<dyn ThemeCatalogProvider> = Arc::new(StubThemes);
        services.register_core(Arc::new(catalog));

        let mut profile_apps = ProfileAppearancesConfig::default();
        profile_apps.set(
            "unix:/bin/zsh",
            Some(AppearanceOverrides {
                theme: Some("custom-dev".to_string()),
                font_family: Some("Fira Code".to_string()),
                cursor_shape: Some(CursorShape::Beam),
                cursor_blink: Some(false),
                opacity: Some(0.84),
                background_image: Some("~/Pictures/dev.png".to_string()),
                background_image_opacity: Some(0.25),
                background_image_fit: Some(BackgroundImageFit::Contain),
                ..AppearanceOverrides::default()
            }),
        );

        let mut local_target = SessionTarget::local_default();
        local_target.set_profile_id(Some("unix:/bin/zsh"));

        let mut ssh_target = SessionTarget::custom(
            "ssh",
            "prod-web",
            &serde_json::json!({
                "id": "ssh-prod-1",
                "appearance": {
                    "theme": "custom-dev",
                    "font_size": 15.5
                }
            }),
        )
        .expect("ssh target");
        ssh_target.env_tag = Some("prod".to_string());

        let mut prod_env = EnvironmentVisualStyle::prod();
        prod_env.terminal_theme_id = Some("custom-prod".to_string());
        prod_env.terminal_bg_tint = Some(RgbColor::from_u32(0xDC2626));
        prod_env.terminal_bg_tint_alpha = 0.08;

        let local_bundle = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &local_target,
            None,
        );
        let ssh_bundle = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            Some(prod_env.clone()),
        );

        // Local pane gets its own theme, font, cursor, opacity, wallpaper, and inherits live global font_size.
        assert_eq!(local_bundle.theme.palette.id, "custom-dev");
        assert_eq!(local_bundle.terminal_settings.font_family, "Fira Code");
        assert!((local_bundle.terminal_settings.font_size - 13.5).abs() < 0.001);
        assert_eq!(
            local_bundle.terminal_settings.cursor_style,
            CursorShape::Beam
        );
        assert!(!local_bundle.terminal_settings.cursor_blink);
        assert!((local_bundle.theme.eff_window_opacity - 0.84).abs() < 0.001);
        assert!(local_bundle.visual_effects.has_wallpaper());

        // SSH PROD pane gets env-isolation auto-theme (`custom-prod` > profile `custom-dev`), subtle red tint, and its 15.5pt font size!
        assert_eq!(ssh_bundle.theme.palette.id, "custom-prod");
        assert!((ssh_bundle.terminal_settings.font_size - 15.5).abs() < 0.001);
        assert_ne!(
            ssh_bundle.theme.palette.colors.term_bg,
            RgbColor::from_u32(0x1E1216)
        );
        assert_ne!(
            local_bundle.theme.terminal_theme_gen,
            ssh_bundle.theme.terminal_theme_gen
        );

        // Changing global font size updates the local pane (inherited) while SSH pane keeps 15.5pt!
        global_term.font_size = 16.0;
        let local_after_zoom = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &local_target,
            None,
        );
        let ssh_after_zoom = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            Some(prod_env.clone()),
        );
        assert!((local_after_zoom.terminal_settings.font_size - 16.0).abs() < 0.001);
        assert!((ssh_after_zoom.terminal_settings.font_size - 15.5).abs() < 0.001);

        // Hot-disabling env-isolation (`env_style = None`) reverts SSH pane back to profile theme (`custom-dev`) with no tint!
        let ssh_reverted = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            None,
        );
        assert_eq!(ssh_reverted.theme.palette.id, "custom-dev");
        assert_eq!(
            ssh_reverted.theme.palette.colors.term_bg,
            RgbColor::from_u32(0x0F172A)
        );

        // High Contrast guard: HC global theme suppresses non-HC profile theme, env-isolation
        // auto-theme & tint wash, and background wallpaper to preserve WCAG AAA contrast.
        let hc_global = ResolvedTheme::core_high_contrast_dark_default();
        let ssh_hc = resolve_pane_appearance_bundle(
            &hc_global,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            Some(prod_env),
        );
        assert!(ssh_hc.theme.palette.high_contrast);
        assert_eq!(ssh_hc.theme.palette.id, hc_global.palette.id);
        assert!(!ssh_hc.visual_effects.has_wallpaper());

        // Live ProfileAppearanceProvider overrides stale target payload on open SSH sessions.
        let live_provider: Arc<dyn ProfileAppearanceProvider> = Arc::new(StubProfileProvider(
            ProfileAppearanceLookup::Overrides(AppearanceOverrides {
                font_size: Some(18.0),
                ..AppearanceOverrides::default()
            }),
        ));
        services.register_core(Arc::new(live_provider));
        let ssh_live_updated = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            None,
        );
        assert!((ssh_live_updated.terminal_settings.font_size - 18.0).abs() < 0.001);

        // Resetting SSH host overrides to Inherit reverts already-open panes even when target payload is stale!
        let inherit_provider: Arc<dyn ProfileAppearanceProvider> =
            Arc::new(StubProfileProvider(ProfileAppearanceLookup::Inherit));
        services.register_core(Arc::new(inherit_provider));
        let ssh_reset_to_inherit = resolve_pane_appearance_bundle(
            &global_theme,
            &global_term,
            &global_fx,
            &profile_apps,
            &services,
            &ssh_target,
            None,
        );
        assert!(Arc::ptr_eq(&ssh_reset_to_inherit.theme, &global_theme));
        assert!((ssh_reset_to_inherit.terminal_settings.font_size - 16.0).abs() < 0.001);
    }
}
