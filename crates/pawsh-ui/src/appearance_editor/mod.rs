//! Reusable collapsible Appearance Overrides editor and embedded Live Preview mini terminal
//! card shared by Core's Local Terminal Profile editor and `pawsh-plugin-ssh`'s Host Editor (`P2.3`).
//!
//! Pure UI foundation (Layer 2c): depends only on `pawsh-core`, `pawsh-config`,
//! `pawsh-plugin-api`, `pawsh-components`, `pawsh-motion`, and `gpui-kit`. Zero coupling to
//! `pawsh-plugin-themes` or `pawsh-ssh`; resolves theme catalogs dynamically via
//! [`ThemeCatalogProvider`] with automatic fallback to Core's 4 built-in palettes.

mod preview;
mod section;

pub use preview::{render_appearance_preview_card, resolve_preview_appearance};
pub use section::render_appearance_editor_section;

use crate::theme_runtime::ResolvedTheme;
use gpui_kit::{App, SharedString, Window};
use pawsh_components::TextEditState;
use pawsh_config::TerminalSettings;
use pawsh_core::{
    AppearanceOverrides, BackgroundImageFit, CursorShape, EnvironmentVisualStyle, Locale,
    ThemePalette, f32_to_u8_clamped, f32_to_u16_clamped,
};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{ServiceRegistry, ThemeCatalogEntry, ThemeCatalogProvider};
use std::rc::Rc;
use std::sync::Arc;

/// Quick monospace font presets offered inside the per-profile / per-host Appearance editor.
pub const APPEARANCE_FONT_PRESETS: &[&str] = &[
    "JetBrains Mono",
    "SF Mono",
    "Fira Code",
    "Cascadia Mono",
    "Menlo",
    "Consolas",
];

/// Focused text field inside [`AppearanceEditorDraft`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppearanceDraftField {
    FontFamily,
    BackgroundImage,
}

/// Interactive actions emitted by [`render_appearance_editor_section`].
#[derive(Clone, Debug, PartialEq)]
pub enum AppearanceEditorAction {
    ToggleExpanded,
    SetTheme(Option<String>),
    FocusField(AppearanceDraftField),
    SetFieldSelection {
        field: AppearanceDraftField,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetFontFamilyPreset(Option<String>),
    ClearFontFamily,
    StepFontSize(f32),
    ResetFontSize,
    StepLineHeight(f32),
    ResetLineHeight,
    SetCursorShape(Option<CursorShape>),
    SetCursorBlink(Option<bool>),
    SetOpacityPct(Option<u8>),
    ClearBackgroundImage,
    BrowseBackgroundImage,
    SetBackgroundImageFit(Option<BackgroundImageFit>),
    SetBackgroundImageOpacityPct(Option<u8>),
    ResetAll,
}

/// Callback invoked whenever the user interacts with any control in the Appearance section.
pub type AppearanceEditorCallback = Rc<dyn Fn(AppearanceEditorAction, &mut Window, &mut App)>;

/// Editable draft state backing the shared Appearance Overrides editor.
///
/// Numeric overrides are stored as fixed-point integers (`font_size_tenths`,
/// `line_height_hundredths`, `opacity_pct`, `background_image_opacity_pct`) so the draft
/// stays strictly `Eq` and steps deterministically without floating-point drift.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppearanceEditorDraft {
    pub expanded: bool,
    pub theme: Option<String>,
    pub font_family: TextEditState,
    /// Font size in tenths of a point (`90..=320` => `9.0..=32.0 pt`).
    pub font_size_tenths: Option<u16>,
    /// Line height in hundredths (`100..=180` => `1.00..=1.80`).
    pub line_height_hundredths: Option<u16>,
    pub cursor_shape: Option<CursorShape>,
    pub cursor_blink: Option<bool>,
    /// Terminal canvas opacity percentage (`0..=100` => `0.00..=1.00`).
    pub opacity_pct: Option<u8>,
    pub background_image: TextEditState,
    /// Background image opacity percentage (`0..=100` => `0.00..=1.00`).
    pub background_image_opacity_pct: Option<u8>,
    pub background_image_fit: Option<BackgroundImageFit>,
}

