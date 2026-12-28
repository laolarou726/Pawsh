//! Preferences → About / Advanced: Settings Export (`.zip`), Validated Import with Preview Diff
//! Modal, and Reset All Settings Confirmation Modal (`P6.4`).
//!
//! Compatible with `DensityMetrics`, `ui_rem`, all 4 High-Contrast themes, `en` + `zh-CN`,
//! keyboard focus rings, and `--no-default-features` pure-Core builds.

use crate::i18n::AppSettingsKey;
use crate::workbench::a11y::{
    A11Y_NODE_SETTINGS_IMPORT_APPLY, A11Y_NODE_SETTINGS_IMPORT_CANCEL,
    A11Y_NODE_SETTINGS_RESET_CANCEL, A11Y_NODE_SETTINGS_RESET_CONFIRM,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    AcrylicBackdrop, AcrylicSurfaceKind, BackdropQualityTier, Badge, Button, ButtonVariant, Card,
    ControlSize, Divider, IconButton, SectionHeader, Tone,
};
use pawsh_config::{
    BundleWarning, CURRENT_CONFIG_VERSION, DiffChangeKind, FileChangeKind, ImportBundlePreview,
};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{I18nUiExt, ViewportScaleMetrics, WhenExt, ui_rem};
use std::path::Path;
use std::rc::Rc;

/// Interactive actions emitted by the Backup & Reset controls and confirmation/preview modals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreSettingsBundleAction {
    ExportSettings,
    ImportSettings,
    ConfirmImport,
    CancelImport,
    RequestResetAll,
    ConfirmResetAll,
    CancelResetAll,
}

pub type CoreSettingsBundleCallback = Rc<dyn Fn(CoreSettingsBundleAction, &mut Window, &mut App)>;

/// Inline feedback banner displayed in Preferences → About / Backup & Reset after an export,
/// import, or reset attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsBundleStatusBanner {
    pub tone: Tone,
    pub message: String,
}

/// UI state owned by `PawshWorkbench` for Settings Export / Import Preview / Reset All Settings.
#[derive(Clone, Debug, Default)]
pub struct CoreSettingsBundleUiState {
    pub busy: bool,
    pub status_banner: Option<SettingsBundleStatusBanner>,
    pub import_preview: Option<ImportBundlePreview>,
    pub reset_confirm_open: bool,
}

impl CoreSettingsBundleUiState {
    /// Returns `true` when either the Import Preview modal or Reset Confirmation modal is open.
    #[inline]
    #[must_use]
    pub const fn has_blocking_modal(&self) -> bool {
        self.import_preview.is_some() || self.reset_confirm_open
    }
}

