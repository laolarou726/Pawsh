//! `Themes` settings tab: 2-column theme preset selector with 7-swatch color bars,
//! category filters (`All`, `Dark`, `Light`, `Custom`), and duplicate/reset/TOML/JSON
//! clipboard export & import actions.

use crate::ACTIONS;
use crate::i18n::ThemesKey;
use crate::importers::{ContrastWarningKind, ThemeImportFormat};
use crate::registry::ThemeRegistry;
use crate::state::{ThemeFilter, ThemesMessage, ThemesSharedState, ThemesUiState};
use gpui_kit::{
    AnyElement, FontWeight, IntoElement, ListSizingBehavior, ParentElement, Styled, div,
};
use pawsh_core::{CoreKey, I18nSnapshot, RgbColor, ThemePalette, ThemeTone};
use pawsh_plugin_api::{SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, Divider, Elevation, EmptyState,
    GroupRowPosition, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle,
    SelectableCard, SettingsGroup, StatusDot, SwatchPill, TextInput, ToggleRow, VirtualList,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, IconName, MotionPolicy, ResolvedTheme, Tone,
    WorkspaceRenderView, render_icon, rgb_to_hsla, swatch_dot_border,
};
use std::rc::Rc;
use std::sync::Arc;

/// Sub-menu slug for Theme Gallery & System Sync.
pub const SUB_GALLERY: &str = "gallery";
/// Sub-menu slug for Active Theme Management & Community Import.
pub const SUB_MANAGE: &str = "manage";

fn dispatch_msg(
    sink: &HostActionSink,
    msg: ThemesMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the quiet "Use System Accent Color" toggle card with live OS accent swatch + hex readout
/// (or a subtle platform-unavailable caption when no OS accent was detected).
pub(crate) fn render_system_accent_card(
    id_prefix: &'static str,
    enabled: bool,
    detected_accent: Option<RgbColor>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let status_row = if let Some(rgb) = detected_accent {
        div()
            .w_full()
            .px(ui_rem(ct.metrics.row_pad_x))
            .py(ui_rem(ct.metrics.row_pad_y))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .w(ui_rem(12.0))
                            .h(ui_rem(12.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb_to_hsla(rgb, 1.0))
                            .border_1()
                            .border_color(swatch_dot_border(rgb, theme)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(i18n.msg_shared(ThemesKey::SystemAccentDetected)),
                    ),
            )
            .child(
                Badge::new(rgb.to_hex(), ct)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .bordered(true)
                    .tone(if enabled { Tone::Accent } else { Tone::Neutral }),
            )
    } else {
        div()
            .w_full()
            .px(ui_rem(ct.metrics.row_pad_x))
            .py(ui_rem(ct.metrics.row_pad_y))
            .flex()
            .items_center()
            .gap(ui_rem(6.0))
            .child(StatusDot::from_tone(Tone::Neutral, ct).size(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(i18n.msg_shared(ThemesKey::SystemAccentUnavailable)),
            )
    };

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                format!("{id_prefix}-toggle"),
                i18n.msg_shared(ThemesKey::SystemAccentTitle),
                enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                ThemesMessage::SetUseSystemAccent(!enabled),
            )),
        )
        .child(status_row)
        .into_any_element()
}

/// Renders an inline status/error toast banner when `toast_message` is set.
pub fn render_toast_banner(
    toast: Option<&(String, bool)>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (message, is_error) = toast?;
    let (tone, icon) = if *is_error {
        (Tone::Danger, IconName::AlertCircle)
    } else {
        (Tone::Accent, IconName::Check)
    };

    Some(
        Banner::new("themes-toast-banner", message.clone(), &theme.components)
            .tone(tone)
            .icon(icon)
            .dismiss(
                IconName::Close,
                dispatch_msg(sink, ThemesMessage::ClearToast),
            )
            .dismiss_tooltip(i18n.msg_shared(CoreKey::CommonClose))
            .motion(motion)
            .into_any_element(),
    )
}

