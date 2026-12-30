//! `Acrylic` settings tab: segmented backdrop selector (`Acrylic`, `Transparent`, `Opaque`),
//! continuous 6px opacity sliders with circular thumbs, terminal padding controls,
//! focus glow / unfocused pane dimming switches, custom background wallpaper configuration,
//! and visual shader preset studio with live preview cards.

use crate::ACTIONS;
use crate::i18n::WindowEffectsKey;
use crate::state::{
    BackgroundFitMode, MAX_BACKGROUND_OPACITY, MAX_SHADER_INTENSITY, MIN_BACKGROUND_OPACITY,
    MIN_SHADER_INTENSITY, VisualShaderPreset, WindowEffectsConfig, WindowEffectsMessage,
};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::{BackdropMode, CoreKey, I18nSnapshot, RgbColor, SurfaceStyle};
use pawsh_plugin_api::{SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, ButtonVariant, Card, Chip, Divider, GroupRowPosition, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, SettingsGroup, Slider, SwatchPill, TextEditState, TextInput,
    ToggleRow,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, ICON_SM, IconName, MotionPolicy, ResolvedTheme,
    SliderPickHandler, Tone, WorkspaceRenderView, browse_file_input_row, render_icon, rgb_to_hsla,
};
use std::path::PathBuf;
use std::rc::Rc;

/// Stable sub-section slugs for Preferences -> Acrylic in Sub-Menu mode.
pub const SUB_BACKDROP: &str = "backdrop";
pub const SUB_PANES: &str = "panes";
pub const SUB_WALLPAPER: &str = "wallpaper";
pub const SUB_SHADERS: &str = "shaders";

/// Text input focus and edit buffers passed from `WindowEffectsUiPlugin` into the Acrylic tab.
pub struct AcrylicTabInputs<'a> {
    pub path: &'a TextEditState,
    pub path_focused: bool,
    pub tint: &'a TextEditState,
    pub tint_focused: bool,
    pub tint_invalid: bool,
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: WindowEffectsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Maps a [`BackdropMode`] to its 0-based segment index (`0 = Acrylic`, `1 = Transparent`, `2 = Opaque`).
#[inline]
pub(crate) const fn backdrop_mode_index(mode: BackdropMode) -> usize {
    match mode {
        BackdropMode::Acrylic => 0,
        BackdropMode::Transparent => 1,
        BackdropMode::Opaque => 2,
    }
}

/// Renders the `Acrylic` Preferences tab with ephemeral text buffers derived from `config`.
pub fn render_acrylic_tab(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let path_edit = TextEditState::new(
        config
            .background_image_path
            .as_ref()
            .map_or_default(|p| p.to_string_lossy().into_owned()),
    );
    let tint_edit = TextEditState::new(config.background_tint.clone().unwrap_or_default());
    let inputs = AcrylicTabInputs {
        path: &path_edit,
        path_focused: false,
        tint: &tint_edit,
        tint_focused: false,
        tint_invalid: false,
    };
    render_acrylic_tab_with_inputs(config, &inputs, view, sink)
}

fn backdrop_mode_key(mode: BackdropMode) -> WindowEffectsKey {
    match mode {
        BackdropMode::Acrylic => WindowEffectsKey::ModeAcrylic,
        BackdropMode::Transparent => WindowEffectsKey::ModeTransparent,
        BackdropMode::Opaque => WindowEffectsKey::ModeOpaque,
    }
}

fn wallpaper_status_spec(
    config: &WindowEffectsConfig,
    i18n: &I18nSnapshot,
) -> (SharedString, Tone, SettingsBadgeTone) {
    let desc = config.background_descriptor(true);
    if desc.path.is_none() {
        (
            i18n.msg_shared(WindowEffectsKey::WallpaperStatusNone),
            Tone::Neutral,
            SettingsBadgeTone::Neutral,
        )
    } else if desc.file_exists {
        (
            i18n.msg_shared(WindowEffectsKey::WallpaperStatusReady),
            Tone::Success,
            SettingsBadgeTone::Success,
        )
    } else {
        (
            i18n.msg_shared(WindowEffectsKey::WallpaperStatusMissing),
            Tone::Warning,
            SettingsBadgeTone::Warning,
        )
    }
}