/// Renders the **Backup & Reset** section inside Preferences → About (`en` + `zh-CN`).
pub fn render_settings_bundle_section(
    ui_state: &CoreSettingsBundleUiState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreSettingsBundleCallback,
) -> AnyElement {
    let comp = &theme.components;
    let header = SectionHeader::new(
        i18n.msg_shared(AppSettingsKey::AboutSettingsBundleSection),
        comp,
    )
    .icon(IconName::Download)
    .badge(
        Badge::new(format!("v{CURRENT_CONFIG_VERSION}"), comp)
            .tone(Tone::Neutral)
            .monospace(true)
            .size(ControlSize::Xs),
    );

    let cb_export = on_action.clone();
    let cb_import = on_action.clone();
    let cb_reset = on_action.clone();

    let actions_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(8.0))
        .child(
            Button::new(
                "about-settings-export-btn",
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleExport),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .disabled(ui_state.busy)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_export(CoreSettingsBundleAction::ExportSettings, window, cx);
            }),
        )
        .child(
            Button::new(
                "about-settings-import-btn",
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImport),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FolderOpen)
            .disabled(ui_state.busy)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_import(CoreSettingsBundleAction::ImportSettings, window, cx);
            }),
        )
        .child(
            Button::new(
                "about-settings-reset-btn",
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleReset),
                comp,
            )
            .variant(ButtonVariant::DangerOutline)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .disabled(ui_state.busy)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreSettingsBundleAction::RequestResetAll, window, cx);
            }),
        );

    let mut card = Card::new(comp)
        .padding(12.0)
        .gap(10.0)
        .motion(*motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(3.0))
                .child(
                    div()
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(AppSettingsKey::AboutSettingsBundleTitle)),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .text_color(theme.text_muted)
                        .child(i18n.msg_shared(AppSettingsKey::AboutSettingsBundleDesc)),
                ),
        )
        .child(actions_row);

    if let Some(ref banner) = ui_state.status_banner {
        let (bg, fg, border) = comp.tone_colors(banner.tone);
        let icon = match banner.tone {
            Tone::Success => IconName::Check,
            Tone::Danger | Tone::Warning => IconName::AlertTriangle,
            _ => IconName::FileText,
        };
        card = card.child(
            div()
                .id("about-settings-bundle-status")
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(10.0))
                .py(ui_rem(7.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_start()
                .gap(ui_rem(7.0))
                .child(
                    div()
                        .pt(ui_rem(1.0))
                        .flex_shrink_0()
                        .child(render_icon(icon, ICON_SM, fg)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(fg)
                        .child(banner.message.clone()),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(card)
        .into_any_element()
}

/// Bundled render properties for [`render_settings_import_preview_modal`].
pub struct SettingsImportPreviewModalProps<'a> {
    pub preview: &'a ImportBundlePreview,
    pub busy: bool,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub viewport_metrics: ViewportScaleMetrics,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the blocking **Import Settings Preview Diff** modal (`en` + `zh-CN`) showing exact
/// per-file & per-key additions, changes, removals, and validation warnings before applying.
pub fn render_settings_import_preview_modal(
    props: &SettingsImportPreviewModalProps<'_>,
    on_action: &CoreSettingsBundleCallback,
) -> AnyElement {
    let theme = props.theme;
    let comp = &theme.components;
    let i18n = props.i18n;
    let motion = props.motion;
    let preview = props.preview;
    let scale = props.viewport_metrics.scale;

    let modal_w = if props.viewport_metrics.has_valid_width() {
        let vw = props.viewport_metrics.viewport_width_px();
        (vw - 48.0)
            .clamp(scale.to_px_f32(420.0), scale.to_px_f32(620.0))
            .min((vw - 20.0).max(300.0))
    } else {
        scale.to_px_f32(580.0)
    };
    let modal_max_h = if props.viewport_metrics.has_valid_height() {
        let vh = props.viewport_metrics.viewport_height_px();
        (vh - 56.0)
            .clamp(scale.to_px_f32(320.0), scale.to_px_f32(600.0))
            .min((vh - 20.0).max(220.0))
    } else {
        scale.to_px_f32(540.0)
    };

    let title = i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalTitle);
    let meta_text = i18n.fmt_shared(AppSettingsKey::about_settings_bundle_import_modal_meta(
        preview.manifest.pawsh_version.as_str(),
        preview.manifest.exported_at_utc.as_str(),
    ));

    let cb_close = on_action.clone();
    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(16.0))
        .py(ui_rem(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(10.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(7.0))
                        .child(render_icon(IconName::FolderOpen, ICON_SM, theme.accent))
                        .child(
                            div()
                                .text_size(ui_rem(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(title.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(meta_text),
                ),
        )
        .child(
            IconButton::new("settings-import-preview-close", IconName::Close, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(26.0)
                .icon_size(ICON_TOOLBAR)
                .disabled(props.busy)
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_close(CoreSettingsBundleAction::CancelImport, window, cx);
                }),
        );

    let mut body_col = div()
        .id("settings-import-preview-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(ui_rem(16.0))
        .py(ui_rem(12.0))
        .flex()
        .flex_col()
        .gap(ui_rem(12.0));

    // Warnings (unknown keys, migration, future version, redacted secrets)
    for (idx, warning) in preview.warnings.iter().enumerate() {
        let (warn_bg, warn_fg, warn_border) = comp.tone_colors(Tone::Warning);
        let warn_msg: SharedString = match warning {
            BundleWarning::UnknownKeys(uk) => {
                let (keys, rem) = uk.preview_keys(4);
                let formatted = if rem > 0 {
                    format!("{keys} (+{rem})")
                } else {
                    keys
                };
                i18n.fmt_shared(
                    AppSettingsKey::about_settings_bundle_import_warning_unknown(
                        uk.total_count,
                        formatted.as_str(),
                    ),
                )
            }
            BundleWarning::WillMigrateConfig {
                from_version,
                to_version,
            } => i18n.fmt_shared(
                AppSettingsKey::about_settings_bundle_import_warning_migration(
                    *from_version,
                    *to_version,
                ),
            ),
            BundleWarning::FutureConfigVersion {
                file_version,
                supported_version,
            } => i18n.fmt_shared(AppSettingsKey::about_settings_bundle_import_warning_future(
                *file_version,
                *supported_version,
            )),
            BundleWarning::ContainsRedactedPlaceholders { count } => i18n
                .fmt_shared(AppSettingsKey::about_settings_bundle_import_warning_redacted(*count)),
        };
        body_col = body_col.child(
            div()
                .id(("settings-import-warn", idx))
                .w_full()
                .px(ui_rem(10.0))
                .py(ui_rem(7.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(warn_bg)
                .border_1()
                .border_color(warn_border)
                .flex()
                .items_start()
                .gap(ui_rem(7.0))
                .child(div().pt(ui_rem(1.0)).flex_shrink_0().child(render_icon(
                    IconName::AlertTriangle,
                    ICON_SM,
                    warn_fg,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(warn_fg)
                        .child(warn_msg),
                ),
        );
    }

    // Per-file summary section
    let mut files_list = div()
        .w_full()
        .rounded(ui_rem(comp.radius_sm))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col();
    for (idx, f) in preview.file_diffs.iter().enumerate() {
        let (tone, badge_label) = match f.change {
            FileChangeKind::Added => (
                Tone::Success,
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalFileAdded),
            ),
            FileChangeKind::Modified => (
                Tone::Warning,
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalFileModified),
            ),
            FileChangeKind::Unchanged => (
                Tone::Neutral,
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalFileUnchanged),
            ),
        };
        if idx > 0 {
            files_list = files_list.child(Divider::horizontal(comp));
        }
        files_list = files_list.child(
            div()
                .w_full()
                .px(ui_rem(10.0))
                .py(ui_rem(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(f.path.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text_muted)
                                .child(pawsh_core::format_bytes(f.after_bytes as u64)),
                        )
                        .child(
                            Badge::new(badge_label, comp)
                                .tone(tone)
                                .size(ControlSize::Xs),
                        ),
                ),
        );
    }

    body_col = body_col.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(SectionHeader::new(
                i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalFilesHeading),
                comp,
            ))
            .child(files_list),
    );

    // Config key-level diff section
    let (added_cnt, changed_cnt, removed_cnt) = preview.config_diff_counts();
    let mut changes_header = SectionHeader::new(
        i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalChangesHeading),
        comp,
    );
    if !preview.config_diffs.is_empty() {
        changes_header = changes_header.badge(
            Badge::new(format!("+{added_cnt} ~{changed_cnt} -{removed_cnt}"), comp)
                .tone(Tone::Accent)
                .monospace(true)
                .size(ControlSize::Xs),
        );
    }

    let changes_body: AnyElement = if preview.config_diffs.is_empty() {
        div()
            .w_full()
            .px(ui_rem(10.0))
            .py(ui_rem(8.0))
            .rounded(ui_rem(comp.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .text_size(ui_rem(11.5))
            .text_color(theme.text_muted)
            .child(i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalNoChanges))
            .into_any_element()
    } else {
        let mut diff_list = div()
            .w_full()
            .rounded(ui_rem(comp.radius_sm))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col();
        for (idx, d) in preview.config_diffs.iter().take(60).enumerate() {
            if idx > 0 {
                diff_list = diff_list.child(Divider::horizontal(comp));
            }
            let (tone, kind_label) = match d.change {
                DiffChangeKind::Added => (
                    Tone::Success,
                    i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalDiffAdded),
                ),
                DiffChangeKind::Changed => (
                    Tone::Warning,
                    i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalDiffChanged),
                ),
                DiffChangeKind::Removed => (
                    Tone::Danger,
                    i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalDiffRemoved),
                ),
            };
            let detail_line = match (&d.before, &d.after) {
                (Some(before), Some(after)) => format!("{before} → {after}"),
                (None, Some(after)) => format!("+ {after}"),
                (Some(before), None) => format!("- {before}"),
                (None, None) => String::new(),
            };
            diff_list = diff_list.child(
                div()
                    .w_full()
                    .px(ui_rem(10.0))
                    .py(ui_rem(6.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(2.0))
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
                                    .text_size(ui_rem(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(d.key_path.clone()),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Badge::new(kind_label, comp)
                                        .tone(tone)
                                        .size(ControlSize::Xs),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(detail_line),
                    ),
            );
        }
        diff_list.into_any_element()
    };

    body_col = body_col.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(changes_header)
            .child(changes_body),
    );

    let cancel_label = i18n.msg_shared(CoreKey::ActionCancel);
    let apply_label = i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalApply);
    let cb_cancel = on_action.clone();
    let cb_apply = on_action.clone();

    let footer = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(16.0))
        .py(ui_rem(11.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::AboutSettingsBundleImportModalBackupNote)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(ui_rem(8.0))
                .child(
                    Button::new("settings-import-cancel-btn", cancel_label.clone(), comp)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .disabled(props.busy)
                        .a11y_label(cancel_label)
                        .focus_ring(
                            props.focused_a11y_node == Some(A11Y_NODE_SETTINGS_IMPORT_CANCEL),
                        )
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cb_cancel(CoreSettingsBundleAction::CancelImport, window, cx);
                        }),
                )
                .child(
                    Button::new("settings-import-apply-btn", apply_label.clone(), comp)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Check)
                        .disabled(props.busy)
                        .a11y_label(apply_label)
                        .focus_ring(
                            props.focused_a11y_node == Some(A11Y_NODE_SETTINGS_IMPORT_APPLY),
                        )
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cb_apply(CoreSettingsBundleAction::ConfirmImport, window, cx);
                        }),
                ),
        );

    let card = div()
        .id("pawsh-settings-import-preview-modal")
        .debug_selector(|| "pawsh-settings-import-preview-modal".to_string())
        .role(gpui_kit::Role::Dialog)
        .aria_label(title)
        .relative()
        .w(px(modal_w))
        .max_h(px(modal_max_h))
        .rounded(ui_rem(comp.radius_lg))
        .when(!comp.acrylic_blur, |d| d.bg(theme.modal_bg))
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(comp.modal_shadow(&motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_color(theme.text)
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, comp)
                .quality_tier(BackdropQualityTier::from_policy(
                    &motion,
                    theme.palette.high_contrast,
                ))
                .radius(comp.radius_lg),
        )
        .child(header)
        .child(body_col.smooth_scroll())
        .child(footer);

    let cb_scrim = on_action.clone();
    div()
        .id("pawsh-settings-import-preview-scrim")
        .absolute()
        .inset_0()
        .bg(theme.modal_scrim)
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            cb_scrim(CoreSettingsBundleAction::CancelImport, window, cx);
        })
        .child(card)
        .into_any_element()
}