/// Builds macOS-style secondary sub-menu topics for the `Themes` tab.
#[must_use]
pub fn build_sub_sections(
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let i18n = view.i18n.as_ref();
    let registry = &shared.registry;
    let all_themes = registry.list();
    let builtin_count = all_themes.iter().filter(|t| t.builtin).count();
    let custom_count = all_themes.len().saturating_sub(builtin_count);
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let active_name = registry
        .get(active_theme_id)
        .map_or_else(|| view.theme.palette.name.clone(), |t| t.name.clone());

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_GALLERY,
            ThemesKey::SubGalleryTitle.key(),
            ThemesKey::SubGalleryDesc.key(),
        )
        .with_icon_path(IconName::Palette.asset_path())
        .with_badge(active_name, SettingsBadgeTone::Accent)
        .with_keywords([
            ThemesKey::FollowSystemTitle.key(),
            ThemesKey::SystemAccentTitle.key(),
            ThemesKey::AutoHighContrastTitle.key(),
            ThemesKey::FilterDark.key(),
            ThemesKey::FilterLight.key(),
            ThemesKey::FilterCustom.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_MANAGE,
            ThemesKey::SubManageTitle.key(),
            ThemesKey::SubManageDesc.key(),
        )
        .with_icon_path(IconName::FileInput.asset_path())
        .with_badge(
            i18n.fmt(ThemesKey::overview_totals(builtin_count, custom_count)),
            SettingsBadgeTone::Neutral,
        )
        .with_keywords([
            ThemesKey::SectionActiveTheme.key(),
            ThemesKey::SectionCommunityImport.key(),
            ThemesKey::BtnDuplicate.key(),
            ThemesKey::BtnCopyToml.key(),
            ThemesKey::BtnCopyJson.key(),
            ThemesKey::ImportBtnFile.key(),
            ".itermcolors",
        ]),
    ]
}

/// Renders the compact Level-1 status summary card above `Themes` sub-menu rows.
pub fn render_themes_overview_header(
    ui: &ThemesUiState,
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let registry = &shared.registry;
    let all_themes = registry.list();
    let builtin_count = all_themes.iter().filter(|t| t.builtin).count();
    let custom_count = all_themes.len().saturating_sub(builtin_count);
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let active_palette = registry.get(active_theme_id).unwrap_or(&theme.palette);

    let (tone_label, tone_badge) = if !active_palette.builtin {
        (i18n.msg_shared(ThemesKey::BadgeCustom), Tone::Accent)
    } else if active_palette.is_light {
        (i18n.msg_shared(ThemesKey::ToneLight), Tone::Neutral)
    } else {
        (i18n.msg_shared(ThemesKey::ToneDark), Tone::Neutral)
    };

    let follow_label = i18n.msg_shared(if shared.follow_system {
        ThemesKey::OverviewFollowSystemOn
    } else {
        ThemesKey::OverviewFollowSystemOff
    });
    let follow_tone = if shared.follow_system {
        Tone::Accent
    } else {
        Tone::Neutral
    };

    let detected_accent = view.system_accent.or(shared.system_accent);
    let (accent_label, accent_tone) = if shared.use_system_accent {
        if let Some(rgb) = detected_accent {
            let hex = rgb.to_hex();
            (
                i18n.fmt_shared(ThemesKey::overview_accent_on_hex(hex.as_str())),
                Tone::Accent,
            )
        } else {
            (i18n.msg_shared(ThemesKey::OverviewAccentOn), Tone::Accent)
        }
    } else {
        (i18n.msg_shared(ThemesKey::OverviewAccentOff), Tone::Neutral)
    };

    let c = &active_palette.colors;
    let swatches = [
        c.term_bg,
        c.surface,
        c.accent,
        active_palette.ansi.red,
        active_palette.ansi.green,
        active_palette.ansi.yellow,
        active_palette.ansi.magenta,
    ];
    let mut swatch_bar = div()
        .w_full()
        .h(ui_rem(8.0))
        .rounded(ui_rem(ct.radius_xs))
        .overflow_hidden()
        .border_1()
        .border_color(ct.border_overlay)
        .flex();
    for sw in swatches {
        swatch_bar = swatch_bar.child(div().flex_1().h_full().bg(rgb_to_hsla(sw, 1.0)));
    }

    let card = Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(12.0)
        .gap(8.0)
        .motion(motion)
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
                        .child(render_icon(IconName::Palette, 15.0, ct.accent))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(active_palette.name.clone()),
                        ),
                )
                .child(
                    Badge::new(tone_label, ct)
                        .tone(tone_badge)
                        .size(ControlSize::Sm),
                ),
        )
        .child(swatch_bar)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(follow_label, ct)
                        .tone(follow_tone)
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(accent_label, ct)
                        .tone(accent_tone)
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        i18n.fmt_shared(ThemesKey::overview_totals(builtin_count, custom_count)),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                ),
        );

    let mut root = div().w_full().flex().flex_col().gap(ui_rem(8.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), i18n, theme, motion, sink)
    {
        root = root.child(banner);
    }
    root.child(card).into_any_element()
}

