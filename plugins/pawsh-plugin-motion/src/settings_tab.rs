//! `Motion` Preferences tab: 5 performance presets (`Ultra`, `Balanced`, `Low-End PC`,
//! `Minimal`, `Off`), live interactive preview sandbox, OS reduced-motion mode, animation
//! speed & FPS cap controls, granular low-end switches, and Acrylic cross-link.

use crate::{MotionMessage, MotionPreviewState, PLUGIN_ID};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{
    MAX_DURATION_SCALE, MIN_DURATION_SCALE, MotionExt, MotionPolicy, MotionPreset, MotionSettings,
    ReducedMotionMode, TransitionDirection, TransitionPreset,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, Divider, Elevation, IconButton,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SelectableCard, Slider,
    SliderPickHandler, Switch, ToggleRow, Tone,
};
use pawsh_ui::{ControlSize, HostActionSink, IconName, ResolvedTheme};
use std::rc::Rc;

const FPS_CHOICES: [Option<u16>; 4] = [None, Some(60), Some(30), Some(20)];
const SPEED_CHIPS: [f32; 5] = [0.5, 0.75, 1.0, 1.25, 1.5];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: MotionMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
    }
}

fn preset_copy_keys(preset: MotionPreset) -> (&'static str, &'static str, &'static str) {
    match preset {
        MotionPreset::Ultra => (
            "motion.preset.ultra.name",
            "motion.preset.ultra.tag",
            "motion.preset.ultra.desc",
        ),
        MotionPreset::Balanced => (
            "motion.preset.balanced.name",
            "motion.preset.balanced.tag",
            "motion.preset.balanced.desc",
        ),
        MotionPreset::LowEnd => (
            "motion.preset.low_end.name",
            "motion.preset.low_end.tag",
            "motion.preset.low_end.desc",
        ),
        MotionPreset::Minimal => (
            "motion.preset.minimal.name",
            "motion.preset.minimal.tag",
            "motion.preset.minimal.desc",
        ),
        MotionPreset::Off => (
            "motion.preset.off.name",
            "motion.preset.off.tag",
            "motion.preset.off.desc",
        ),
    }
}