/// Builds the 4 macOS-style sub-menu descriptors for Preferences -> Acrylic.
pub fn build_settings_sub_sections(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let i18n = view.i18n.as_ref();
    let win_pct = round_nonneg_u32(config.window_opacity * 100.0);
    let backdrop_badge = if config.backdrop_mode == BackdropMode::Opaque {
        i18n.msg_shared(WindowEffectsKey::ModeOpaque).to_string()
    } else {
        format!(
            "{} · {}%",
            i18n.msg_shared(backdrop_mode_key(config.backdrop_mode)),
            win_pct
        )
    };
    let backdrop_tone = if config.backdrop_mode == BackdropMode::Opaque {
        SettingsBadgeTone::Neutral
    } else {
        SettingsBadgeTone::Accent
    };

    let pad_px = round_nonneg_u32(config.terminal_padding);
    let panes_badge = view
        .fmt(WindowEffectsKey::overview_padding_badge(pad_px))
        .to_string();

    let (wp_label, _, wp_badge_tone) = wallpaper_status_spec(config, i18n);

    let shader_label = i18n
        .msg_shared(config.shader_preset.message_key())
        .to_string();
    let shader_tone = if config.shader_preset.is_active() {
        SettingsBadgeTone::Accent
    } else {
        SettingsBadgeTone::Neutral
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_BACKDROP,
            WindowEffectsKey::SubBackdropTitle.key(),
            WindowEffectsKey::SubBackdropDesc.key(),
        )
        .with_icon_path(IconName::Blend.asset_path())
        .with_badge(backdrop_badge, backdrop_tone)
        .with_keywords([
            WindowEffectsKey::SectionBackdrop.key(),
            WindowEffectsKey::SectionWindowOpacity.key(),
            WindowEffectsKey::SectionChromeOpacity.key(),
            WindowEffectsKey::SectionBlurRadius.key(),
            "acrylic",
            "vibrancy",
            "mica",
            "opacity",
            "blur",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_PANES,
            WindowEffectsKey::SubPanesTitle.key(),
            WindowEffectsKey::SubPanesDesc.key(),
        )
        .with_icon_path(IconName::LayoutGrid.asset_path())
        .with_badge(panes_badge, SettingsBadgeTone::Neutral)
        .with_keywords([
            WindowEffectsKey::SectionTerminalPadding.key(),
            WindowEffectsKey::SectionPaneEffects.key(),
            WindowEffectsKey::ToggleFocusGlowTitle.key(),
            WindowEffectsKey::ToggleDimUnfocusedTitle.key(),
            "padding",
            "glow",
            "dim",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_WALLPAPER,
            WindowEffectsKey::SubWallpaperTitle.key(),
            WindowEffectsKey::SubWallpaperDesc.key(),
        )
        .with_icon_path(IconName::Image.asset_path())
        .with_badge(wp_label, wp_badge_tone)
        .with_keywords([
            WindowEffectsKey::SectionWallpaper.key(),
            "wallpaper",
            "background image",
            "tint",
            "png",
            "webp",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_SHADERS,
            WindowEffectsKey::SubShadersTitle.key(),
            WindowEffectsKey::SubShadersDesc.key(),
        )
        .with_icon_path(IconName::Sparkles.asset_path())
        .with_badge(shader_label, shader_tone)
        .with_keywords([
            WindowEffectsKey::SectionShaders.key(),
            "crt",
            "scanline",
            "bloom",
            "cursor trail",
            "shader",
        ]),
    ]
}

/// Renders the compact Level-1 status overview card above Acrylic's sub-menu rows.
pub fn render_settings_overview_header(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();

    let win_pct = round_nonneg_u32(config.window_opacity * 100.0);
    let chrome_pct = round_nonneg_u32(config.chrome_opacity * 100.0);
    let blur_px = round_nonneg_u32(config.blur_radius);
    let (wp_label, wp_tone, _) = wallpaper_status_spec(config, i18n);
    let shader_label = i18n.msg_shared(config.shader_preset.message_key());

    let top_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(render_icon(IconName::Blend, ICON_SM, ct.accent))
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(i18n.msg_shared(backdrop_mode_key(config.backdrop_mode))),
        )
        .child(
            Badge::new(
                view.fmt(WindowEffectsKey::overview_opacity_badge(
                    win_pct, chrome_pct,
                )),
                ct,
            )
            .tone(if config.backdrop_mode == BackdropMode::Opaque {
                Tone::Neutral
            } else {
                Tone::Accent
            })
            .monospace(true)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(view.fmt(WindowEffectsKey::overview_blur_badge(blur_px)), ct)
                .tone(if config.backdrop_mode == BackdropMode::Acrylic {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .monospace(true)
                .size(ControlSize::Xs),
        );

    let badges_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(
                view.fmt(WindowEffectsKey::overview_wallpaper_badge(
                    wp_label.as_ref(),
                )),
                ct,
            )
            .tone(wp_tone)
            .icon(IconName::Image)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(WindowEffectsKey::overview_shader_badge(
                    shader_label.as_ref(),
                )),
                ct,
            )
            .tone(if config.shader_preset.is_active() {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .icon(IconName::Sparkles)
            .size(ControlSize::Xs),
        );

    Card::new(ct)
        .gap(m.card_pad.min(8.0))
        .motion(motion)
        .child(top_row)
        .child(badges_row)
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AcrylicSectionFilter {
    All,
    Backdrop,
    Panes,
    Wallpaper,
    Shaders,
}

/// Renders a drilled-in macOS-style sub-section of Preferences -> Acrylic.
pub fn render_acrylic_sub_section(
    sub_section_id: &str,
    config: &WindowEffectsConfig,
    inputs: &AcrylicTabInputs<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let filter = match sub_section_id {
        SUB_BACKDROP => AcrylicSectionFilter::Backdrop,
        SUB_PANES => AcrylicSectionFilter::Panes,
        SUB_WALLPAPER => AcrylicSectionFilter::Wallpaper,
        SUB_SHADERS => AcrylicSectionFilter::Shaders,
        _ => return None,
    };
    Some(render_acrylic_sections(filter, config, inputs, view, sink))
}

/// Renders the `Acrylic` Preferences tab contributed by `pawsh.window_effects`.
pub fn render_acrylic_tab_with_inputs(
    config: &WindowEffectsConfig,
    inputs: &AcrylicTabInputs<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_acrylic_sections(AcrylicSectionFilter::All, config, inputs, view, sink)
}

fn render_acrylic_sections(
    filter: AcrylicSectionFilter,
    config: &WindowEffectsConfig,
    inputs: &AcrylicTabInputs<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let is_opaque = config.backdrop_mode == BackdropMode::Opaque;

    // 1. Clean 3-way animated segmented backdrop control
    let mode_segmented = SegmentedControl::new(
        "backdrop-mode-segmented",
        vec![
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::ModeAcrylic)).on_select(
                dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBackdropMode(BackdropMode::Acrylic),
                ),
            ),
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::ModeTransparent)).on_select(
                dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBackdropMode(BackdropMode::Transparent),
                ),
            ),
            SegmentedItem::new(i18n.msg_shared(WindowEffectsKey::ModeOpaque)).on_select(
                dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBackdropMode(BackdropMode::Opaque),
                ),
            ),
        ],
        backdrop_mode_index(config.backdrop_mode),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion);

    // 2. Window opacity slider (0.45..=1.00)
    let window_opacity_section = render_opacity_control(
        "win-opacity",
        i18n.msg_shared(WindowEffectsKey::SectionWindowOpacity),
        config.window_opacity,
        SurfaceStyle::MIN_WINDOW_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.palette.default_window_opacity),
        is_opaque,
        false,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetWindowOpacity,
        sink,
    );

    // 3. Chrome surface opacity slider (0.40..=1.00)
    let chrome_opacity_section = render_opacity_control(
        "chrome-opacity",
        i18n.msg_shared(WindowEffectsKey::SectionChromeOpacity),
        config.chrome_opacity,
        SurfaceStyle::MIN_CHROME_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.palette.default_chrome_opacity),
        is_opaque,
        false,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetChromeOpacity,
        sink,
    );

    let is_acrylic = config.backdrop_mode == BackdropMode::Acrylic;
    let blur_radius_section =
        render_blur_radius_control(config.blur_radius, !is_acrylic, i18n, theme, motion, sink);

    // 4. Terminal inner padding (0..=32 px continuous slider + step buttons + presets)
    let padding_section =
        render_terminal_padding_control(config.terminal_padding, i18n, theme, motion, sink);

    // 5. Surface effect toggles inside a clean SettingsGroup with SectionHeader
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.msg_shared(WindowEffectsKey::SectionPaneEffects),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "toggle-focus-glow",
                        i18n.msg_shared(WindowEffectsKey::ToggleFocusGlowTitle),
                        config.focus_glow,
                        ct,
                    )
                    .group_position(GroupRowPosition::from_index(0, 2))
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        WindowEffectsMessage::SetFocusGlow(!config.focus_glow),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "toggle-dim-unfocused",
                        i18n.msg_shared(WindowEffectsKey::ToggleDimUnfocusedTitle),
                        config.dim_unfocused_panes,
                        ct,
                    )
                    .group_position(GroupRowPosition::from_index(1, 2))
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        WindowEffectsMessage::SetDimUnfocusedPanes(!config.dim_unfocused_panes),
                    )),
                ),
        );

    let backdrop_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.msg_shared(WindowEffectsKey::SectionBackdrop),
            ct,
        ))
        .child(mode_segmented);

    match filter {
        AcrylicSectionFilter::All => {
            let wallpaper_section =
                render_wallpaper_section(config, inputs, i18n, theme, motion, sink);
            let shader_section = render_shader_section(config, i18n, theme, motion, sink);
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(backdrop_section)
                .child(Divider::horizontal(ct))
                .child(window_opacity_section)
                .child(chrome_opacity_section)
                .child(Divider::horizontal(ct))
                .child(blur_radius_section)
                .child(Divider::horizontal(ct))
                .child(padding_section)
                .child(Divider::horizontal(ct))
                .child(toggles)
                .child(Divider::horizontal(ct))
                .child(wallpaper_section)
                .child(Divider::horizontal(ct))
                .child(shader_section)
                .into_any_element()
        }
        AcrylicSectionFilter::Backdrop => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(backdrop_section)
            .child(Divider::horizontal(ct))
            .child(window_opacity_section)
            .child(chrome_opacity_section)
            .child(Divider::horizontal(ct))
            .child(blur_radius_section)
            .into_any_element(),
        AcrylicSectionFilter::Panes => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(padding_section)
            .child(Divider::horizontal(ct))
            .child(toggles)
            .into_any_element(),
        AcrylicSectionFilter::Wallpaper => {
            render_wallpaper_section(config, inputs, i18n, theme, motion, sink)
        }
        AcrylicSectionFilter::Shaders => render_shader_section(config, i18n, theme, motion, sink),
    }
}