impl AppearanceEditorDraft {
    /// Builds a draft initialized from an optional persisted [`AppearanceOverrides`].
    #[must_use]
    pub fn from_overrides(overrides: Option<&AppearanceOverrides>, expanded: bool) -> Self {
        let Some(ov) = overrides.and_then(AppearanceOverrides::normalized) else {
            return Self {
                expanded,
                ..Self::default()
            };
        };
        Self {
            expanded,
            theme: ov.theme,
            font_family: TextEditState::new(ov.font_family.unwrap_or_default()),
            font_size_tenths: ov
                .font_size
                .map(|v| f32_to_u16_clamped((v * 10.0).round(), 90, 320)),
            line_height_hundredths: ov
                .line_height
                .map(|v| f32_to_u16_clamped((v * 100.0).round(), 100, 180)),
            cursor_shape: ov.cursor_shape,
            cursor_blink: ov.cursor_blink,
            opacity_pct: ov
                .opacity
                .map(|v| f32_to_u8_clamped((v * 100.0).round()).min(100)),
            background_image: TextEditState::new(ov.background_image.unwrap_or_default()),
            background_image_opacity_pct: ov
                .background_image_opacity
                .map(|v| f32_to_u8_clamped((v * 100.0).round()).min(100)),
            background_image_fit: ov.background_image_fit,
        }
    }