/// Renders a single drilled-in sub-section of the `Themes` tab in Sub-Menu mode.
pub fn render_themes_sub_section(
    sub_section_id: &str,
    ui: &ThemesUiState,
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();

    let mut root = div().w_full().flex().flex_col().gap(ui_rem(12.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), i18n, theme, motion, sink)
    {
        root = root.child(banner);
    }

    match sub_section_id {
        SUB_GALLERY => {
            let all_themes = shared.registry.list();
            let follow_system_section =
                render_follow_system_section(shared, &all_themes, view, motion, sink);
            let (filter_control, grid) =
                render_gallery_controls(ui, shared, &all_themes, view, sink);
            root.child(follow_system_section)
                .child(Divider::horizontal(ct))
                .child(filter_control)
                .child(grid)
                .into_any_element()
        }
        SUB_MANAGE => {
            let active_actions = render_active_theme_actions_section(shared, view, sink);
            let community_import = render_community_import_section(ui, i18n, theme, motion, sink);
            root.child(active_actions)
                .child(Divider::horizontal(ct))
                .child(community_import)
                .into_any_element()
        }
        _ => render_themes_tab(ui, shared, view, sink),
    }
}

/// Renders the `Themes` Preferences tab contributed by `pawsh.themes`.
pub fn render_themes_tab(
    ui: &ThemesUiState,
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let all_themes = shared.registry.list();

    let follow_system_section =
        render_follow_system_section(shared, &all_themes, view, motion, sink);
    let (filter_control, grid) = render_gallery_controls(ui, shared, &all_themes, view, sink);
    let active_actions = render_active_theme_actions_section(shared, view, sink);
    let community_import_section = render_community_import_section(ui, i18n, theme, motion, sink);

    let mut root = div().w_full().flex().flex_col().gap(ui_rem(12.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), i18n, theme, motion, sink)
    {
        root = root.child(banner);
    }

    root.child(follow_system_section)
        .child(Divider::horizontal(ct))
        .child(filter_control)
        .child(grid)
        .child(Divider::horizontal(ct))
        .child(active_actions)
        .child(Divider::horizontal(ct))
        .child(community_import_section)
        .into_any_element()
}