fn render_wallpaper_section(
    config: &WindowEffectsConfig,
    inputs: &AcrylicTabInputs<'_>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    const TINT_PRESETS: [(&str, u32); 5] = [
        ("#0B0E14", 0x0B0E14),
        ("#1A1B26", 0x1A1B26),
        ("#0F172A", 0x0F172A),
        ("#1F1612", 0x1F1612),
        ("#F8FAFC", 0xF8FAFC),
    ];

    let ct = &theme.components;
    let desc = config.background_descriptor(true);
    let has_path = desc.path.is_some();

    let status_badge = if !has_path {
        Badge::new(i18n.msg_shared(WindowEffectsKey::WallpaperStatusNone), ct)
            .tone(Tone::Neutral)
            .size(ControlSize::Xs)
    } else if desc.file_exists {
        Badge::new(i18n.msg_shared(WindowEffectsKey::WallpaperStatusReady), ct)
            .tone(Tone::Success)
            .icon(IconName::Check)
            .size(ControlSize::Xs)
    } else {
        Badge::new(
            i18n.msg_shared(WindowEffectsKey::WallpaperStatusMissing),
            ct,
        )
        .tone(Tone::Warning)
        .icon(IconName::AlertCircle)
        .size(ControlSize::Xs)
    };

    let path_sel_sink = Rc::clone(sink);
    let path_input = TextInput::from_state("wallpaper-path-input", inputs.path, ct)
        .placeholder(i18n.msg_shared(WindowEffectsKey::WallpaperPathPlaceholder))
        .focused(inputs.path_focused)
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(
            sink,
            WindowEffectsMessage::FocusWallpaperPath(true),
        ))
        .on_clear(dispatch_msg(sink, WindowEffectsMessage::ClearWallpaperPath))
        .on_selection_change(move |anchor, cursor, window, cx| {
            path_sel_sink(
                ACTIONS.message(WindowEffectsMessage::SetWallpaperPathSelection { anchor, cursor }),
                window,
                cx,
            );
        });

    let path_browse_sink = Rc::clone(sink);
    let path_row = browse_file_input_row(
        "wallpaper-path",
        path_input,
        None,
        i18n,
        ct,
        move |chosen, window, cx| {
            path_browse_sink(
                ACTIONS.message(WindowEffectsMessage::SetBackgroundImagePath(Some(
                    PathBuf::from(chosen),
                ))),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let fit_items: Vec<SegmentedItem> = BackgroundFitMode::ALL
        .iter()
        .map(|&mode| {
            SegmentedItem::new(i18n.msg_shared(mode.message_key())).on_select(dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackgroundFit(mode),
            ))
        })
        .collect();
    let fit_segmented = SegmentedControl::new(
        "wallpaper-fit-segmented",
        fit_items,
        config.background_fit.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let bg_opacity = render_opacity_control(
        "wallpaper-opacity",
        i18n.msg_shared(WindowEffectsKey::WallpaperOpacityTitle),
        config.background_opacity,
        MIN_BACKGROUND_OPACITY,
        MAX_BACKGROUND_OPACITY,
        &[0.15, 0.35, 0.50, 0.75, 1.00],
        Some(crate::state::DEFAULT_BACKGROUND_OPACITY),
        !has_path,
        true,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetBackgroundOpacity,
        sink,
    );

    let bg_blur =
        render_wallpaper_blur_control(config.background_blur, !has_path, i18n, theme, motion, sink);

    // Color tint input + swatches
    let tint_sel_sink = Rc::clone(sink);
    let tint_input = TextInput::from_state("wallpaper-tint-input", inputs.tint, ct)
        .placeholder(i18n.msg_shared(WindowEffectsKey::WallpaperTintPlaceholder))
        .focused(inputs.tint_focused)
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(
            sink,
            WindowEffectsMessage::FocusWallpaperTint(true),
        ))
        .on_clear(dispatch_msg(sink, WindowEffectsMessage::ClearWallpaperTint))
        .on_selection_change(move |anchor, cursor, window, cx| {
            tint_sel_sink(
                ACTIONS.message(WindowEffectsMessage::SetWallpaperTintSelection { anchor, cursor }),
                window,
                cx,
            );
        });

    let mut tint_swatches = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .child(
            Chip::new(
                "wallpaper-tint-none",
                i18n.msg_shared(CoreKey::CommonNone),
                ct,
            )
            .active(config.background_tint.is_none())
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackgroundTint(None),
            )),
        );
    for (idx, &(hex, u32_val)) in TINT_PRESETS.iter().enumerate() {
        let active = config
            .background_tint
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(hex));
        tint_swatches = tint_swatches.child(
            SwatchPill::new(
                format!("wallpaper-tint-sw-{idx}"),
                rgb_to_hsla(RgbColor::from_u32(u32_val), 1.0),
                active,
                ct,
            )
            .label(hex)
            .check_icon(IconName::Check)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackgroundTint(Some(hex.to_string())),
            )),
        );
    }

    let tint_opacity = render_opacity_control(
        "wallpaper-tint-opacity",
        i18n.msg_shared(WindowEffectsKey::WallpaperTintOpacityTitle),
        config.background_tint_opacity,
        MIN_BACKGROUND_OPACITY,
        MAX_BACKGROUND_OPACITY,
        &[0.10, 0.25, 0.45, 0.65, 0.85],
        Some(crate::state::DEFAULT_BACKGROUND_TINT_OPACITY),
        config.background_tint.is_none(),
        true,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetBackgroundTintOpacity,
        sink,
    );

    let mut tint_header = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(i18n.msg_shared(WindowEffectsKey::WallpaperTintTitle)),
        );
    if inputs.tint_invalid {
        tint_header = tint_header.child(
            Badge::new(i18n.msg_shared(WindowEffectsKey::WallpaperTintInvalid), ct)
                .tone(Tone::Danger)
                .size(ControlSize::Xs),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SectionHeader::new(i18n.msg_shared(WindowEffectsKey::SectionWallpaper), ct)
                .icon(IconName::Image)
                .trailing_element(status_badge),
        )
        .child(
            Card::new(ct)
                .padding(10.0)
                .gap(10.0)
                .motion(motion)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(i18n.msg_shared(WindowEffectsKey::WallpaperPathTitle)),
                        )
                        .child(path_row),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(i18n.msg_shared(WindowEffectsKey::WallpaperFitTitle)),
                        )
                        .child(fit_segmented),
                )
                .child(Divider::horizontal(ct))
                .child(bg_opacity)
                .child(bg_blur)
                .child(Divider::horizontal(ct))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(tint_header)
                        .child(tint_input)
                        .child(tint_swatches),
                )
                .child(tint_opacity),
        )
        .into_any_element()
}

