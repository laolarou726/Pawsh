//! `Motion` Preferences tab: 5 performance presets (`Ultra`, `Balanced`, `Low-End PC`,
//! `Minimal`, `Off`), live interactive preview sandbox, OS reduced-motion mode, animation
//! speed & FPS cap controls, granular low-end switches, and Acrylic cross-link.

use crate::i18n::MotionKey;
use crate::{MotionMessage, MotionPreviewState, PLUGIN_ID};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_motion::{
    MAX_DURATION_SCALE, MIN_DURATION_SCALE, MotionExt, MotionPolicy, MotionPreset, MotionSettings,
    ReducedMotionMode, TransitionDirection, TransitionPreset,
};
use pawsh_plugin_api::{HostAction, SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, Divider, Elevation,
    GroupRowPosition, IconButton, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SelectableCard, SettingsGroup, Slider, SliderPickHandler, Switch,
    ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{ControlSize, HostActionSink, I18nUiExt, IconName, ResolvedTheme, render_icon};
use std::rc::Rc;

const FPS_CHOICES: [Option<u16>; 4] = [None, Some(60), Some(30), Some(20)];
const SPEED_CHIPS: [f32; 5] = [0.5, 0.75, 1.0, 1.25, 1.5];

/// Sub-menu slug for Performance Presets & Interactive Sandbox.
pub const SUB_PRESETS: &str = "presets";
/// Sub-menu slug for System Reduced Motion, Speed & FPS Cap.
pub const SUB_PACING: &str = "pacing";
/// Sub-menu slug for Granular Feature Toggles.
pub const SUB_EFFECTS: &str = "effects";

const TOTAL_EFFECT_TOGGLES: usize = 11;

fn active_effects_count(settings: &MotionSettings) -> usize {
    usize::from(settings.springs_enabled)
        + usize::from(settings.smooth_scrolling)
        + usize::from(settings.control_transitions)
        + usize::from(settings.page_transitions)
        + usize::from(settings.page_transitions && settings.page_slide_motion)
        + usize::from(settings.stagger_enabled)
        + usize::from(settings.panel_animations)
        + usize::from(settings.overlay_animations)
        + usize::from(settings.oobe_simplified)
        + usize::from(settings.animated_shadows)
        + usize::from(settings.smooth_cursor_breathing)
}

fn fps_badge_text(policy: MotionPolicy, i18n: &I18nSnapshot) -> (String, SettingsBadgeTone) {
    if !policy.enabled {
        (
            i18n.msg(MotionKey::BadgeInstant).to_string(),
            SettingsBadgeTone::Warning,
        )
    } else if let Some(fps) = policy.max_fps() {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "FPS cap is a small positive display refresh rate"
        )]
        let fps_cap = fps.round() as u32;
        (
            i18n.fmt(MotionKey::badge_fps_cap(fps_cap)),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            i18n.msg(MotionKey::BadgeNativeHz).to_string(),
            SettingsBadgeTone::Accent,
        )
    }
}