/// Renders the `Motion` Preferences tab contributed by `pawsh.motion`.
#[allow(clippy::too_many_arguments)]
pub fn render_motion_tab(
    settings: &MotionSettings,
    preview: &MotionPreviewState,
    effective_policy: MotionPolicy,
    os_reduce_motion: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let matched_preset = settings.matched_preset();
    let is_default = *settings == MotionSettings::default();
    let animations_suppressed = effective_policy.effective_reduced_motion();

    // 1. Performance Preset Cards (5 presets in balanced equal-height 3 + 2 CardRows)
    let preset_header = render_presets_section(
        matched_preset,
        is_default,
        effective_policy,
        i18n,
        theme,
        sink,
    );

    // 2. Live Interactive Preview Sandbox
    let sandbox_section = render_preview_sandbox(
        preview,
        effective_policy,
        os_reduce_motion,
        i18n,
        theme,
        sink,
    );

    // 3. System Reduced Motion, Speed Slider & Frame Rate Cap
    let system_section = render_system_and_pacing_section(
        settings,
        effective_policy,
        os_reduce_motion,
        animations_suppressed,
        i18n,
        theme,
        sink,
    );

    // 4. Granular Low-End Feature Toggles
    let effects_section = render_granular_toggles_section(
        settings,
        effective_policy,
        animations_suppressed,
        i18n,
        theme,
        sink,
    );

    // 5. Cross-link tip to Acrylic / Window Effects settings (zero cross-plugin crate coupling)
    let acrylic_sink = Rc::clone(sink);
    let acrylic_tip = Banner::new(
        "motion-acrylic-tip",
        i18n.t("motion.tip.acrylic.desc").into_owned(),
        ct,
    )
    .title(i18n.t("motion.tip.acrylic.title").into_owned())
    .tone(Tone::Accent)
    .icon(IconName::Layers)
    .motion(effective_policy)
    .action(
        i18n.t("motion.action.open_acrylic").into_owned(),
        move |window, cx| {
            acrylic_sink(
                HostAction::OpenSettingsTab("acrylic".to_string()),
                window,
                cx,
            );
        },
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(preset_header)
        .child(Divider::horizontal(ct))
        .child(sandbox_section)
        .child(Divider::horizontal(ct))
        .child(system_section)
        .child(Divider::horizontal(ct))
        .child(effects_section)
        .child(Divider::horizontal(ct))
        .child(acrylic_tip)
        .into_any_element()
}

fn render_presets_section(
    matched_preset: Option<MotionPreset>,
    is_default: bool,
    policy: MotionPolicy,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let status_badge = if let Some(preset) = matched_preset {
        let (name_key, _, _) = preset_copy_keys(preset);
        let tone = match preset {
            MotionPreset::LowEnd | MotionPreset::Minimal => Tone::Success,
            MotionPreset::Off => Tone::Warning,
            MotionPreset::Ultra | MotionPreset::Balanced => Tone::Accent,
        };
        Badge::new(i18n.t(name_key).into_owned(), ct).tone(tone)
    } else {
        Badge::new(i18n.t("motion.badge.custom").into_owned(), ct).tone(Tone::Warning)
    };

    let reset_btn = Button::new(
        "motion-reset-defaults",
        i18n.t("motion.action.reset").into_owned(),
        ct,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Xs)
    .icon(IconName::RotateCcw)
    .disabled(is_default)
    .tooltip(i18n.t("motion.tooltip.reset_defaults").into_owned())
    .motion(policy)
    .on_click(dispatch_msg(sink, MotionMessage::ResetDefaults));

    let header_row = SectionHeader::new(i18n.t("motion.section.presets").into_owned(), ct)
        .badge(status_badge)
        .trailing_element(reset_btn);

    let make_card = |preset: MotionPreset| {
        let (name_key, tag_key, desc_key) = preset_copy_keys(preset);
        let selected = matched_preset == Some(preset);
        let tone = match preset {
            MotionPreset::LowEnd | MotionPreset::Minimal => Tone::Success,
            MotionPreset::Off => Tone::Warning,
            MotionPreset::Ultra | MotionPreset::Balanced => Tone::Accent,
        };

        SelectableCard::new(format!("motion-preset-{}", preset.slug()), selected, ct)
            .tone(tone)
            .padding(11.0)
            .min_height(78.0)
            .fill_height(true)
            .compact_check(true)
            .check_icon(IconName::Check)
            .motion(policy)
            .on_click(dispatch_msg(sink, MotionMessage::ApplyPreset(preset)))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .pr(px(22.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(6.0))
                            .gap_y(px(3.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ct.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(i18n.t(name_key).into_owned()),
                            )
                            .child(
                                Badge::new(i18n.t(tag_key).into_owned(), ct)
                                    .size(ControlSize::Xs)
                                    .tone(if selected { tone } else { Tone::Neutral }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .line_height(px(15.5))
                            .text_color(ct.text_muted)
                            .child(i18n.t(desc_key).into_owned()),
                    ),
            )
    };

    let row_top = CardRow::new()
        .gap(8.0)
        .child(make_card(MotionPreset::Ultra))
        .child(make_card(MotionPreset::Balanced))
        .child(make_card(MotionPreset::LowEnd));

    let row_bottom = CardRow::new()
        .gap(8.0)
        .child(make_card(MotionPreset::Minimal))
        .child(make_card(MotionPreset::Off));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header_row)
        .child(row_top)
        .child(row_bottom)
        .into_any_element()
}

fn render_preview_sandbox(
    preview: &MotionPreviewState,
    policy: MotionPolicy,
    os_reduce_motion: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let fps_badge = if !policy.enabled {
        Badge::new(i18n.t("motion.badge.instant").into_owned(), ct).tone(Tone::Warning)
    } else if let Some(fps) = policy.max_fps() {
        let fps_str = (fps.round() as u32).to_string();
        Badge::new(
            i18n.t_args("motion.badge.fps_cap", &[("fps", &fps_str)]),
            ct,
        )
        .tone(Tone::Success)
    } else {
        Badge::new(i18n.t("motion.badge.native_hz").into_owned(), ct).tone(Tone::Accent)
    };

    let engine_badge = if !policy.enabled {
        None
    } else if policy.allows_springs() {
        Some(Badge::new(i18n.t("motion.badge.springs").into_owned(), ct).tone(Tone::Accent))
    } else {
        Some(Badge::new(i18n.t("motion.badge.eased").into_owned(), ct).tone(Tone::Neutral))
    };

    let page_badge = if !policy.enabled {
        None
    } else if policy.page_slide_motion {
        Some(Badge::new(i18n.t("motion.badge.slide").into_owned(), ct).tone(Tone::Neutral))
    } else {
        Some(Badge::new(i18n.t("motion.badge.fade_only").into_owned(), ct).tone(Tone::Success))
    };

    let speed_badge = policy
        .enabled
        .then(|| Badge::new(format!("{:.2}×", policy.duration_scale), ct).tone(Tone::Neutral));

    let os_badge = Badge::new(
        i18n.t(if os_reduce_motion {
            "motion.badge.os_reduced"
        } else {
            "motion.badge.os_normal"
        })
        .into_owned(),
        ct,
    )
    .tone(if os_reduce_motion {
        Tone::Warning
    } else {
        Tone::Neutral
    });

    let mut readout_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(fps_badge);
    if let Some(b) = speed_badge {
        readout_row = readout_row.child(b);
    }
    if let Some(b) = engine_badge {
        readout_row = readout_row.child(b);
    }
    if let Some(b) = page_badge {
        readout_row = readout_row.child(b);
    }
    readout_row = readout_row.child(os_badge);

    // Interactive sandbox controls (explicitly using `effective_policy`)
    let seg_sink = Rc::clone(sink);
    let sandbox_controls = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.0))
        .gap_y(px(6.0))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .child(i18n.t("motion.sandbox.switch_label").into_owned()),
                )
                .child(
                    Switch::new("motion-sandbox-switch", preview.toggle_on, ct)
                        .size(ControlSize::Sm)
                        .motion(policy)
                        .on_toggle(dispatch_msg(sink, MotionMessage::PreviewToggleSwitch)),
                ),
        )
        .child(
            div().flex_1().min_w(px(176.0)).child(
                SegmentedControl::new(
                    "motion-sandbox-segment",
                    vec![
                        SegmentedItem::new(i18n.t("motion.sandbox.seg_a").into_owned()),
                        SegmentedItem::new(i18n.t("motion.sandbox.seg_b").into_owned()),
                        SegmentedItem::new(i18n.t("motion.sandbox.seg_c").into_owned()),
                    ],
                    preview.segment_idx,
                    ct,
                )
                .size(ControlSize::Sm)
                .pill_style(SegmentedPillStyle::Accent)
                .motion(policy)
                .on_change(move |idx, window, cx| {
                    seg_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            MotionMessage::PreviewSelectSegment(idx),
                        ),
                        window,
                        cx,
                    );
                }),
            ),
        );

    // Animated page + stagger sample card keyed by `replay_epoch`
    let direction = if preview.replay_epoch.is_multiple_of(2) {
        TransitionDirection::Forward
    } else {
        TransitionDirection::Backward
    };
    let chip_labels = [
        i18n.t("motion.sandbox.chip_1").into_owned(),
        i18n.t("motion.sandbox.chip_2").into_owned(),
        i18n.t("motion.sandbox.chip_3").into_owned(),
    ];
    let mut stagger_row = div().flex().flex_wrap().items_center().gap(px(6.0));
    for (idx, label) in chip_labels.into_iter().enumerate() {
        let tone = match idx {
            0 => Tone::Accent,
            1 => Tone::Success,
            _ => Tone::Neutral,
        };
        let chip_el = div()
            .child(Badge::new(label, ct).tone(tone).size(ControlSize::Sm))
            .motion_stagger(
                (
                    "motion-sandbox-stagger",
                    preview.replay_epoch * 4 + idx as u64,
                ),
                &policy,
                idx,
                8.0,
            );
        stagger_row = stagger_row.child(chip_el);
    }

    let sample_card = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(ct.radius_sm))
        .bg(ct.surface)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(i18n.t("motion.sandbox.card_title").into_owned()),
        )
        .child(
            div()
                .text_size(px(10.5))
                .line_height(px(15.0))
                .text_color(ct.text_muted)
                .child(i18n.t("motion.sandbox.card_desc").into_owned()),
        )
        .child(stagger_row)
        .motion_enter(
            ("motion-sandbox-card", preview.replay_epoch),
            &policy,
            TransitionPreset::PageEnter { direction },
        );

    let sandbox_header = SectionHeader::new(i18n.t("motion.section.sandbox").into_owned(), ct)
        .trailing_element(
            Button::new(
                "motion-sandbox-replay",
                i18n.t("motion.action.replay").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .motion(policy)
            .on_click(dispatch_msg(sink, MotionMessage::PreviewReplay)),
        );

    Card::new(ct)
        .elevation(Elevation::Control)
        .padding(12.0)
        .motion(policy)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(sandbox_header)
                .child(readout_row)
                .child(sandbox_controls)
                .child(div().w_full().overflow_hidden().child(sample_card)),
        )
        .into_any_element()
}