/// Rounds a finite non-negative UI display metric (percentage or pixel radius) to `u32`.
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "UI percentages and pixel radii are small finite non-negative numbers"
)]
fn round_nonneg_u32(v: f32) -> u32 {
    v.max(0.0).round() as u32
}

fn render_wallpaper_blur_control(
    value: f32,
    disabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    const MIN_BLUR: f32 = 0.0;
    const MAX_BLUR: f32 = 48.0;
    const PRESETS: [f32; 5] = [0.0, 8.0, 16.0, 24.0, 36.0];

    let ct = &theme.components;
    let clamped = value.clamp(MIN_BLUR, MAX_BLUR);
    let rounded = clamped.round();
    let normalized = (clamped / MAX_BLUR).clamp(0.0, 1.0);
    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let v = (t.clamp(0.0, 1.0) * MAX_BLUR).round();
        sink_slider(
            ACTIONS.message(WindowEffectsMessage::SetBackgroundBlur(v)),
            window,
            cx,
        );
    });
    let slider = Slider::new("wallpaper-blur-slider", normalized, ct, on_pick)
        .disabled(disabled)
        .motion(motion);

    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for p in PRESETS {
        let active = !disabled && (rounded - p).abs() < 0.5;
        let p_px = round_nonneg_u32(p);
        chip_row = chip_row.child(
            Chip::new(
                format!("wallpaper-blur-preset-{p_px}"),
                format!("{p_px} px"),
                ct,
            )
            .active(active)
            .disabled(disabled)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackgroundBlur(p),
            )),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(WindowEffectsKey::WallpaperBlurTitle), ct)
                .trailing_element(
                    Badge::new(format!("{rounded:.0} px"), ct)
                        .size(ControlSize::Sm)
                        .monospace(true)
                        .tone(if disabled {
                            Tone::Neutral
                        } else {
                            Tone::Accent
                        }),
                ),
        )
        .child(slider)
        .child(chip_row)
        .into_any_element()
}