/// Builds macOS-style secondary sub-menu topics for the `Motion` tab.
#[must_use]
pub fn build_sub_sections(
    settings: &MotionSettings,
    effective_policy: MotionPolicy,
    i18n: &I18nSnapshot,
) -> Vec<SettingsSubSectionDescriptor> {
    let (preset_label, preset_tone) = if let Some(preset) = settings.matched_preset() {
        let (name_key, _, _) = preset_copy_keys(preset);
        let tone = match preset {
            MotionPreset::LowEnd | MotionPreset::Minimal => SettingsBadgeTone::Success,
            MotionPreset::Off => SettingsBadgeTone::Warning,
            MotionPreset::Ultra | MotionPreset::Balanced => SettingsBadgeTone::Accent,
        };
        (i18n.msg(name_key).to_string(), tone)
    } else {
        (
            i18n.msg(CoreKey::CommonCustom).to_string(),
            SettingsBadgeTone::Warning,
        )
    };

    let (fps_text, fps_tone) = fps_badge_text(effective_policy, i18n);
    let suppressed = effective_policy.effective_reduced_motion();
    let effects_badge = if suppressed {
        (
            i18n.msg(MotionKey::PresetOffName).to_string(),
            SettingsBadgeTone::Neutral,
        )
    } else {
        let active = active_effects_count(settings);
        (
            i18n.fmt(MotionKey::badge_effects_count(active, TOTAL_EFFECT_TOGGLES)),
            SettingsBadgeTone::Neutral,
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_PRESETS,
            MotionKey::SubPresetsTitle.key(),
            MotionKey::SubPresetsDesc.key(),
        )
        .with_icon_path(IconName::Sparkles.asset_path())
        .with_badge(preset_label, preset_tone)
        .with_keywords([
            MotionKey::PresetUltraName.key(),
            MotionKey::PresetBalancedName.key(),
            MotionKey::PresetLowEndName.key(),
            MotionKey::PresetMinimalName.key(),
            MotionKey::PresetOffName.key(),
            MotionKey::SectionSandbox.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_PACING,
            MotionKey::SubPacingTitle.key(),
            MotionKey::SubPacingDesc.key(),
        )
        .with_icon_path(IconName::Spline.asset_path())
        .with_badge(fps_text, fps_tone)
        .with_keywords([
            MotionKey::ReducedLabel.key(),
            MotionKey::SpeedLabel.key(),
            MotionKey::FpsLabel.key(),
            "fps",
            "reduced motion",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_EFFECTS,
            MotionKey::SubEffectsTitle.key(),
            MotionKey::SubEffectsDesc.key(),
        )
        .with_icon_path(IconName::Sliders.asset_path())
        .with_badge(effects_badge.0, effects_badge.1)
        .with_keywords([
            MotionKey::ToggleSpringsTitle.key(),
            MotionKey::ToggleSmoothScrollTitle.key(),
            MotionKey::TogglePagesTitle.key(),
            MotionKey::ToggleShadowsTitle.key(),
            MotionKey::ToggleCursorTitle.key(),
        ]),
    ]
}

/// Renders the compact Level-1 status summary card displayed above `Motion` sub-menu rows.
pub fn render_motion_overview_header(
    settings: &MotionSettings,
    effective_policy: MotionPolicy,
    os_reduce_motion: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let ct = &theme.components;
    let suppressed = effective_policy.effective_reduced_motion();

    let (preset_label, preset_tone) = if let Some(preset) = settings.matched_preset() {
        let (name_key, _, _) = preset_copy_keys(preset);
        let tone = match preset {
            MotionPreset::LowEnd | MotionPreset::Minimal => Tone::Success,
            MotionPreset::Off => Tone::Warning,
            MotionPreset::Ultra | MotionPreset::Balanced => Tone::Accent,
        };
        (i18n.msg_shared(name_key), tone)
    } else {
        (i18n.msg_shared(CoreKey::CommonCustom), Tone::Warning)
    };

    let (fps_label, fps_tone) = fps_badge_text(effective_policy, i18n);
    let speed_text = if suppressed {
        "0×".to_string()
    } else {
        format!("{:.2}×", settings.duration_scale)
    };

    Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(12.0)
        .gap(8.0)
        .motion(effective_policy)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(render_icon(IconName::Spline, 15.0, ct.accent))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(i18n.msg_shared(MotionKey::TabTitle)),
                        ),
                )
                .child(
                    Badge::new(preset_label, ct)
                        .tone(preset_tone)
                        .size(ControlSize::Sm),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(fps_label, ct)
                        .tone(pawsh_ui::settings_badge_tone_to_tone(fps_tone))
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(speed_text, ct)
                        .monospace(true)
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        i18n.msg_shared(if os_reduce_motion {
                            MotionKey::BadgeOsReduced
                        } else {
                            MotionKey::BadgeOsNormal
                        }),
                        ct,
                    )
                    .tone(if os_reduce_motion {
                        Tone::Warning
                    } else {
                        Tone::Neutral
                    })
                    .size(ControlSize::Xs),
                ),
        )
        .into_any_element()
}

