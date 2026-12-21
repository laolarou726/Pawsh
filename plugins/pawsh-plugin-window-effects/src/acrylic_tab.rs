//! `Acrylic` settings tab: segmented backdrop selector (`Acrylic`, `Transparent`, `Opaque`),
//! continuous 6px opacity sliders with circular thumbs, terminal padding controls, and
//! focus glow / unfocused pane dimming switches.

use crate::state::{WindowEffectsConfig, WindowEffectsMessage};
use crate::{PLUGIN_ID, effective_motion};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::{BackdropMode, I18nSnapshot, SurfaceStyle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, ButtonVariant, Card, Chip, Divider, IconButton, SectionHeader, SegmentedControl,
    SegmentedItem, Slider, ToggleRow,
};
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SM, IconName, MotionPolicy, ResolvedTheme, SliderPickHandler,
    Tone, WorkspaceRenderView, platform_blur_backend_label,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: WindowEffectsMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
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

/// Renders the `Acrylic` Preferences tab contributed by `pawsh.window_effects`.
pub fn render_acrylic_tab(
    config: &WindowEffectsConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = effective_motion(view);
    let i18n = view.i18n.as_ref();
    let is_opaque = config.backdrop_mode == BackdropMode::Opaque;
    let platform_hint = platform_blur_backend_label();

    // 1. Clean 3-way animated segmented backdrop control
    let mode_segmented = SegmentedControl::new(
        "backdrop-mode-segmented",
        vec![
            SegmentedItem::new(i18n.t("window_effects.mode.acrylic").into_owned()).on_select(
                dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBackdropMode(BackdropMode::Acrylic),
                ),
            ),
            SegmentedItem::new(i18n.t("window_effects.mode.transparent").into_owned()).on_select(
                dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBackdropMode(BackdropMode::Transparent),
                ),
            ),
            SegmentedItem::new(i18n.t("window_effects.mode.opaque").into_owned()).on_select(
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
    let show_low_tip = config
        .to_surface_style()
        .is_low_legibility(theme.palette.is_light);
    let window_opacity_section = render_opacity_control(
        "win-opacity",
        i18n.t("window_effects.section.window_opacity").into_owned(),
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
        i18n.t("window_effects.section.chrome_opacity").into_owned(),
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

    // 4. Terminal inner padding (0..=32 px continuous slider + step buttons + 0/8/12/16/20/24 presets)
    let padding_section =
        render_terminal_padding_control(config.terminal_padding, i18n, theme, motion, sink);

    // 5. Surface effect toggles inside a clean Card with SectionHeader
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.t("window_effects.section.pane_effects").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(6.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        ToggleRow::new(
                            "toggle-focus-glow",
                            i18n.t("window_effects.toggle.focus_glow.title")
                                .into_owned(),
                            config.focus_glow,
                            ct,
                        )
                        .subtitle(i18n.t("window_effects.toggle.focus_glow.desc").into_owned())
                        .motion(motion)
                        .on_toggle(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetFocusGlow(!config.focus_glow),
                        )),
                    )
                    .child(Divider::horizontal(ct).margin(1.0))
                    .child(
                        ToggleRow::new(
                            "toggle-dim-unfocused",
                            i18n.t("window_effects.toggle.dim_unfocused.title")
                                .into_owned(),
                            config.dim_unfocused_panes,
                            ct,
                        )
                        .subtitle(
                            i18n.t("window_effects.toggle.dim_unfocused.desc")
                                .into_owned(),
                        )
                        .motion(motion)
                        .on_toggle(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetDimUnfocusedPanes(!config.dim_unfocused_panes),
                        )),
                    ),
            ),
        );

    let mut container = div().w_full().flex().flex_col().gap(px(14.0)).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(
                SectionHeader::new(i18n.t("window_effects.section.backdrop").into_owned(), ct)
                    .trailing(platform_hint),
            )
            .child(mode_segmented),
    );

    if is_opaque {
        container = container.child(
            Banner::new(
                "acrylic-opaque-hint",
                i18n.t("window_effects.hint.opaque_disabled").into_owned(),
                ct,
            )
            .tone(Tone::Neutral)
            .icon(IconName::Layers)
            .motion(motion),
        );
    }

    container = container
        .child(Divider::horizontal(ct))
        .child(window_opacity_section);

    if show_low_tip {
        container = container.child(
            Banner::new(
                "acrylic-low-legibility-banner",
                i18n.t("window_effects.hint.low_legibility").into_owned(),
                ct,
            )
            .tone(Tone::Warning)
            .icon(IconName::ShieldAlert)
            .motion(motion),
        );
    }

    container
        .child(chrome_opacity_section)
        .child(Divider::horizontal(ct))
        .child(blur_radius_section)
        .child(Divider::horizontal(ct))
        .child(padding_section)
        .child(Divider::horizontal(ct))
        .child(toggles)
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
            HostAction::plugin_message(
                PLUGIN_ID,
                WindowEffectsMessage::SetTerminalPadding(snapped),
            ),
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
                .tooltip(i18n.t("window_effects.tooltip.reset_default").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetTerminalPadding(default_pad),
                )),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(px(46.0))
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
        .gap(px(5.0));
    for pad in PRESETS {
        let active = (clamped - pad).abs() < 0.5;
        chip_row = chip_row.child(
            Chip::new(
                format!("term-pad-{}", pad as u32),
                format!("{} px", pad as u32),
                ct,
            )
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
                i18n.t("window_effects.section.terminal_padding")
                    .into_owned(),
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
                    IconButton::new("term-pad-dec", IconName::Minimize, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(clamped <= min_pad + 0.1)
                        .tooltip(i18n.t("window_effects.tooltip.decrease").into_owned())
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
                        .tooltip(i18n.t("window_effects.tooltip.increase").into_owned())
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
            HostAction::plugin_message(PLUGIN_ID, WindowEffectsMessage::SetBlurRadius(v)),
            window,
            cx,
        );
    });
    let slider = Slider::new("blur-radius", normalized, ct, on_pick)
        .disabled(disabled)
        .motion(motion);

    let default_blur = SurfaceStyle::acrylic_default().blur_radius;
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
    if !disabled && (rounded - default_blur).abs() > 0.5 {
        header_right = header_right.child(
            IconButton::new("blur-radius-reset-default", IconName::RotateCcw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.t("window_effects.tooltip.reset_default").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    WindowEffectsMessage::SetBlurRadius(default_blur),
                )),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(px(46.0))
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
        .gap(px(5.0));
    for p in PRESETS {
        let active = !disabled && (rounded - p).abs() < 0.5;
        chip_row = chip_row.child(
            Chip::new(
                format!("blur-radius-preset-{}", p as u32),
                format!("{} px", p as u32),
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
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(
                i18n.t("window_effects.section.blur_radius").into_owned(),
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
                    IconButton::new("blur-radius-dec", IconName::Minimize, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || rounded <= MIN_BLUR + 0.1)
                        .tooltip(i18n.t("window_effects.tooltip.decrease").into_owned())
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
                        .tooltip(i18n.t("window_effects.tooltip.increase").into_owned())
                        .motion(motion)
                        .on_click(dispatch_msg(
                            sink,
                            WindowEffectsMessage::SetBlurRadius(inc_val),
                        )),
                ),
        )
        .child(chip_row);

    if disabled {
        col = col.child(
            div()
                .text_size(px(10.5))
                .text_color(ct.text_muted)
                .child(i18n.t("window_effects.hint.blur_acrylic_only").into_owned()),
        );
    }

    col.into_any_element()
}

/// Sleek continuous 6px opacity slider + step buttons + preset chips + theme-default reset.
#[allow(clippy::too_many_arguments)]
pub fn render_opacity_control(
    id_prefix: &'static str,
    title: impl Into<gpui::SharedString>,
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
    let pct = (clamped * 100.0).round() as u32;
    let normalized = ((clamped - min_val) / (max_val - min_val)).clamp(0.0, 1.0);

    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let v = ((min_val + t * (max_val - min_val)) * 100.0).round() / 100.0;
        sink_slider(
            HostAction::plugin_message(PLUGIN_ID, make_msg(v)),
            window,
            cx,
        );
    });
    let slider = Slider::new(id_prefix, normalized, ct, on_pick)
        .disabled(disabled)
        .motion(motion);

    // Header right: optional theme-default reset button + fixed-width monospace % Badge
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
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
            .tooltip(i18n.t("window_effects.tooltip.reset_default").into_owned())
            .motion(motion)
            .on_click(dispatch_msg(sink, make_msg(def_val))),
        );
    }
    header_right = header_right.child(
        div()
            .min_w(px(46.0))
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
        .gap(px(5.0));
    for &p in presets {
        let p_pct = (p * 100.0).round() as u32;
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
        .gap(px(6.0))
        .child(SectionHeader::new(title, ct).trailing_element(header_right))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    IconButton::new(format!("{id_prefix}-dec"), IconName::Minimize, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(disabled || clamped <= min_val + 0.001)
                        .tooltip(i18n.t("window_effects.tooltip.decrease").into_owned())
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
                        .tooltip(i18n.t("window_effects.tooltip.increase").into_owned())
                        .motion(motion)
                        .on_click(dispatch_msg(sink, make_msg(inc_val))),
                ),
        )
        .child(chip_row)
        .into_any_element()
}