fn render_gallery_controls(
    ui: &ThemesUiState,
    shared: &ThemesSharedState,
    all_themes: &[&ThemePalette],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> (AnyElement, AnyElement) {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let filtered: Vec<&ThemePalette> = all_themes
        .iter()
        .copied()
        .filter(|t| ui.theme_filter.matches(t))
        .collect();

    let mut active_filter_idx = 0usize;
    let filter_items: Vec<SegmentedItem> = ThemeFilter::ALL
        .iter()
        .enumerate()
        .map(|(idx, &filter)| {
            if ui.theme_filter == filter {
                active_filter_idx = idx;
            }
            let count = all_themes.iter().filter(|t| filter.matches(t)).count();
            let label = if filter == ThemeFilter::All {
                i18n.fmt_shared(ThemesKey::filter_all(count))
            } else {
                i18n.msg_shared(filter.key())
            };
            let mut item = SegmentedItem::new(label)
                .on_select(dispatch_msg(sink, ThemesMessage::SetThemeFilter(filter)));
            if filter == ThemeFilter::HighContrast {
                item = item.tooltip(i18n.msg_shared(ThemesKey::FilterHighContrastTooltip));
            }
            item
        })
        .collect();

    let filter_control = SegmentedControl::new(
        "theme-filter-segmented",
        filter_items,
        active_filter_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .into_any_element();

    let grid: AnyElement = if filtered.is_empty() {
        let empty_dup_id = active_theme_id.to_string();
        Card::new(ct)
            .padding(4.0)
            .motion(motion)
            .child(
                EmptyState::new(i18n.msg_shared(ThemesKey::EmptyCustomTitle), ct)
                    .icon(IconName::Palette)
                    .action(
                        i18n.msg_shared(ThemesKey::EmptyCustomAction),
                        dispatch_msg(sink, ThemesMessage::DuplicateTheme(empty_dup_id)),
                    )
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let filtered_rc: Rc<[ThemePalette]> =
            filtered.into_iter().cloned().collect::<Vec<_>>().into();
        let row_count = filtered_rc.len().div_ceil(2);
        let active_id_rc: Rc<str> = Rc::from(active_theme_id);
        let i18n_clone = i18n.clone();
        let theme_arc = Arc::clone(view.theme);
        let sink_rc = Rc::clone(sink);

        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .child(
                VirtualList::uniform_measured_item(
                    "themes-tab-gallery-grid",
                    row_count,
                    move |row_idx, _, _| {
                        let start = row_idx * 2;
                        let end = (start + 2).min(filtered_rc.len());
                        let mut row = CardRow::new().gap(8.0);
                        for (col_idx, preset) in filtered_rc[start..end].iter().enumerate() {
                            let card_idx = start + col_idx;
                            let is_active = preset.id.as_str() == active_id_rc.as_ref();
                            row = row.child(render_theme_card(
                                card_idx,
                                preset,
                                is_active,
                                &i18n_clone,
                                theme_arc.as_ref(),
                                motion,
                                &sink_rc,
                            ));
                        }
                        if end - start == 1 {
                            row = row.child(div().w_full());
                        }
                        row.into_any_element()
                    },
                )
                .row_gap(ui_rem(8.0))
                .sizing_behavior(ListSizingBehavior::Infer)
                .motion(motion)
                .w_full()
                .max_h(ui_rem(420.0)),
            )
            .into_any_element()
    };

    (filter_control, grid)
}

fn render_active_theme_actions_section(
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let i18n = view.i18n.as_ref();
    let registry = &shared.registry;
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);

    let active_id_dup = active_theme_id.to_string();
    let active_id_reset = active_theme_id.to_string();
    let is_custom_active = !ThemeRegistry::is_builtin_id(active_theme_id);
    let is_modified_builtin = registry.is_modified_builtin(active_theme_id);
    let can_reset = is_custom_active || is_modified_builtin || shared.use_system_accent;
    let active_theme_name = registry
        .get(active_theme_id)
        .map_or_else(|| theme.palette.name.clone(), |t| t.name.clone());
    let reset_label = if is_custom_active {
        i18n.msg_shared(CoreKey::CommonDelete)
    } else {
        i18n.msg_shared(CoreKey::CommonReset)
    };
    let reset_icon = if is_custom_active {
        IconName::Trash
    } else {
        IconName::RotateCcw
    };
    let reset_variant = if is_custom_active {
        ButtonVariant::DangerOutline
    } else {
        ButtonVariant::Secondary
    };

    let actions_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "theme-btn-duplicate",
                i18n.msg_shared(ThemesKey::BtnDuplicate),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                ThemesMessage::DuplicateTheme(active_id_dup),
            )),
        )
        .child(
            Button::new("theme-btn-reset", reset_label, ct)
                .variant(reset_variant)
                .size(ControlSize::Sm)
                .icon(reset_icon)
                .disabled(!can_reset)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::ResetTheme(active_id_reset),
                )),
        )
        .child(
            Button::new(
                "theme-btn-export-toml",
                i18n.msg_shared(ThemesKey::BtnCopyToml),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileOutput)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ExportActiveThemeToml)),
        )
        .child(
            Button::new(
                "theme-btn-export-json",
                i18n.msg_shared(ThemesKey::BtnCopyJson),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileOutput)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ExportActiveThemeJson)),
        )
        .child(
            Button::new("theme-btn-import", i18n.msg_shared(ThemesKey::BtnPaste), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Download)
                .motion(motion)
                .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard)),
        );

    let mut active_header = SectionHeader::new(i18n.msg_shared(ThemesKey::SectionActiveTheme), ct)
        .trailing(active_theme_name);
    if is_custom_active {
        active_header = active_header
            .badge(Badge::new(i18n.msg_shared(CoreKey::CommonCustom), ct).tone(Tone::Accent));
    } else if is_modified_builtin {
        active_header = active_header
            .badge(Badge::new(i18n.msg_shared(ThemesKey::BadgeModified), ct).tone(Tone::Warning));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(active_header)
        .child(actions_row)
        .into_any_element()
}