    /// Converts this draft into a normalized [`AppearanceOverrides`], returning `None`
    /// when every field inherits the global setting.
    #[must_use]
    pub fn to_overrides(&self) -> Option<AppearanceOverrides> {
        let font_family = {
            let t = self.font_family.text().trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let background_image = {
            let t = self.background_image.text().trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let ov = AppearanceOverrides {
            theme: self.theme.clone(),
            font_family,
            font_size: self.font_size_tenths.map(|v| f32::from(v) / 10.0),
            line_height: self.line_height_hundredths.map(|v| f32::from(v) / 100.0),
            cursor_shape: self.cursor_shape,
            cursor_blink: self.cursor_blink,
            opacity: self.opacity_pct.map(|v| f32::from(v) / 100.0),
            background_image: background_image.clone(),
            background_image_opacity: background_image
                .as_ref()
                .and(self.background_image_opacity_pct)
                .map(|v| f32::from(v) / 100.0),
            background_image_fit: background_image.as_ref().and(self.background_image_fit),
        };
        ov.normalized()
    }

    /// Counts active overrides in this draft.
    #[must_use]
    pub fn override_count(&self) -> usize {
        self.to_overrides()
            .as_ref()
            .map_or(0, AppearanceOverrides::override_count)
    }

    /// Returns `true` when at least one appearance attribute is overridden.
    #[inline]
    #[must_use]
    pub fn has_any_override(&self) -> bool {
        self.override_count() > 0
    }

    /// Resets every override field back to Inherit global (preserving `expanded`).
    pub fn reset_all(&mut self) {
        let expanded = self.expanded;
        *self = Self {
            expanded,
            ..Self::default()
        };
    }

    /// Applies an [`AppearanceEditorAction`] directly to this draft.
    ///
    /// Returns `true` when the action asks the host to open the native background image picker
    /// (`AppearanceEditorAction::BrowseBackgroundImage`).
    pub fn apply_action(
        &mut self,
        action: &AppearanceEditorAction,
        global_terminal: &TerminalSettings,
    ) -> bool {
        match action {
            AppearanceEditorAction::ToggleExpanded => {
                self.expanded = !self.expanded;
                false
            }
            AppearanceEditorAction::SetTheme(theme) => {
                self.theme = theme
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                false
            }
            AppearanceEditorAction::FocusField(_) => false,
            AppearanceEditorAction::SetFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                match field {
                    AppearanceDraftField::FontFamily => {
                        self.font_family.set_selection(*anchor, *cursor);
                    }
                    AppearanceDraftField::BackgroundImage => {
                        self.background_image.set_selection(*anchor, *cursor);
                    }
                }
                false
            }
            AppearanceEditorAction::SetFontFamilyPreset(preset) => {
                match preset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(fam) => self.font_family.set_text(fam.to_string()),
                    None => self.font_family.clear(),
                }
                false
            }
            AppearanceEditorAction::ClearFontFamily => {
                self.font_family.clear();
                false
            }
            AppearanceEditorAction::StepFontSize(delta) => {
                let current = self
                    .font_size_tenths
                    .map_or(global_terminal.font_size, |v| f32::from(v) / 10.0);
                let next = (current + *delta).clamp(
                    AppearanceOverrides::MIN_FONT_SIZE,
                    AppearanceOverrides::MAX_FONT_SIZE,
                );
                self.font_size_tenths = Some(f32_to_u16_clamped((next * 10.0).round(), 90, 320));
                false
            }
            AppearanceEditorAction::ResetFontSize => {
                self.font_size_tenths = None;
                false
            }
            AppearanceEditorAction::StepLineHeight(delta) => {
                let current = self
                    .line_height_hundredths
                    .map_or(global_terminal.line_height, |v| f32::from(v) / 100.0);
                let next = (current + *delta).clamp(
                    AppearanceOverrides::MIN_LINE_HEIGHT,
                    AppearanceOverrides::MAX_LINE_HEIGHT,
                );
                self.line_height_hundredths =
                    Some(f32_to_u16_clamped((next * 100.0).round(), 100, 180));
                false
            }
            AppearanceEditorAction::ResetLineHeight => {
                self.line_height_hundredths = None;
                false
            }
            AppearanceEditorAction::SetCursorShape(shape) => {
                self.cursor_shape = *shape;
                false
            }
            AppearanceEditorAction::SetCursorBlink(blink) => {
                self.cursor_blink = *blink;
                false
            }
            AppearanceEditorAction::SetOpacityPct(pct) => {
                self.opacity_pct = pct.map(|v| v.min(100));
                false
            }
            AppearanceEditorAction::ClearBackgroundImage => {
                self.background_image.clear();
                self.background_image_fit = None;
                self.background_image_opacity_pct = None;
                false
            }
            AppearanceEditorAction::BrowseBackgroundImage => true,
            AppearanceEditorAction::SetBackgroundImageFit(fit) => {
                self.background_image_fit = *fit;
                false
            }
            AppearanceEditorAction::SetBackgroundImageOpacityPct(pct) => {
                self.background_image_opacity_pct = pct.map(|v| v.min(100));
                false
            }
            AppearanceEditorAction::ResetAll => {
                self.reset_all();
                false
            }
        }
    }
}

/// Enumerates all available themes from [`ThemeCatalogProvider`] when `pawsh.themes` is active,
/// or falls back cleanly to Core's 4 built-in palettes in Core-only / `--no-default-features` mode.
#[must_use]
pub fn resolve_theme_catalog_entries(services: &ServiceRegistry) -> Vec<ThemeCatalogEntry> {
    if let Some(provider) = services.get::<Arc<dyn ThemeCatalogProvider>>() {
        let entries = provider.list_themes();
        if !entries.is_empty() {
            return entries;
        }
    }
    [
        ThemePalette::core_default(),
        ThemePalette::core_light_default(),
        ThemePalette::core_high_contrast_dark(),
        ThemePalette::core_high_contrast_light(),
    ]
    .into_iter()
    .map(|p| ThemeCatalogEntry {
        id: p.id,
        name: p.name,
        is_light: p.is_light,
        high_contrast: p.high_contrast,
        bg: p.colors.term_bg,
        fg: p.colors.term_fg,
        accent: p.colors.accent,
    })
    .collect()
}