fn render_shader_section(
    config: &WindowEffectsConfig,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let preset_disabled = !config.shader_preset.is_active();

    let preset_items: Vec<SegmentedItem> = VisualShaderPreset::ALL
        .iter()
        .map(|&preset| {
            SegmentedItem::new(i18n.msg_shared(preset.message_key())).on_select(dispatch_msg(
                sink,
                WindowEffectsMessage::SetShaderPreset(preset),
            ))
        })
        .collect();
    let preset_segmented = SegmentedControl::new(
        "shader-preset-segmented",
        preset_items,
        config.shader_preset.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion);

    let intensity_control = render_opacity_control(
        "shader-intensity",
        i18n.msg_shared(WindowEffectsKey::ShaderIntensityTitle),
        config.shader_intensity,
        MIN_SHADER_INTENSITY,
        MAX_SHADER_INTENSITY,
        &[0.20, 0.35, 0.50, 0.75, 1.00],
        Some(crate::state::DEFAULT_SHADER_INTENSITY),
        preset_disabled,
        true,
        i18n,
        theme,
        motion,
        WindowEffectsMessage::SetShaderIntensity,
        sink,
    );

    let card = Card::new(ct)
        .padding(10.0)
        .gap(10.0)
        .motion(motion)
        .child(preset_segmented)
        .child(intensity_control);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SectionHeader::new(i18n.msg_shared(WindowEffectsKey::SectionShaders), ct)
                .icon(IconName::Blend),
        )
        .child(card)
        .into_any_element()
}