fn render_community_import_section(
    ui: &ThemesUiState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let mut format_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(5.0));
    for (idx, &fmt) in ThemeImportFormat::SELECTABLE.iter().enumerate() {
        let active = ui.import_format == fmt;
        format_chips = format_chips.child(
            Chip::new(
                format!("theme-import-fmt-{idx}"),
                i18n.msg_shared(fmt.key()),
                ct,
            )
            .active(active)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::SetImportFormat(fmt))),
        );
    }

    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);
    let path_input = TextInput::from_state("theme-import-path-input", &ui.import_path_input, ct)
        .placeholder(i18n.msg_shared(ThemesKey::ImportPathPlaceholder))
        .focused(ui.import_path_focused)
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(sink, ThemesMessage::SetImportPathFocus(true)))
        .on_clear(dispatch_msg(sink, ThemesMessage::ClearImportPath))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(ThemesMessage::SetImportPathSelection { anchor, cursor }),
                window,
                cx,
            );
        });

    let path_row = pawsh_ui::browse_file_input_row(
        "theme-import-path",
        path_input,
        None,
        i18n,
        ct,
        move |chosen, window, cx| {
            browse_sink(
                ACTIONS.message(ThemesMessage::SetImportPath(chosen)),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .motion(motion);

    let buttons_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "theme-import-file-btn",
                i18n.msg_shared(ThemesKey::ImportBtnFile),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::FileInput)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromFileInput)),
        )
        .child(
            Button::new(
                "theme-import-clip-btn",
                i18n.msg_shared(ThemesKey::ImportBtnClipboard),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::ClipboardPaste)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard)),
        );

    let mut card = Card::new(ct)
        .padding(10.0)
        .gap(8.0)
        .motion(motion)
        .child(format_chips)
        .child(path_row)
        .child(buttons_row);

    if let Some(ref fb) = ui.last_import_feedback {
        let fmt_label = i18n.msg(fb.detected_format.key());
        let term_s = format!("{:.1}", fb.terminal_contrast);
        let ui_s = format!("{:.1}", fb.ui_contrast);
        let summary = i18n.fmt_shared(ThemesKey::import_detected_summary(
            fmt_label.as_str(),
            term_s.as_str(),
            ui_s.as_str(),
        ));

        let has_warnings = !fb.warnings.is_empty();
        card = card.child(
            Banner::new("theme-import-summary-banner", summary, ct)
                .tone(if has_warnings {
                    Tone::Warning
                } else {
                    Tone::Success
                })
                .icon(if has_warnings {
                    IconName::AlertTriangle
                } else {
                    IconName::Check
                })
                .dismiss(
                    IconName::Close,
                    dispatch_msg(sink, ThemesMessage::ClearImportFeedback),
                )
                .dismiss_tooltip(i18n.msg_shared(CoreKey::CommonClose))
                .motion(motion),
        );

        if fb.adjusted_slots_count > 0 {
            card = card.child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child(
                        i18n.fmt_shared(ThemesKey::import_adjusted_slots(fb.adjusted_slots_count)),
                    ),
            );
        }

        for (w_idx, warn) in fb.warnings.iter().enumerate() {
            let warn_text = match warn {
                ContrastWarningKind::LowTerminalContrast { ratio } => {
                    let r_s = format!("{ratio:.1}");
                    i18n.fmt_shared(ThemesKey::import_warning_low_term(r_s.as_str()))
                }
                ContrastWarningKind::LowUiContrast { ratio } => {
                    let r_s = format!("{ratio:.1}");
                    i18n.fmt_shared(ThemesKey::import_warning_low_ui(r_s.as_str()))
                }
            };
            card = card.child(
                Banner::new(format!("theme-import-warn-{w_idx}"), warn_text, ct)
                    .tone(Tone::Warning)
                    .icon(IconName::AlertTriangle)
                    .motion(motion),
            );
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            SectionHeader::new(i18n.msg_shared(ThemesKey::SectionCommunityImport), ct)
                .icon(IconName::FileInput),
        )
        .child(card)
        .into_any_element()
}