fn render_system_and_pacing_section(
    settings: &MotionSettings,
    policy: MotionPolicy,
    os_reduce_motion: bool,
    animations_suppressed: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let reduced_idx = match settings.reduced_motion_mode {
        ReducedMotionMode::FollowSystem => 0,
        ReducedMotionMode::AlwaysReduce => 1,
        ReducedMotionMode::IgnoreSystem => 2,
    };
    let reduced_sink = Rc::clone(sink);
    let reduced_control = SegmentedControl::new(
        "motion-reduced-mode",
        vec![
            SegmentedItem::new(i18n.t("motion.reduced.follow_system").into_owned()),
            SegmentedItem::new(i18n.t("motion.reduced.always_reduce").into_owned()),
            SegmentedItem::new(i18n.t("motion.reduced.ignore_system").into_owned()),
        ],
        reduced_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(policy)
    .on_change(move |idx, window, cx| {
        let mode = match idx {
            1 => ReducedMotionMode::AlwaysReduce,
            2 => ReducedMotionMode::IgnoreSystem,
            _ => ReducedMotionMode::FollowSystem,
        };
        reduced_sink(
            HostAction::plugin_message(PLUGIN_ID, MotionMessage::SetReducedMotionMode(mode)),
            window,
            cx,
        );
    });

    // Optional notice banner when animations are paused (OS reduced motion vs Off/AlwaysReduce)
    let suppressed_banner = if animations_suppressed
        && settings.preset != MotionPreset::Off
        && os_reduce_motion
        && settings.reduced_motion_mode == ReducedMotionMode::FollowSystem
    {
        let ignore_sink = Rc::clone(sink);
        Some(
            Banner::new(
                "motion-os-reduced-banner",
                i18n.t("motion.reduced.override_desc").into_owned(),
                ct,
            )
            .title(i18n.t("motion.reduced.override_title").into_owned())
            .tone(Tone::Warning)
            .motion(policy)
            .action(
                i18n.t("motion.action.ignore_os").into_owned(),
                move |window, cx| {
                    ignore_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            MotionMessage::SetReducedMotionMode(ReducedMotionMode::IgnoreSystem),
                        ),
                        window,
                        cx,
                    );
                },
            ),
        )
    } else if animations_suppressed {
        Some(
            Banner::new(
                "motion-paused-banner",
                i18n.t("motion.reduced.paused_desc").into_owned(),
                ct,
            )
            .tone(Tone::Neutral)
            .icon(IconName::Sparkles)
            .motion(policy),
        )
    } else {
        None
    };

    // Animation speed slider (`0.25x..=2.0x`) + fine steppers + quick chips
    let clamped_scale = settings
        .duration_scale
        .clamp(MIN_DURATION_SCALE, MAX_DURATION_SCALE);
    let normalized_speed = ((clamped_scale - MIN_DURATION_SCALE)
        / (MAX_DURATION_SCALE - MIN_DURATION_SCALE))
        .clamp(0.0, 1.0);
    let slider_sink = Rc::clone(sink);
    let on_speed_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let raw =
            MIN_DURATION_SCALE + t.clamp(0.0, 1.0) * (MAX_DURATION_SCALE - MIN_DURATION_SCALE);
        let snapped = (raw * 20.0).round() / 20.0;
        slider_sink(
            HostAction::plugin_message(PLUGIN_ID, MotionMessage::SetDurationScale(snapped)),
            window,
            cx,
        );
    });
    let dec_scale = (((clamped_scale - 0.05).max(MIN_DURATION_SCALE)) * 20.0).round() / 20.0;
    let inc_scale = (((clamped_scale + 0.05).min(MAX_DURATION_SCALE)) * 20.0).round() / 20.0;

    let speed_readout = if animations_suppressed {
        "0×".to_string()
    } else {
        format!("{:.2}×", settings.duration_scale)
    };

    let mut speed_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, chip_scale) in SPEED_CHIPS.into_iter().enumerate() {
        let active = !animations_suppressed && (settings.duration_scale - chip_scale).abs() < 0.03;
        speed_chips = speed_chips.child(
            Chip::new(
                format!("motion-speed-chip-{idx}"),
                format!("{chip_scale}×"),
                ct,
            )
            .active(active)
            .disabled(animations_suppressed)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(policy)
            .on_click(dispatch_msg(
                sink,
                MotionMessage::SetDurationScale(chip_scale),
            )),
        );
    }

    let speed_block = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("motion.speed.label").into_owned()),
                )
                .child(
                    div()
                        .min_w(px(46.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child(
                            Badge::new(speed_readout, ct)
                                .size(ControlSize::Sm)
                                .monospace(true)
                                .tone(if animations_suppressed {
                                    Tone::Neutral
                                } else {
                                    Tone::Accent
                                }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    IconButton::new("motion-speed-dec", IconName::Minimize, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(
                            animations_suppressed || clamped_scale <= MIN_DURATION_SCALE + 0.01,
                        )
                        .tooltip(i18n.t("motion.tooltip.decrease").into_owned())
                        .motion(policy)
                        .on_click(dispatch_msg(
                            sink,
                            MotionMessage::SetDurationScale(dec_scale),
                        )),
                )
                .child(
                    Slider::new(
                        "motion-duration-scale-slider",
                        normalized_speed,
                        ct,
                        on_speed_pick,
                    )
                    .disabled(animations_suppressed)
                    .motion(policy),
                )
                .child(
                    IconButton::new("motion-speed-inc", IconName::Plus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(
                            animations_suppressed || clamped_scale >= MAX_DURATION_SCALE - 0.01,
                        )
                        .tooltip(i18n.t("motion.tooltip.increase").into_owned())
                        .motion(policy)
                        .on_click(dispatch_msg(
                            sink,
                            MotionMessage::SetDurationScale(inc_scale),
                        )),
                ),
        )
        .child(speed_chips)
        .child(
            div()
                .text_size(px(10.5))
                .text_color(ct.text_muted)
                .child(i18n.t("motion.speed.hint").into_owned()),
        );

    // Frame rate cap segmented control
    let fps_idx = FPS_CHOICES
        .iter()
        .position(|&opt| opt == settings.max_fps)
        .unwrap_or(0);
    let fps_sink = Rc::clone(sink);
    let fps_control = SegmentedControl::new(
        "motion-fps-cap",
        vec![
            SegmentedItem::new(i18n.t("motion.fps.native").into_owned())
                .disabled(animations_suppressed),
            SegmentedItem::new(i18n.t("motion.fps.60").into_owned())
                .disabled(animations_suppressed),
            SegmentedItem::new(i18n.t("motion.fps.30").into_owned())
                .disabled(animations_suppressed),
            SegmentedItem::new(i18n.t("motion.fps.20").into_owned())
                .disabled(animations_suppressed),
        ],
        fps_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(animations_suppressed)
    .motion(policy)
    .on_change(move |idx, window, cx| {
        let cap = FPS_CHOICES.get(idx).copied().flatten();
        fps_sink(
            HostAction::plugin_message(PLUGIN_ID, MotionMessage::SetMaxFps(cap)),
            window,
            cx,
        );
    });

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(i18n.t("motion.section.system").into_owned(), ct).trailing(
                i18n.t(if os_reduce_motion {
                    "motion.badge.os_reduced"
                } else {
                    "motion.badge.os_normal"
                })
                .into_owned(),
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
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.t("motion.reduced.label").into_owned()),
                )
                .child(reduced_control),
        );

    if let Some(banner) = suppressed_banner {
        col = col.child(banner);
    }

    col.child(speed_block)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.t("motion.fps.label").into_owned()),
                )
                .child(fps_control)
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(ct.text_muted)
                        .child(i18n.t("motion.fps.hint").into_owned()),
                ),
        )
        .into_any_element()
}