/// Bundled render properties for [`render_settings_reset_confirm_modal`].
pub struct SettingsResetConfirmModalProps<'a> {
    pub config_path: &'a Path,
    pub busy: bool,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub viewport_metrics: ViewportScaleMetrics,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Renders the explicit bilingual **Reset All Settings** confirmation modal (`en` + `zh-CN`).
pub fn render_settings_reset_confirm_modal(
    props: &SettingsResetConfirmModalProps<'_>,
    on_action: &CoreSettingsBundleCallback,
) -> AnyElement {
    let theme = props.theme;
    let comp = &theme.components;
    let i18n = props.i18n;
    let motion = props.motion;
    let scale = props.viewport_metrics.scale;
    let (_, danger_fg, _) = comp.tone_colors(Tone::Danger);

    let modal_w = if props.viewport_metrics.has_valid_width() {
        let vw = props.viewport_metrics.viewport_width_px();
        (vw - 48.0)
            .clamp(scale.to_px_f32(340.0), scale.to_px_f32(460.0))
            .min((vw - 20.0).max(280.0))
    } else {
        scale.to_px_f32(440.0)
    };

    let title = i18n.msg_shared(AppSettingsKey::AboutSettingsBundleResetModalTitle);
    let body = i18n.msg_shared(AppSettingsKey::AboutSettingsBundleResetModalBody);
    let cancel_label = i18n.msg_shared(CoreKey::ActionCancel);
    let confirm_label = i18n.msg_shared(AppSettingsKey::AboutSettingsBundleResetModalConfirm);

    let cb_cancel = on_action.clone();
    let cb_confirm = on_action.clone();
    let cb_scrim = on_action.clone();

    let card = div()
        .id("pawsh-settings-reset-confirm-modal")
        .debug_selector(|| "pawsh-settings-reset-confirm-modal".to_string())
        .role(gpui_kit::Role::Dialog)
        .aria_label(title.clone())
        .relative()
        .w(px(modal_w))
        .rounded(ui_rem(comp.radius_lg))
        .when(!comp.acrylic_blur, |d| d.bg(theme.modal_bg))
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(comp.modal_shadow(&motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_color(theme.text)
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, comp)
                .quality_tier(BackdropQualityTier::from_policy(
                    &motion,
                    theme.palette.high_contrast,
                ))
                .radius(comp.radius_lg),
        )
        .child(
            div()
                .w_full()
                .p(ui_rem(16.0))
                .flex()
                .flex_col()
                .gap(ui_rem(10.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(render_icon(IconName::AlertTriangle, ICON_SM, danger_fg))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(ui_rem(12.0))
                        .text_color(theme.text_muted)
                        .child(body),
                )
                .child(
                    div()
                        .w_full()
                        .px(ui_rem(10.0))
                        .py(ui_rem(7.0))
                        .rounded(ui_rem(comp.radius_sm))
                        .bg(theme.control_bg)
                        .border_1()
                        .border_color(theme.subtle_border)
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(props.config_path.display().to_string()),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(
            div()
                .w_full()
                .px(ui_rem(16.0))
                .py(ui_rem(11.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(ui_rem(8.0))
                .child(
                    Button::new("settings-reset-cancel-btn", cancel_label.clone(), comp)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .disabled(props.busy)
                        .a11y_label(cancel_label)
                        .focus_ring(
                            props.focused_a11y_node == Some(A11Y_NODE_SETTINGS_RESET_CANCEL),
                        )
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cb_cancel(CoreSettingsBundleAction::CancelResetAll, window, cx);
                        }),
                )
                .child(
                    Button::new("settings-reset-confirm-btn", confirm_label.clone(), comp)
                        .variant(ButtonVariant::Danger)
                        .size(ControlSize::Sm)
                        .icon(IconName::RotateCcw)
                        .disabled(props.busy)
                        .a11y_label(confirm_label)
                        .focus_ring(
                            props.focused_a11y_node == Some(A11Y_NODE_SETTINGS_RESET_CONFIRM),
                        )
                        .motion(motion)
                        .on_click(move |window, cx| {
                            cb_confirm(CoreSettingsBundleAction::ConfirmResetAll, window, cx);
                        }),
                ),
        );

    div()
        .id("pawsh-settings-reset-confirm-scrim")
        .absolute()
        .inset_0()
        .bg(theme.modal_scrim)
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            cb_scrim(CoreSettingsBundleAction::CancelResetAll, window, cx);
        })
        .child(card)
        .into_any_element()
}