fn render_follow_system_section(
    shared: &ThemesSharedState,
    all_themes: &[&ThemePalette],
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let i18n = view.i18n.as_ref();
    let tone_label = i18n.msg(match view.system_tone {
        ThemeTone::Light => ThemesKey::ToneLight,
        ThemeTone::Dark => ThemesKey::ToneDark,
    });

    let mut header = SectionHeader::new(i18n.msg_shared(ThemesKey::FollowSystemSection), ct);
    if shared.follow_system {
        header = header
            .trailing(i18n.fmt_shared(ThemesKey::follow_system_active_hint(tone_label.as_str())));
    }

    let mut follow_group = SettingsGroup::new(ct).motion(motion).child(
        ToggleRow::new(
            "theme-toggle-follow-system",
            i18n.msg_shared(ThemesKey::FollowSystemTitle),
            shared.follow_system,
            ct,
        )
        .group_position(if shared.follow_system {
            GroupRowPosition::First
        } else {
            GroupRowPosition::Only
        })
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            ThemesMessage::SetFollowSystem(!shared.follow_system),
        )),
    );

    if shared.follow_system {
        let light_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| t.is_light).collect();
        let dark_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| !t.is_light).collect();

        let mut light_swatches = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for (idx, preset) in light_themes.iter().enumerate() {
            let is_selected = preset.id == shared.light_theme_id;
            light_swatches = light_swatches.child(
                SwatchPill::new(
                    format!("follow-light-{idx}"),
                    rgb_to_hsla(preset.colors.accent, 1.0),
                    is_selected,
                    ct,
                )
                .label(preset.name.clone())
                .max_width(152.0)
                .tooltip(preset.name.clone())
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::SetLightTheme(preset.id.clone()),
                )),
            );
        }

        let mut dark_swatches = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for (idx, preset) in dark_themes.iter().enumerate() {
            let is_selected = preset.id == shared.dark_theme_id;
            dark_swatches = dark_swatches.child(
                SwatchPill::new(
                    format!("follow-dark-{idx}"),
                    rgb_to_hsla(preset.colors.accent, 1.0),
                    is_selected,
                    ct,
                )
                .label(preset.name.clone())
                .max_width(152.0)
                .tooltip(preset.name.clone())
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::SetDarkTheme(preset.id.clone()),
                )),
            );
        }

        follow_group = follow_group.child(
            div()
                .w_full()
                .px(ui_rem(ct.metrics.row_pad_x))
                .py(ui_rem(ct.metrics.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(5.0))
                        .child(SectionHeader::new(
                            i18n.msg_shared(ThemesKey::FollowSystemLightTheme),
                            ct,
                        ))
                        .child(light_swatches),
                )
                .child(Divider::horizontal(ct))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(5.0))
                        .child(SectionHeader::new(
                            i18n.msg_shared(ThemesKey::FollowSystemDarkTheme),
                            ct,
                        ))
                        .child(dark_swatches),
                ),
        );
    }

    let detected_accent = view.system_accent.or(shared.system_accent);
    let hc_section = render_auto_high_contrast_card(shared, all_themes, view, motion, sink);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(follow_group)
        .child(hc_section)
        .child(render_system_accent_card(
            "themes-system-accent",
            shared.use_system_accent,
            detected_accent,
            i18n,
            theme,
            motion,
            sink,
        ))
        .into_any_element()
}