/// Interactive terminal inner padding slider (`0..=32 px`, step `2 px`) + step buttons + preset chips.
fn render_terminal_padding_control(
    value: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    const PRESETS: [f32; 6] = [0.0, 8.0, 12.0, 16.0, 20.0, 24.0];

    let ct = &theme.components;
    let min_pad = SurfaceStyle::MIN_TERMINAL_PADDING;
    let max_pad = SurfaceStyle::MAX_TERMINAL_PADDING;
    let default_pad = SurfaceStyle::acrylic_default().terminal_padding;
    let clamped = value.clamp(min_pad, max_pad);
    let rounded = (clamped / 2.0).round() * 2.0;
    let normalized = ((clamped - min_pad) / (max_pad - min_pad)).clamp(0.0, 1.0);

    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let raw = min_pad + t.clamp(0.0, 1.0) * (max_pad - min_pad);
        let snapped = ((raw / 2.0).round() * 2.0).clamp(min_pad, max_pad);
        sink_slider(
            ACTIONS.message(WindowEffectsMessage::SetTerminalPadding(snapped)),
            window,
            cx,
        );
    });
    let slider = Slider::new("term-pad-slider", normalized, ct, on_pick).motion(motion);

    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
    if (clamped - default_pad).abs() > 0.5 {
        header_right = header_right.child(
            IconButton::new("term-pad-reset-default", IconName::RotateCcw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipResetDefault))
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetTerminalPadding(default_pad),
                )),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(ui_rem(46.0))
            .flex_shrink_0()
            .flex()
            .justify_end()
            .child(
                Badge::new(format!("{clamped:.0} px"), ct)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .tone(Tone::Accent),
            ),
    );

    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for pad in PRESETS {
        let active = (clamped - pad).abs() < 0.5;
        let pad_px = round_nonneg_u32(pad);
        chip_row = chip_row.child(
            Chip::new(format!("term-pad-{pad_px}"), format!("{pad_px} px"), ct)
                .active(active)
                .bordered(true)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetTerminalPadding(pad),
                )),
        );
    }

    let dec_val = (rounded - 2.0).max(min_pad);
    let inc_val = (rounded + 2.0).min(max_pad);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(
                i18n.msg_shared(WindowEffectsKey::SectionTerminalPadding),
                ct,
            )
            .trailing_element(header_right),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    IconButton::new("term-pad-dec", IconName::Minus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(clamped <= min_pad + 0.1)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipDecrease))
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetTerminalPadding(dec_val),
                        )),
                )
                .child(slider)
                .child(
                    IconButton::new("term-pad-inc", IconName::Plus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(clamped >= max_pad - 0.1)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipIncrease))
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetTerminalPadding(inc_val),
                        )),
                ),
        )
        .child(chip_row)
        .into_any_element()
}