/// Renders a drilled-in `Motion` sub-section in Sub-Menu mode.
#[allow(
    clippy::too_many_arguments,
    reason = "Motion sub-section renderer mirrors render_motion_tab arguments plus sub_section_id"
)]
pub fn render_motion_sub_section(
    sub_section_id: &str,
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

    match sub_section_id {
        SUB_PRESETS => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(render_presets_section(
                matched_preset,
                is_default,
                effective_policy,
                i18n,
                theme,
                sink,
            ))
            .child(Divider::horizontal(ct))
            .child(render_preview_sandbox(
                preview,
                effective_policy,
                os_reduce_motion,
                i18n,
                theme,
                sink,
            ))
            .into_any_element(),
        SUB_PACING => render_system_and_pacing_section(
            settings,
            effective_policy,
            os_reduce_motion,
            animations_suppressed,
            i18n,
            theme,
            sink,
        ),
        SUB_EFFECTS => render_granular_toggles_section(
            settings,
            effective_policy,
            animations_suppressed,
            i18n,
            theme,
            sink,
        ),
        _ => render_motion_tab(
            settings,
            preview,
            effective_policy,
            os_reduce_motion,
            i18n,
            theme,
            sink,
        ),
    }
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: MotionMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
    }
}

fn preset_copy_keys(preset: MotionPreset) -> (MotionKey, MotionKey, MotionKey) {
    match preset {
        MotionPreset::Ultra => (
            MotionKey::PresetUltraName,
            MotionKey::PresetUltraTag,
            MotionKey::PresetUltraDesc,
        ),
        MotionPreset::Balanced => (
            MotionKey::PresetBalancedName,
            MotionKey::PresetBalancedTag,
            MotionKey::PresetBalancedDesc,
        ),
        MotionPreset::LowEnd => (
            MotionKey::PresetLowEndName,
            MotionKey::PresetLowEndTag,
            MotionKey::PresetLowEndDesc,
        ),
        MotionPreset::Minimal => (
            MotionKey::PresetMinimalName,
            MotionKey::PresetMinimalTag,
            MotionKey::PresetMinimalDesc,
        ),
        MotionPreset::Off => (
            MotionKey::PresetOffName,
            MotionKey::PresetOffTag,
            MotionKey::PresetOffDesc,
        ),
    }
}