/// Resolves a theme ID or display name into a [`ThemePalette`] using [`ThemeCatalogProvider`]
/// first and falling back to Core's 4 built-in palettes.
#[must_use]
pub fn resolve_theme_palette_by_id(
    services: &ServiceRegistry,
    id_or_name: &str,
) -> Option<ThemePalette> {
    let needle = id_or_name.trim();
    if needle.is_empty() {
        return None;
    }
    if let Some(provider) = services.get::<Arc<dyn ThemeCatalogProvider>>()
        && let Some(palette) = provider.resolve_theme(needle)
    {
        return Some(palette);
    }
    let lower = needle.to_ascii_lowercase();
    match lower.as_str() {
        "pawsh-core-default" | "core-dark" | "core dark" => Some(ThemePalette::core_default()),
        "pawsh-core-light" | "core-light" | "core light" => {
            Some(ThemePalette::core_light_default())
        }
        "pawsh-core-hc-dark" | "core-hc-dark" | "core high contrast dark" => {
            Some(ThemePalette::core_high_contrast_dark())
        }
        "pawsh-core-hc-light" | "core-hc-light" | "core high contrast light" => {
            Some(ThemePalette::core_high_contrast_light())
        }
        _ => None,
    }
}

/// Bilingual labels driving [`render_appearance_editor_section`] and [`render_appearance_preview_card`].
#[derive(Clone, Debug)]
pub struct AppearanceEditorLabels {
    pub section_title: SharedString,
    pub inherit_global: SharedString,
    pub override_count_suffix: SharedString,
    pub reset_all: SharedString,
    pub live_preview: SharedString,
    pub theme_label: SharedString,
    pub font_family_label: SharedString,
    pub font_size_label: SharedString,
    pub line_height_label: SharedString,
    pub cursor_shape_label: SharedString,
    pub cursor_blink_label: SharedString,
    pub opacity_label: SharedString,
    pub opacity_hc_note: SharedString,
    pub background_image_label: SharedString,
    pub background_image_placeholder: SharedString,
    pub background_fit_label: SharedString,
    pub background_opacity_label: SharedString,
    pub browse: SharedString,
    pub clear: SharedString,
    pub reset: SharedString,
    pub cursor_block: SharedString,
    pub cursor_bar: SharedString,
    pub cursor_underline: SharedString,
    pub blink_on: SharedString,
    pub blink_off: SharedString,
    pub fit_cover: SharedString,
    pub fit_contain: SharedString,
    pub fit_fill: SharedString,
    pub fit_tile: SharedString,
    pub fit_center: SharedString,
    pub env_tint_preview_badge: SharedString,
}