fn render_granular_toggles_section(
    settings: &MotionSettings,
    policy: MotionPolicy,
    animations_suppressed: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let make_toggle = |id: &'static str,
                       title_key: &'static str,
                       desc_key: &'static str,
                       checked: bool,
                       disabled: bool,
                       badge_key: Option<&'static str>,
                       msg: MotionMessage| {
        let mut row = ToggleRow::new(id, i18n.t(title_key).into_owned(), checked, ct)
            .subtitle(i18n.t(desc_key).into_owned())
            .disabled(disabled)
            .motion(policy)
            .on_toggle(dispatch_msg(sink, msg));
        if let Some(bk) = badge_key {
            row = row.badge(i18n.t(bk).into_owned());
        }
        row
    };

    let group_card = |heading_key: &'static str, rows: Vec<ToggleRow>| -> AnyElement {
        let mut inner = div().w_full().flex().flex_col().gap(px(2.0));
        for (idx, row) in rows.into_iter().enumerate() {
            if idx > 0 {
                inner = inner.child(Divider::horizontal(ct).margin(1.0));
            }
            inner = inner.child(row);
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(SectionHeader::new(i18n.t(heading_key).into_owned(), ct))
            .child(Card::new(ct).padding(6.0).motion(policy).child(inner))
            .into_any_element()
    };

    let slides_disabled = animations_suppressed || !settings.page_transitions;
    let slides_badge = (!animations_suppressed && !settings.page_transitions)
        .then_some("motion.badge.requires_pages");

    let core_group = group_card(
        "motion.section.effects.core",
        vec![
            make_toggle(
                "motion-toggle-springs",
                "motion.toggle.springs.title",
                "motion.toggle.springs.desc",
                settings.springs_enabled,
                animations_suppressed,
                None,
                MotionMessage::SetSpringsEnabled(!settings.springs_enabled),
            ),
            make_toggle(
                "motion-toggle-smooth-scroll",
                "motion.toggle.smooth_scroll.title",
                "motion.toggle.smooth_scroll.desc",
                settings.smooth_scrolling,
                animations_suppressed,
                None,
                MotionMessage::SetSmoothScrolling(!settings.smooth_scrolling),
            ),
            make_toggle(
                "motion-toggle-controls",
                "motion.toggle.controls.title",
                "motion.toggle.controls.desc",
                settings.control_transitions,
                animations_suppressed,
                None,
                MotionMessage::SetControlTransitions(!settings.control_transitions),
            ),
        ],
    );

    let transitions_group = group_card(
        "motion.section.effects.transitions",
        vec![
            make_toggle(
                "motion-toggle-pages",
                "motion.toggle.pages.title",
                "motion.toggle.pages.desc",
                settings.page_transitions,
                animations_suppressed,
                None,
                MotionMessage::SetPageTransitions(!settings.page_transitions),
            ),
            make_toggle(
                "motion-toggle-slides",
                "motion.toggle.slides.title",
                "motion.toggle.slides.desc",
                settings.page_slide_motion,
                slides_disabled,
                slides_badge,
                MotionMessage::SetPageSlideMotion(!settings.page_slide_motion),
            ),
            make_toggle(
                "motion-toggle-stagger",
                "motion.toggle.stagger.title",
                "motion.toggle.stagger.desc",
                settings.stagger_enabled,
                animations_suppressed,
                None,
                MotionMessage::SetStaggerEnabled(!settings.stagger_enabled),
            ),
            make_toggle(
                "motion-toggle-panels",
                "motion.toggle.panels.title",
                "motion.toggle.panels.desc",
                settings.panel_animations,
                animations_suppressed,
                None,
                MotionMessage::SetPanelAnimations(!settings.panel_animations),
            ),
            make_toggle(
                "motion-toggle-overlays",
                "motion.toggle.overlays.title",
                "motion.toggle.overlays.desc",
                settings.overlay_animations,
                animations_suppressed,
                None,
                MotionMessage::SetOverlayAnimations(!settings.overlay_animations),
            ),
        ],
    );

    let rendering_group = group_card(
        "motion.section.effects.rendering",
        vec![
            make_toggle(
                "motion-toggle-oobe",
                "motion.toggle.oobe.title",
                "motion.toggle.oobe.desc",
                settings.oobe_simplified,
                animations_suppressed,
                None,
                MotionMessage::SetOobeSimplified(!settings.oobe_simplified),
            ),
            make_toggle(
                "motion-toggle-shadows",
                "motion.toggle.shadows.title",
                "motion.toggle.shadows.desc",
                settings.animated_shadows,
                animations_suppressed,
                None,
                MotionMessage::SetAnimatedShadows(!settings.animated_shadows),
            ),
            make_toggle(
                "motion-toggle-cursor",
                "motion.toggle.cursor.title",
                "motion.toggle.cursor.desc",
                settings.smooth_cursor_breathing,
                animations_suppressed,
                None,
                MotionMessage::SetSmoothCursorBreathing(!settings.smooth_cursor_breathing),
            ),
        ],
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(
            i18n.t("motion.section.effects").into_owned(),
            ct,
        ))
        .child(core_group)
        .child(transitions_group)
        .child(rendering_group)
        .into_any_element()
}