/// Interactive in-app acrylic blur radius slider + step buttons + preset chips (`8..=48 px`).
fn render_blur_radius_control(
    value: f32,
    disabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    const MIN_BLUR: f32 = 4.0;
    const MAX_BLUR: f32 = 48.0;
    const PRESETS: [f32; 5] = [8.0, 16.0, 24.0, 36.0, 48.0];

    let ct = &theme.components;
    let clamped = value.clamp(MIN_BLUR, MAX_BLUR);
    let rounded = clamped.round();
    let normalized = ((clamped - MIN_BLUR) / (MAX_BLUR - MIN_BLUR)).clamp(0.0, 1.0);
    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let v = (MIN_BLUR + t * (MAX_BLUR - MIN_BLUR)).round();
        sink_slider(
            ACTIONS.message(WindowEffectsMessage::SetBlurRadius(v)),
            window,
            cx,
        );
    });
    let slider = Slider::new("blur-radius", normalized, ct, on_pick)
        .disabled(disabled)
        .motion(motion);

    let default_blur = SurfaceStyle::acrylic_default().blur_radius;
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(ui_rem(6.0));
    if !disabled && (rounded - default_blur).abs() > 0.5 {
        header_right = header_right.child(
            IconButton::new("blur-radius-reset-default", IconName::RotateCcw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipResetDefault))
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBlurRadius(default_blur),
                )),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(ui_rem(46.0))
            .flex_shrink_0()
            .flex()
            .justify_end()
            .child(
                Badge::new(format!("{rounded:.0} px"), ct)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .tone(if disabled {
                        Tone::Neutral
                    } else {
                        Tone::Accent
                    }),
            ),
    );

    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for p in PRESETS {
        let active = !disabled && (rounded - p).abs() < 0.5;
        let p_px = round_nonneg_u32(p);
        chip_row = chip_row.child(
            Chip::new(
                format!("blur-radius-preset-{p_px}"),
                format!("{p_px} px"),
                ct,
            )
            .active(active)
            .disabled(disabled)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch_msg(sink, WindowEffectsMessage::SetBlurRadius(p))),
        );
    }

    let dec_val = (rounded - 2.0).max(MIN_BLUR);
    let inc_val = (rounded + 2.0).min(MAX_BLUR);
    let col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(WindowEffectsKey::SectionBlurRadius), ct)
                .trailing_element(header_right),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    IconButton::new("blur-radius-dec", IconName::Minus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || rounded <= MIN_BLUR + 0.1)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipDecrease))
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetBlurRadius(dec_val),
                        )),
                )
                .child(slider)
                .child(
                    IconButton::new("blur-radius-inc", IconName::Plus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || rounded >= MAX_BLUR - 0.1)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipIncrease))
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetBlurRadius(inc_val),
                        )),
                ),
        )
        .child(chip_row);

    col.into_any_element()
}