impl AppearanceEditorLabels {
    /// Returns crisp bilingual (`en` / `zh-CN`) labels for `locale`.
    #[must_use]
    pub fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                section_title: SharedString::new_static("外观覆盖"),
                inherit_global: SharedString::new_static("继承全局"),
                override_count_suffix: SharedString::new_static("项覆盖"),
                reset_all: SharedString::new_static("全部恢复为继承"),
                live_preview: SharedString::new_static("实时预览"),
                theme_label: SharedString::new_static("配色主题"),
                font_family_label: SharedString::new_static("字体家族"),
                font_size_label: SharedString::new_static("字体大小"),
                line_height_label: SharedString::new_static("行高"),
                cursor_shape_label: SharedString::new_static("光标样式"),
                cursor_blink_label: SharedString::new_static("光标闪烁"),
                opacity_label: SharedString::new_static("窗格不透明度"),
                opacity_hc_note: SharedString::new_static("高对比度主题下自动保持 100% 不透明"),
                background_image_label: SharedString::new_static("背景图片"),
                background_image_placeholder: SharedString::new_static(
                    "继承全局（如 ~/Pictures/bg.png）",
                ),
                background_fit_label: SharedString::new_static("图片填充"),
                background_opacity_label: SharedString::new_static("图片不透明度"),
                browse: SharedString::new_static("浏览…"),
                clear: SharedString::new_static("清除"),
                reset: SharedString::new_static("继承"),
                cursor_block: SharedString::new_static("方块"),
                cursor_bar: SharedString::new_static("竖线"),
                cursor_underline: SharedString::new_static("下划线"),
                blink_on: SharedString::new_static("开启"),
                blink_off: SharedString::new_static("关闭"),
                fit_cover: SharedString::new_static("覆盖"),
                fit_contain: SharedString::new_static("包含"),
                fit_fill: SharedString::new_static("拉伸"),
                fit_tile: SharedString::new_static("平铺"),
                fit_center: SharedString::new_static("居中"),
                env_tint_preview_badge: SharedString::new_static("环境着色"),
            },
            _ => Self {
                section_title: SharedString::new_static("Appearance Overrides"),
                inherit_global: SharedString::new_static("Inherit Global"),
                override_count_suffix: SharedString::new_static("overrides"),
                reset_all: SharedString::new_static("Reset to Inherit"),
                live_preview: SharedString::new_static("Live Preview"),
                theme_label: SharedString::new_static("Theme"),
                font_family_label: SharedString::new_static("Font Family"),
                font_size_label: SharedString::new_static("Font Size"),
                line_height_label: SharedString::new_static("Line Height"),
                cursor_shape_label: SharedString::new_static("Cursor Shape"),
                cursor_blink_label: SharedString::new_static("Cursor Blink"),
                opacity_label: SharedString::new_static("Pane Opacity"),
                opacity_hc_note: SharedString::new_static(
                    "Locked to 100% under High Contrast themes",
                ),
                background_image_label: SharedString::new_static("Background Image"),
                background_image_placeholder: SharedString::new_static(
                    "Inherit global (e.g. ~/Pictures/bg.png)",
                ),
                background_fit_label: SharedString::new_static("Image Fit"),
                background_opacity_label: SharedString::new_static("Image Opacity"),
                browse: SharedString::new_static("Browse…"),
                clear: SharedString::new_static("Clear"),
                reset: SharedString::new_static("Inherit"),
                cursor_block: SharedString::new_static("Block"),
                cursor_bar: SharedString::new_static("Bar"),
                cursor_underline: SharedString::new_static("Underline"),
                blink_on: SharedString::new_static("On"),
                blink_off: SharedString::new_static("Off"),
                fit_cover: SharedString::new_static("Cover"),
                fit_contain: SharedString::new_static("Contain"),
                fit_fill: SharedString::new_static("Fill"),
                fit_tile: SharedString::new_static("Tile"),
                fit_center: SharedString::new_static("Center"),
                env_tint_preview_badge: SharedString::new_static("Env Tint"),
            },
        }
    }
}