/// Renders the `Motion` Preferences tab contributed by `pawsh.motion`.
#[allow(
    clippy::too_many_arguments,
    reason = "Motion settings tab renderer accepts settings, preview state, policy, OS flag, i18n, theme, and sink"
)]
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
        Badge::new(i18n.msg_shared(name_key), ct).tone(tone)
    } else {
        Badge::new(i18n.msg_shared(CoreKey::CommonCustom), ct).tone(Tone::Warning)
    };

    let reset_btn = Button::new(
        "motion-reset-defaults",
        i18n.msg_shared(MotionKey::ActionReset),
        ct,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Xs)
    .icon(IconName::RotateCcw)
    .disabled(is_default)
    .tooltip(i18n.msg_shared(MotionKey::TooltipResetDefaults))
    .motion(policy)
    .on_click(dispatch_msg(sink, MotionMessage::ResetDefaults));

    let header_row = SectionHeader::new(i18n.msg_shared(MotionKey::SectionPresets), ct)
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
                            .pr(ui_rem(22.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(6.0))
                            .gap_y(px(3.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(ui_rem(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ct.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(i18n.msg_shared(name_key)),
                            )
                            .child(
                                Badge::new(i18n.msg_shared(tag_key), ct)
                                    .size(ControlSize::Xs)
                                    .tone(if selected { tone } else { Tone::Neutral }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .text_size(ui_rem(11.0))
                            .line_height(ui_rem(15.5))
                            .text_color(ct.text_muted)
                            .child(i18n.msg_shared(desc_key)),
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
    _os_reduce_motion: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let fps_badge = if !policy.enabled {
        Badge::new(i18n.msg_shared(MotionKey::BadgeInstant), ct).tone(Tone::Warning)
    } else if let Some(fps) = policy.max_fps() {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "FPS cap is a small positive display refresh rate"
        )]
        let fps_cap = fps.round() as u32;
        Badge::new(i18n.fmt_shared(MotionKey::badge_fps_cap(fps_cap)), ct).tone(Tone::Success)
    } else {
        Badge::new(i18n.msg_shared(MotionKey::BadgeNativeHz), ct).tone(Tone::Accent)
    };

    let speed_badge = policy
        .enabled
        .then(|| Badge::new(format!("{:.2}×", policy.duration_scale), ct).tone(Tone::Neutral));

    let mut readout_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(fps_badge);
    if let Some(b) = speed_badge {
        readout_row = readout_row.child(b);
    }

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
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .child(i18n.msg_shared(MotionKey::SandboxSwitchLabel)),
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
                        SegmentedItem::new(i18n.msg_shared(MotionKey::SandboxSegA)),
                        SegmentedItem::new(i18n.msg_shared(MotionKey::SandboxSegB)),
                        SegmentedItem::new(i18n.msg_shared(MotionKey::SandboxSegC)),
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
        i18n.msg_shared(MotionKey::SandboxChip1),
        i18n.msg_shared(MotionKey::SandboxChip2),
        i18n.msg_shared(MotionKey::SandboxChip3),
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
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(i18n.msg_shared(MotionKey::SandboxCardTitle)),
        )
        .child(stagger_row)
        .motion_enter(
            ("motion-sandbox-card", preview.replay_epoch),
            &policy,
            TransitionPreset::PageEnter { direction },
        );

    let sandbox_header = SectionHeader::new(i18n.msg_shared(MotionKey::SectionSandbox), ct)
        .trailing_element(
            Button::new(
                "motion-sandbox-replay",
                i18n.msg_shared(MotionKey::ActionReplay),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::Play)
            .motion(policy)
            .on_click(dispatch_msg(sink, MotionMessage::PreviewReplay)),
        );

    Card::new(ct)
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
            SegmentedItem::new(i18n.msg_shared(MotionKey::ReducedFollowSystem)),
            SegmentedItem::new(i18n.msg_shared(MotionKey::ReducedAlwaysReduce)),
            SegmentedItem::new(i18n.msg_shared(MotionKey::ReducedIgnoreSystem)),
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
                i18n.msg_shared(MotionKey::ReducedOverrideDesc),
                ct,
            )
            .title(i18n.msg_shared(MotionKey::ReducedOverrideTitle))
            .tone(Tone::Warning)
            .motion(policy)
            .action(
                i18n.msg_shared(MotionKey::ActionIgnoreOs),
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
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.msg_shared(MotionKey::SpeedLabel)),
                )
                .child(
                    div()
                        .min_w(ui_rem(46.0))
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
                    IconButton::new("motion-speed-dec", IconName::Minus, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(22.0)
                        .icon_size(12.0)
                        .disabled(
                            animations_suppressed || clamped_scale <= MIN_DURATION_SCALE + 0.01,
                        )
                        .tooltip(i18n.msg_shared(MotionKey::TooltipDecrease))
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
                        .tooltip(i18n.msg_shared(MotionKey::TooltipIncrease))
                        .motion(policy)
                        .on_click(dispatch_msg(
                            sink,
                            MotionMessage::SetDurationScale(inc_scale),
                        )),
                ),
        )
        .child(speed_chips);

    // Frame rate cap segmented control
    let fps_idx = FPS_CHOICES
        .iter()
        .position(|&opt| opt == settings.max_fps)
        .unwrap_or(0);
    let fps_sink = Rc::clone(sink);
    let fps_control = SegmentedControl::new(
        "motion-fps-cap",
        vec![
            SegmentedItem::new(i18n.msg_shared(MotionKey::FpsNative))
                .disabled(animations_suppressed),
            SegmentedItem::new(i18n.msg_shared(MotionKey::Fps60)).disabled(animations_suppressed),
            SegmentedItem::new(i18n.msg_shared(MotionKey::Fps30)).disabled(animations_suppressed),
            SegmentedItem::new(i18n.msg_shared(MotionKey::Fps20)).disabled(animations_suppressed),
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
            SectionHeader::new(i18n.msg_shared(MotionKey::SectionSystem), ct).trailing(
                i18n.msg_shared(if os_reduce_motion {
                    MotionKey::BadgeOsReduced
                } else {
                    MotionKey::BadgeOsNormal
                }),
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
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.msg_shared(MotionKey::ReducedLabel)),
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
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(i18n.msg_shared(MotionKey::FpsLabel)),
                )
                .child(fps_control),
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
                       title_key: MotionKey,
                       checked: bool,
                       disabled: bool,
                       indent: bool,
                       badge_key: Option<MotionKey>,
                       msg: MotionMessage| {
        let mut row = ToggleRow::new(id, i18n.msg_shared(title_key), checked, ct)
            .disabled(disabled)
            .indent(indent)
            .motion(policy)
            .on_toggle(dispatch_msg(sink, msg));
        if let Some(bk) = badge_key {
            row = row.badge(i18n.msg_shared(bk));
        }
        row
    };

    let group_card = |heading_key: MotionKey, rows: Vec<ToggleRow>| -> AnyElement {
        let len = rows.len();
        let mut group = SettingsGroup::new(ct).motion(policy);
        for (idx, row) in rows.into_iter().enumerate() {
            group = group.child(row.group_position(GroupRowPosition::from_index(idx, len)));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(SectionHeader::new(i18n.msg_shared(heading_key), ct))
            .child(group)
            .into_any_element()
    };

    let slides_disabled = animations_suppressed || !settings.page_transitions;
    let slides_badge = (!animations_suppressed && !settings.page_transitions)
        .then_some(MotionKey::BadgeRequiresPages);

    let core_group = group_card(
        MotionKey::SectionEffectsCore,
        vec![
            make_toggle(
                "motion-toggle-springs",
                MotionKey::ToggleSpringsTitle,
                settings.springs_enabled,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetSpringsEnabled(!settings.springs_enabled),
            ),
            make_toggle(
                "motion-toggle-smooth-scroll",
                MotionKey::ToggleSmoothScrollTitle,
                settings.smooth_scrolling,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetSmoothScrolling(!settings.smooth_scrolling),
            ),
            make_toggle(
                "motion-toggle-controls",
                MotionKey::ToggleControlsTitle,
                settings.control_transitions,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetControlTransitions(!settings.control_transitions),
            ),
        ],
    );

    let transitions_group = group_card(
        MotionKey::SectionEffectsTransitions,
        vec![
            make_toggle(
                "motion-toggle-pages",
                MotionKey::TogglePagesTitle,
                settings.page_transitions,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetPageTransitions(!settings.page_transitions),
            ),
            make_toggle(
                "motion-toggle-slides",
                MotionKey::ToggleSlidesTitle,
                settings.page_slide_motion,
                slides_disabled,
                true,
                slides_badge,
                MotionMessage::SetPageSlideMotion(!settings.page_slide_motion),
            ),
            make_toggle(
                "motion-toggle-stagger",
                MotionKey::ToggleStaggerTitle,
                settings.stagger_enabled,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetStaggerEnabled(!settings.stagger_enabled),
            ),
            make_toggle(
                "motion-toggle-panels",
                MotionKey::TogglePanelsTitle,
                settings.panel_animations,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetPanelAnimations(!settings.panel_animations),
            ),
            make_toggle(
                "motion-toggle-overlays",
                MotionKey::ToggleOverlaysTitle,
                settings.overlay_animations,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetOverlayAnimations(!settings.overlay_animations),
            ),
        ],
    );

    let rendering_group = group_card(
        MotionKey::SectionEffectsRendering,
        vec![
            make_toggle(
                "motion-toggle-oobe",
                MotionKey::ToggleOobeTitle,
                settings.oobe_simplified,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetOobeSimplified(!settings.oobe_simplified),
            ),
            make_toggle(
                "motion-toggle-shadows",
                MotionKey::ToggleShadowsTitle,
                settings.animated_shadows,
                animations_suppressed,
                false,
                None,
                MotionMessage::SetAnimatedShadows(!settings.animated_shadows),
            ),
            make_toggle(
                "motion-toggle-cursor",
                MotionKey::ToggleCursorTitle,
                settings.smooth_cursor_breathing,
                animations_suppressed,
                false,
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
            i18n.msg_shared(MotionKey::SectionEffects),
            ct,
        ))
        .child(core_group)
        .child(transitions_group)
        .child(rendering_group)
        .into_any_element()
}