fn render_auto_high_contrast_card(
    shared: &ThemesSharedState,
    all_themes: &[&ThemePalette],
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let i18n = view.i18n.as_ref();
    let hc_state = shared.system_high_contrast;
    let hc_tone_label = i18n.msg(match hc_state.effective_tone(view.system_tone) {
        ThemeTone::Light => ThemesKey::ToneLight,
        ThemeTone::Dark => ThemesKey::ToneDark,
    });
    let status_text = if hc_state.active {
        i18n.fmt_shared(ThemesKey::hc_detected_active(hc_tone_label.as_str()))
    } else {
        i18n.msg_shared(ThemesKey::AutoHighContrastDetectedInactive)
    };

    let status_row = div()
        .w_full()
        .px(ui_rem(ct.metrics.row_pad_x))
        .py(ui_rem(ct.metrics.row_pad_y))
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    StatusDot::from_tone(
                        if hc_state.active {
                            Tone::Success
                        } else {
                            Tone::Neutral
                        },
                        ct,
                    )
                    .size(8.0),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(status_text),
                ),
        )
        .child(
            Badge::new(
                i18n.msg_shared(if hc_state.active {
                    ThemesKey::BadgeActive
                } else {
                    ThemesKey::BadgeInactive
                }),
                ct,
            )
            .size(ControlSize::Sm)
            .bordered(true)
            .tone(if hc_state.active {
                Tone::Success
            } else {
                Tone::Neutral
            }),
        );

    let mut group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "theme-toggle-auto-high-contrast",
                i18n.msg_shared(ThemesKey::AutoHighContrastTitle),
                shared.auto_high_contrast,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                ThemesMessage::SetAutoHighContrast(!shared.auto_high_contrast),
            )),
        )
        .child(status_row);

    if shared.auto_high_contrast {
        let hc_dark: Vec<&ThemePalette> = all_themes
            .iter()
            .copied()
            .filter(|t| t.high_contrast && !t.is_light)
            .collect();
        let hc_light: Vec<&ThemePalette> = all_themes
            .iter()
            .copied()
            .filter(|t| t.high_contrast && t.is_light)
            .collect();

        if !hc_dark.is_empty() || !hc_light.is_empty() {
            let mut dark_swatches = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(5.0));
            for (idx, preset) in hc_dark.iter().enumerate() {
                let is_selected = preset.id == shared.high_contrast_dark_theme_id;
                dark_swatches = dark_swatches.child(
                    SwatchPill::new(
                        format!("hc-dark-{idx}"),
                        rgb_to_hsla(preset.colors.accent, 1.0),
                        is_selected,
                        ct,
                    )
                    .label(preset.name.clone())
                    .max_width(164.0)
                    .tooltip(preset.name.clone())
                    .check_icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        ThemesMessage::SetHighContrastDarkTheme(preset.id.clone()),
                    )),
                );
            }

            let mut light_swatches = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(5.0));
            for (idx, preset) in hc_light.iter().enumerate() {
                let is_selected = preset.id == shared.high_contrast_light_theme_id;
                light_swatches = light_swatches.child(
                    SwatchPill::new(
                        format!("hc-light-{idx}"),
                        rgb_to_hsla(preset.colors.accent, 1.0),
                        is_selected,
                        ct,
                    )
                    .label(preset.name.clone())
                    .max_width(164.0)
                    .tooltip(preset.name.clone())
                    .check_icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        ThemesMessage::SetHighContrastLightTheme(preset.id.clone()),
                    )),
                );
            }

            let mut pair_col = div()
                .w_full()
                .px(ui_rem(ct.metrics.row_pad_x))
                .py(ui_rem(ct.metrics.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(8.0));
            if !hc_dark.is_empty() {
                pair_col = pair_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(5.0))
                        .child(SectionHeader::new(
                            i18n.msg_shared(ThemesKey::AutoHighContrastDarkTheme),
                            ct,
                        ))
                        .child(dark_swatches),
                );
            }
            if !hc_dark.is_empty() && !hc_light.is_empty() {
                pair_col = pair_col.child(Divider::horizontal(ct));
            }
            if !hc_light.is_empty() {
                pair_col = pair_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(5.0))
                        .child(SectionHeader::new(
                            i18n.msg_shared(ThemesKey::AutoHighContrastLightTheme),
                            ct,
                        ))
                        .child(light_swatches),
                );
            }
            group = group.child(pair_col);
        }
    }

    group.into_any_element()
}