/// Inputs required to render [`render_appearance_editor_section`] and [`render_appearance_preview_card`].
pub struct AppearanceEditorProps<'a> {
    pub id_prefix: &'static str,
    pub draft: &'a AppearanceEditorDraft,
    pub focused_field: Option<AppearanceDraftField>,
    pub global_theme: &'a ResolvedTheme,
    pub global_terminal: &'a TerminalSettings,
    pub services: &'a ServiceRegistry,
    pub env_style: Option<&'a EnvironmentVisualStyle>,
    pub sample_title: &'a str,
    pub locale: Locale,
    pub motion: MotionPolicy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_editor_draft_roundtrip_step_and_reset() {
        let global = TerminalSettings::default();
        let initial = AppearanceOverrides {
            theme: Some("tokyo-night".to_string()),
            font_family: Some("Fira Code".to_string()),
            font_size: Some(15.0),
            line_height: Some(1.35),
            cursor_shape: Some(CursorShape::Beam),
            cursor_blink: Some(false),
            opacity: Some(0.85),
            background_image: Some("~/bg.png".to_string()),
            background_image_opacity: Some(0.40),
            background_image_fit: Some(BackgroundImageFit::Contain),
        };
        let mut draft = AppearanceEditorDraft::from_overrides(Some(&initial), true);
        assert_eq!(draft.override_count(), 8);
        assert_eq!(draft.to_overrides(), Some(initial));

        // Step font size & line height cleanly
        assert!(!draft.apply_action(&AppearanceEditorAction::StepFontSize(0.5), &global));
        assert_eq!(draft.font_size_tenths, Some(155));
        assert!(!draft.apply_action(&AppearanceEditorAction::StepLineHeight(-0.05), &global));
        assert_eq!(draft.line_height_hundredths, Some(130));

        // Browse returns true so host launches native file picker
        assert!(draft.apply_action(&AppearanceEditorAction::BrowseBackgroundImage, &global));

        // Reset clears all overrides back to Inherit while keeping expanded state
        draft.apply_action(&AppearanceEditorAction::ResetAll, &global);
        assert!(draft.expanded);
        assert_eq!(draft.override_count(), 0);
        assert_eq!(draft.to_overrides(), None);
    }

    #[test]
    fn fallback_theme_catalog_works_without_themes_plugin() {
        let empty_services = ServiceRegistry::new();
        let entries = resolve_theme_catalog_entries(&empty_services);
        assert_eq!(entries.len(), 4);
        assert!(
            resolve_theme_palette_by_id(&empty_services, "pawsh-core-hc-dark")
                .is_some_and(|p| p.high_contrast)
        );
    }

    #[gpui_kit::test]
    fn appearance_editor_virtualized_theme_picker_renders_large_catalog(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext, Context, IntoElement, ParentElement, Render, Styled, div, px, size,
        };
        use pawsh_core::{RgbColor, SurfaceStyle};

        struct MockManyThemes;
        impl ThemeCatalogProvider for MockManyThemes {
            fn list_themes(&self) -> Vec<ThemeCatalogEntry> {
                (0usize..60)
                    .map(|idx| ThemeCatalogEntry {
                        id: format!("mock-theme-{idx}"),
                        name: format!("Mock Theme {idx}"),
                        is_light: idx.is_multiple_of(3),
                        high_contrast: false,
                        bg: RgbColor::new(20, 24, 32),
                        fg: RgbColor::new(220, 224, 232),
                        accent: RgbColor::new(96, 165, 250),
                    })
                    .collect()
            }

            fn resolve_theme(&self, _id_or_name: &str) -> Option<ThemePalette> {
                Some(ThemePalette::core_default())
            }
        }

        struct EditorHarness {
            draft: AppearanceEditorDraft,
            theme: ResolvedTheme,
            terminal: TerminalSettings,
            services: ServiceRegistry,
            locale: Locale,
        }

        impl Render for EditorHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let props = AppearanceEditorProps {
                    id_prefix: "test-appearance",
                    draft: &self.draft,
                    focused_field: None,
                    global_theme: &self.theme,
                    global_terminal: &self.terminal,
                    services: &self.services,
                    env_style: None,
                    sample_title: "Local Shell",
                    locale: self.locale,
                    motion: MotionPolicy::instant(),
                };
                let cb: AppearanceEditorCallback = Rc::new(|_, _, _| {});
                div()
                    .w(px(560.0))
                    .h(px(620.0))
                    .p(px(12.0))
                    .child(render_appearance_editor_section(&props, &cb))
            }
        }

        let services = ServiceRegistry::new();
        let provider: Arc<dyn ThemeCatalogProvider> = Arc::new(MockManyThemes);
        services.register_core::<Arc<dyn ThemeCatalogProvider>>(Arc::new(provider));
        assert_eq!(resolve_theme_catalog_entries(&services).len(), 60);

        let draft = AppearanceEditorDraft::from_overrides(
            Some(&AppearanceOverrides {
                theme: Some("mock-theme-12".to_string()),
                ..AppearanceOverrides::default()
            }),
            true,
        );
        let theme =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());
        let win = cx.open_window(size(px(600.0), px(640.0)), move |_, _| EditorHarness {
            draft,
            theme,
            terminal: TerminalSettings::default(),
            services,
            locale: Locale::En,
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();

        win.update(cx, |h, _, cx| {
            h.locale = Locale::ZhCn;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
}