/// Sleek continuous 6px opacity slider + step buttons + preset chips + theme-default reset.
#[allow(
    clippy::too_many_arguments,
    reason = "shared opacity control binds ID, title, bounds, presets, theme default, display flags, theme, motion, and message factory"
)]
pub fn render_opacity_control(
    id_prefix: &'static str,
    title: impl Into<SharedString>,
    value: f32,
    min_val: f32,
    max_val: f32,
    presets: &[f32],
    theme_default: Option<f32>,
    disabled: bool,
    compact_chips: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    make_msg: impl Fn(f32) -> WindowEffectsMessage + Copy + 'static,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let clamped = value.clamp(min_val, max_val);
    let pct = round_nonneg_u32(clamped * 100.0);
    let normalized = ((clamped - min_val) / (max_val - min_val)).clamp(0.0, 1.0);

    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let v = ((min_val + t * (max_val - min_val)) * 100.0).round() / 100.0;
        sink_slider(ACTIONS.message(make_msg(v)), window, cx);
    });
    let slider = Slider::new(id_prefix, normalized, ct, on_pick)
        .disabled(disabled)
        .motion(motion);

    // Header right: optional theme-default reset button + fixed-width monospace % Badge
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(ui_rem(6.0));
    if let Some(def_val) = theme_default
        && !disabled
        && (clamped - def_val).abs() > 0.005
    {
        header_right = header_right.child(
            IconButton::new(
                format!("{id_prefix}-reset-default"),
                IconName::RotateCcw,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipResetDefault))
            .motion(motion)
            .on_click(dispatch_msg(sink, make_msg(def_val))),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(ui_rem(46.0))
            .flex_shrink_0()
            .flex()
            .justify_end()
            .child(
                Badge::new(format!("{pct}%"), ct)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .tone(if disabled {
                        Tone::Neutral
                    } else {
                        Tone::Accent
                    }),
            ),
    );

    // Preset stop chips
    let chip_size = if compact_chips {
        ControlSize::Xs
    } else {
        ControlSize::Sm
    };
    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for &p in presets {
        let p_pct = round_nonneg_u32(p * 100.0);
        let active = !disabled && (clamped - p).abs() < 0.015;
        chip_row = chip_row.child(
            Chip::new(
                format!("{id_prefix}-preset-{p_pct}"),
                format!("{p_pct}%"),
                ct,
            )
            .active(active)
            .disabled(disabled)
            .bordered(true)
            .size(chip_size)
            .motion(motion)
            .on_click(dispatch_msg(sink, make_msg(p))),
        );
    }

    let dec_val = (((clamped - 0.01).max(min_val)) * 100.0).round() / 100.0;
    let inc_val = (((clamped + 0.01).min(max_val)) * 100.0).round() / 100.0;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(title, ct).trailing_element(header_right))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    IconButton::new(format!("{id_prefix}-dec"), IconName::Minus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || clamped <= min_val + 0.001)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipDecrease))
                        .motion(motion)
                        .on_click(dispatch_msg(sink, make_msg(dec_val))),
                )
                .child(slider)
                .child(
                    IconButton::new(format!("{id_prefix}-inc"), IconName::Plus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || clamped >= max_val - 0.001)
                        .tooltip(i18n.msg_shared(WindowEffectsKey::TooltipIncrease))
                        .motion(motion)
                        .on_click(dispatch_msg(sink, make_msg(inc_val))),
                ),
        )
        .child(chip_row)
        .into_any_element()
}