/// Renders a theme card with animated [`SelectableCard`], check badge, and 7-swatch strip.
fn render_theme_card(
    card_idx: usize,
    preset: &ThemePalette,
    is_active: bool,
    i18n: &I18nSnapshot,
    app_theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &app_theme.components;
    let sink_click = Rc::clone(sink);
    let preset_id = preset.id.clone();
    let c = &preset.colors;

    let swatches = [
        c.term_bg,
        c.surface,
        c.accent,
        preset.ansi.red,
        preset.ansi.green,
        preset.ansi.yellow,
        preset.ansi.magenta,
    ];
    let mut swatch_bar = div()
        .w_full()
        .h(ui_rem(14.0))
        .rounded(ui_rem(ct.radius_xs))
        .overflow_hidden()
        .border_1()
        .border_color(ct.border_overlay)
        .flex();
    for sw in swatches {
        swatch_bar = swatch_bar.child(div().flex_1().h_full().bg(rgb_to_hsla(sw, 1.0)));
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "opacity percentage is clamped to 0.0..=100.0 before rounding to u32"
    )]
    let pct = (preset.default_window_opacity.clamp(0.0, 1.0) * 100.0).round() as u32;
    let meta_caption = if !preset.builtin {
        i18n.fmt_shared(ThemesKey::meta_custom(pct))
    } else if preset.high_contrast && preset.is_light {
        i18n.msg_shared(ThemesKey::MetaHcLight)
    } else if preset.high_contrast {
        i18n.msg_shared(ThemesKey::MetaHcDark)
    } else if preset.is_light {
        i18n.fmt_shared(ThemesKey::meta_light(pct))
    } else {
        i18n.fmt_shared(ThemesKey::meta_dark(pct))
    };

    SelectableCard::new(("theme-card", card_idx), is_active, ct)
        .padding(10.0)
        .fill_height(true)
        .compact_check(true)
        .check_icon(IconName::Check)
        .motion(motion)
        .on_click(move |window, cx| {
            sink_click(
                ACTIONS.message(ThemesMessage::SelectTheme(preset_id.clone())),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_1()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .pr(ui_rem(24.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(1.5))
                        .child(
                            div()
                                .w_full()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .items_center()
                                .gap(ui_rem(5.0))
                                .child(
                                    div()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(12.5))
                                        .font_weight(if is_active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(app_theme.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(preset.name.clone()),
                                )
                                .child(if preset.high_contrast {
                                    Badge::new(i18n.msg_shared(ThemesKey::BadgeHighContrast), ct)
                                        .size(ControlSize::Xs)
                                        .tone(Tone::Accent)
                                        .bordered(true)
                                        .into_any_element()
                                } else {
                                    div().into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(10.5))
                                .text_color(app_theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(meta_caption),
                        ),
                )
                .child(swatch_bar),
        )
        .into_any_element()
}
