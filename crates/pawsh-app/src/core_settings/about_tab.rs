//! Core built-in `About` preferences tab featuring app identity, version + Check for Updates
//! button, inline GitHub Releases auto-updater controls, build info, and project links.

use crate::core_settings::search::{CoreSettingsSearchCallback, SettingsHighlightTarget};
use crate::core_settings::settings_bundle_ui::{
    CoreSettingsBundleCallback, CoreSettingsBundleUiState, render_settings_bundle_section,
};
use crate::i18n::AppSettingsKey;
use crate::release_notes::{
    InlineSpan, ReleaseNoteBlock, current_release_date, current_release_notes,
    parse_release_notes_blocks,
};
use crate::updater::{
    UpdateSnapshot, UpdateStatus, format_bytes, format_epoch_utc, package_manager_update_notice,
    select_best_asset,
};
use gpui_kit::{
    AnyElement, App, Bounds, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    ParentElement, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    StyledText, Window, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, GroupRowPosition, ProgressBar,
    SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, ToggleRow, Tone,
};
use pawsh_config::{UpdateChannel, UpdateSettings};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::{ICON_EMPTY, ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::ui_rem;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

const PROJECT_WEBSITE_URL: &str = "https://pawsh.larou.io";
const PROJECT_GITHUB_URL: &str = "https://github.com/laolarou726/Pawsh";
const PROJECT_ISSUES_URL: &str = "https://github.com/laolarou726/Pawsh/issues";

/// Focused in-page sub-category filter for Core's `About` preferences tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AboutSettingsCategory {
    #[default]
    All,
    Updates,
    Backup,
    Info,
}

impl AboutSettingsCategory {
    pub const ALL: [Self; 4] = [Self::All, Self::Updates, Self::Backup, Self::Info];

    pub const SUB_CATEGORIES: [Self; 3] = [Self::Updates, Self::Backup, Self::Info];

    #[inline]
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Updates => "updates",
            Self::Backup => "backup",
            Self::Info => "info",
        }
    }

    #[inline]
    #[must_use]
    pub const fn label_key(self) -> AppSettingsKey {
        match self {
            Self::All => AppSettingsKey::AboutCatAll,
            Self::Updates => AppSettingsKey::AboutCatUpdates,
            Self::Backup => AppSettingsKey::AboutCatBackup,
            Self::Info => AppSettingsKey::AboutCatInfo,
        }
    }

    #[inline]
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::All => IconName::LayoutGrid,
            Self::Updates => IconName::RefreshCw,
            Self::Backup => IconName::Download,
            Self::Info => IconName::Info,
        }
    }

    #[inline]
    #[must_use]
    pub fn for_anchor(anchor: &str) -> Self {
        match anchor {
            "hero" | "release_notes" | "update_prefs" => Self::Updates,
            "settings_management" => Self::Backup,
            "build_info" | "links" => Self::Info,
            _ => Self::All,
        }
    }

    #[inline]
    #[must_use]
    pub fn includes_anchor(self, anchor: &str) -> bool {
        self == Self::All || Self::for_anchor(anchor) == self
    }
}

/// Interactive actions emitted by Core's built-in `About` preferences tab.
#[derive(Clone, Debug)]
pub enum CoreUpdateAction {
    CheckNow,
    DownloadUpdate,
    CancelDownload,
    InstallAndRestart,
    SkipVersion(String),
    ClearSkippedVersion,
    SetAutoCheck(bool),
    SetChannel(UpdateChannel),
    SetIntervalHours(u32),
    OpenReleaseUrl(String),
    RevealFile(PathBuf),
    CopyCommand(String),
}

pub type CoreUpdateCallback = Rc<dyn Fn(CoreUpdateAction, &mut Window, &mut App)>;

#[inline]
fn download_progress_fraction(downloaded: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let ratio = (downloaded as f64 / total as f64).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "normalized 0.0..=1.0 progress ratio only needs f32 precision for UI progress bar"
    )]
    {
        ratio as f32
    }
}

#[inline]
fn download_progress_percent(downloaded: u64, total: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    let clamped = u128::from(downloaded.min(total));
    let denom = u128::from(total);
    let rounded = (clamped * 100 + denom / 2) / denom;
    u32::try_from(rounded).unwrap_or(100)
}

/// Renders Core's built-in `About` preferences tab (localized in `en` & `zh-CN`).
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI about tab threads update snapshot, settings, plugin counts, theme, and callback"
)]
pub fn render_about_tab(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    active_plugins: usize,
    total_plugins: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let default_bundle_ui = CoreSettingsBundleUiState::default();
    let noop_bundle_cb: CoreSettingsBundleCallback = Rc::new(|_, _, _| {});
    render_about_tab_with_highlight(
        snapshot,
        settings,
        active_plugins,
        total_plugins,
        &default_bundle_ui,
        i18n,
        theme,
        motion,
        on_action,
        &noop_bundle_cb,
        AboutSettingsCategory::All,
        true,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Variant of [`render_about_tab`] supporting category filtering, search highlight & prepaint scroll.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI about tab threads update snapshot, settings, plugin counts, theme, callback, category, and search highlight state"
)]
pub(crate) fn render_about_tab_with_highlight(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    active_plugins: usize,
    total_plugins: usize,
    bundle_ui: &CoreSettingsBundleUiState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
    on_bundle_action: &CoreSettingsBundleCallback,
    category: AboutSettingsCategory,
    include_hero: bool,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
    on_search_action: Option<&CoreSettingsSearchCallback>,
) -> AnyElement {
    let comp = &theme.components;
    let updater_enabled = snapshot.is_auto_updater_enabled();
    let effective_category = match highlight_target {
        Some(h) if !category.includes_anchor(&h.anchor_id) => {
            AboutSettingsCategory::for_anchor(&h.anchor_id)
        }
        _ => category,
    };
    let show = |anchor: &str| effective_category.includes_anchor(anchor);
    let wrap = |anchor: &'static str, el: AnyElement| {
        crate::core_settings::search::wrap_highlighted_section(
            anchor,
            highlight_target,
            content_scroll,
            viewport_bounds,
            pending_anchor_scroll,
            i18n,
            theme,
            motion,
            on_search_action,
            el,
        )
    };

    let mut sections: Vec<AnyElement> = Vec::with_capacity(6);
    if include_hero && show("hero") {
        sections.push(wrap(
            "hero",
            render_hero_card(snapshot, settings, i18n, theme, motion, on_action),
        ));
    }
    if show("release_notes") {
        sections.push(wrap(
            "release_notes",
            render_current_release_notes_section(snapshot, i18n, theme, motion, on_action),
        ));
    }
    if show("update_prefs") && updater_enabled {
        let mut prefs_col =
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(10.0))
                .child(render_preferences_section(
                    settings, i18n, theme, motion, on_action,
                ));
        if let Some(skipped) = &settings.skipped_version {
            prefs_col = prefs_col.child(render_skipped_version_banner(
                skipped, i18n, theme, motion, on_action,
            ));
        }
        sections.push(wrap("update_prefs", prefs_col.into_any_element()));
    }
    if show("settings_management") {
        sections.push(wrap(
            "settings_management",
            render_settings_bundle_section(bundle_ui, i18n, theme, motion, on_bundle_action),
        ));
    }
    if show("build_info") {
        sections.push(wrap(
            "build_info",
            render_build_info_section(
                snapshot,
                active_plugins,
                total_plugins,
                i18n,
                theme,
                motion,
                on_action,
            ),
        ));
    }
    if show("links") {
        sections.push(wrap(
            "links",
            render_links_row(snapshot, i18n, theme, motion, on_action),
        ));
    }

    let mut col = div().w_full().flex().flex_col().gap(ui_rem(14.0));
    for (idx, sec) in sections.into_iter().enumerate() {
        if idx > 0 {
            col = col.child(Divider::horizontal(comp));
        }
        col = col.child(sec);
    }
    col.into_any_element()
}

pub(crate) fn render_hero_card(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let install_label = i18n.tr(snapshot.install_kind.label_i18n_key());

    // 1. App identity header
    let identity_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(ui_rem(12.0))
        .child(
            div()
                .w(ui_rem(44.0))
                .h(ui_rem(44.0))
                .flex_shrink_0()
                .rounded(ui_rem(comp.radius_lg))
                .bg(theme.accent_subtle_bg)
                .border_1()
                .border_color(rgb_to_hsla(theme.palette.colors.accent, 0.30))
                .flex()
                .items_center()
                .justify_center()
                .child(render_icon(IconName::Pawsh, ICON_EMPTY + 2.0, theme.accent)),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child("Pawsh"),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .text_color(theme.text_muted)
                        .child(i18n.msg_shared(AppSettingsKey::AboutTagline)),
                ),
        );

    // 2. Version pill + release date + platform caption (+ Check for Updates action when auto-updater is enabled)
    let version_badge_label = if let Some(date) = current_release_date() {
        format!("v{} · {date}", snapshot.current_version)
    } else {
        format!("v{}", snapshot.current_version)
    };
    let version_info = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(ui_rem(8.0))
        .child(
            Badge::new(version_badge_label, comp)
                .tone(Tone::Accent)
                .size(ControlSize::Sm),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    snapshot.platform.os, snapshot.platform.arch, install_label
                )),
        );

    if !snapshot.is_auto_updater_enabled() {
        let mut card = Card::new(comp)
            .padding(comp.metrics.card_pad)
            .gap(12.0)
            .radius(comp.radius_lg)
            .motion(*motion)
            .child(identity_row)
            .child(Divider::horizontal(comp))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(10.0))
                    .child(version_info),
            );

        if let Some(pkg_notice) =
            package_manager_update_notice(snapshot.install_kind, i18n.locale())
        {
            let m = comp.metrics;
            let cmd_copy = pkg_notice.upgrade_command.clone();
            let cb_copy = on_action.clone();
            let mono_family = if cfg!(target_os = "macos") {
                "Menlo"
            } else if cfg!(target_os = "windows") {
                "Consolas"
            } else {
                "monospace"
            };
            card = card.child(Divider::horizontal(comp)).child(
                div()
                    .id("about-pkg-manager-notice")
                    .w_full()
                    .p(ui_rem(m.scale_custom_pad(10.0, 7.0)))
                    .rounded(ui_rem(comp.radius_sm))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.subtle_border)
                    .flex()
                    .flex_col()
                    .gap(ui_rem(m.scale_custom_gap(8.0, 5.0)))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                Badge::new(
                                    i18n.msg_shared(AppSettingsKey::UpdatesPkgManagedBadge),
                                    comp,
                                )
                                .tone(Tone::Accent)
                                .size(ControlSize::Xs),
                            )
                            .child(
                                Badge::new(pkg_notice.manager_label, comp)
                                    .tone(Tone::Neutral)
                                    .size(ControlSize::Xs),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.5))
                            .text_color(theme.text)
                            .child(pkg_notice.message),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(140.0))
                                    .overflow_hidden()
                                    .px(ui_rem(8.0))
                                    .py(ui_rem(5.0))
                                    .rounded(ui_rem(comp.radius_sm))
                                    .bg(comp.bg)
                                    .border_1()
                                    .border_color(theme.subtle_border)
                                    .font_family(mono_family)
                                    .text_size(ui_rem(10.5))
                                    .text_color(theme.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(pkg_notice.upgrade_command),
                            )
                            .child(
                                Button::new(
                                    "about-pkg-copy-cmd-btn",
                                    i18n.msg_shared(AppSettingsKey::UpdatesCopyCommand),
                                    comp,
                                )
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Xs)
                                .icon(IconName::Copy)
                                .motion(*motion)
                                .on_click(move |window, cx| {
                                    cb_copy(
                                        CoreUpdateAction::CopyCommand(cmd_copy.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            );
        }

        return card.into_any_element();
    }

    let version_action: Option<AnyElement> = match &snapshot.status {
        UpdateStatus::Idle | UpdateStatus::UpToDate { .. } => {
            let cb_check = on_action.clone();
            Some(
                Button::new(
                    "about-check-updates-btn",
                    i18n.msg_shared(AppSettingsKey::UpdatesCheckNow),
                    comp,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::RefreshCw)
                .motion(*motion)
                .on_click(move |window, cx| cb_check(CoreUpdateAction::CheckNow, window, cx))
                .into_any_element(),
            )
        }
        UpdateStatus::Error { .. } => None,
        UpdateStatus::Checking => Some(
            Button::new(
                "about-check-updates-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesCheckNow),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RefreshCw)
            .disabled(true)
            .motion(*motion)
            .into_any_element(),
        ),
        UpdateStatus::Available(release) => Some(
            Badge::new(
                i18n.fmt_shared(AppSettingsKey::updates_badge_available(&release.version)),
                comp,
            )
            .tone(Tone::Accent)
            .bordered(true)
            .size(ControlSize::Sm)
            .into_any_element(),
        ),
        UpdateStatus::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let pct = total_bytes
                .filter(|&t| t > 0)
                .map_or(0, |t| download_progress_percent(*downloaded_bytes, t));
            Some(
                Badge::new(format!("{pct}%"), comp)
                    .tone(Tone::Accent)
                    .size(ControlSize::Sm)
                    .into_any_element(),
            )
        }
        UpdateStatus::ReadyToInstall(_) => Some(
            Badge::new(i18n.msg_shared(AppSettingsKey::UpdatesBadgeReady), comp)
                .tone(Tone::Success)
                .bordered(true)
                .size(ControlSize::Sm)
                .into_any_element(),
        ),
        UpdateStatus::Installing { .. } => Some(
            Badge::new(
                i18n.msg_shared(AppSettingsKey::UpdatesBadgeInstalling),
                comp,
            )
            .tone(Tone::Accent)
            .size(ControlSize::Sm)
            .into_any_element(),
        ),
    };

    let mut version_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(10.0))
        .child(version_info);
    if let Some(action_el) = version_action {
        version_row = version_row.child(div().flex_shrink_0().child(action_el));
    }

    // 3. Inline update status panel directly below the version row
    let (card_tone, status_panel): (Tone, Option<AnyElement>) = match &snapshot.status {
        UpdateStatus::Idle if settings.last_checked_epoch_secs.is_none() => (Tone::Neutral, None),
        UpdateStatus::Idle => (
            Tone::Neutral,
            Some(render_idle_or_up_to_date(
                None,
                settings.last_checked_epoch_secs,
                i18n,
                theme,
            )),
        ),
        UpdateStatus::UpToDate {
            checked_at_epoch,
            latest_version,
        } => (
            Tone::Neutral,
            Some(render_idle_or_up_to_date(
                Some(
                    latest_version
                        .as_deref()
                        .unwrap_or(&snapshot.current_version),
                ),
                Some(*checked_at_epoch),
                i18n,
                theme,
            )),
        ),
        UpdateStatus::Checking => (
            Tone::Neutral,
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
                    .child(i18n.msg_shared(AppSettingsKey::UpdatesChecking))
                    .into_any_element(),
            ),
        ),
        UpdateStatus::Available(release) => (
            Tone::Accent,
            Some(render_available_body(
                snapshot, release, i18n, theme, motion, on_action,
            )),
        ),
        UpdateStatus::Downloading {
            release,
            downloaded_bytes,
            total_bytes,
        } => (
            Tone::Accent,
            Some(render_downloading_body(
                &release.version,
                *downloaded_bytes,
                *total_bytes,
                i18n,
                theme,
                motion,
                on_action,
            )),
        ),
        UpdateStatus::ReadyToInstall(prepared) => (
            Tone::Success,
            Some(render_ready_body(prepared, i18n, theme, motion, on_action)),
        ),
        UpdateStatus::Installing { version } => (
            Tone::Accent,
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .text_size(ui_rem(12.0))
                    .text_color(theme.text)
                    .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
                    .child(i18n.fmt_shared(AppSettingsKey::updates_installing(version)))
                    .into_any_element(),
            ),
        ),
        UpdateStatus::Error {
            message,
            release_url,
        } => {
            let cb_retry = on_action.clone();
            let cb_open = on_action.clone();
            let open_url = release_url.clone();
            let (_, err_fg, _) = comp.tone_colors(Tone::Danger);
            (
                Tone::Danger,
                Some(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(10.0))
                        .child(
                            div()
                                .w_full()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .text_color(err_fg)
                                .child(
                                    i18n.fmt_shared(AppSettingsKey::updates_error_prefix(message)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(ui_rem(8.0))
                                .child(
                                    Button::new(
                                        "updates-retry-btn",
                                        i18n.msg_shared(AppSettingsKey::UpdatesRetry),
                                        comp,
                                    )
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Sm)
                                    .icon(IconName::RefreshCw)
                                    .motion(*motion)
                                    .on_click(
                                        move |window, cx| {
                                            cb_retry(CoreUpdateAction::CheckNow, window, cx);
                                        },
                                    ),
                                )
                                .child(
                                    Button::new(
                                        "updates-error-open-btn",
                                        i18n.msg_shared(AppSettingsKey::UpdatesOpenReleases),
                                        comp,
                                    )
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Sm)
                                    .icon(IconName::Download)
                                    .motion(*motion)
                                    .on_click(
                                        move |window, cx| {
                                            cb_open(
                                                CoreUpdateAction::OpenReleaseUrl(open_url.clone()),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                        )
                        .into_any_element(),
                ),
            )
        }
    };

    let mut card = Card::new(comp)
        .padding(14.0)
        .gap(12.0)
        .radius(comp.radius_lg)
        .tone(card_tone)
        .motion(*motion)
        .child(identity_row)
        .child(Divider::horizontal(comp))
        .child(version_row);
    if let Some(panel) = status_panel {
        card = card.child(Divider::horizontal(comp)).child(panel);
    }
    card.into_any_element()
}

fn render_idle_or_up_to_date(
    latest_version: Option<&str>,
    last_checked_epoch: Option<u64>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let comp = &theme.components;
    let status_text = if latest_version.is_some() {
        i18n.msg_shared(AppSettingsKey::UpdatesUpToDate)
    } else {
        i18n.msg_shared(AppSettingsKey::UpdatesIdleDesc)
    };

    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(
                    if latest_version.is_some() {
                        IconName::Check
                    } else {
                        IconName::Download
                    },
                    ICON_SM,
                    if latest_version.is_some() {
                        comp.success
                    } else {
                        theme.text_muted
                    },
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(status_text),
                ),
        );

    if let Some(ts) = last_checked_epoch {
        let formatted = format_epoch_utc(ts);
        row = row.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(i18n.fmt_shared(AppSettingsKey::updates_last_checked(&formatted))),
        );
    }

    row.into_any_element()
}

fn render_available_body(
    snapshot: &UpdateSnapshot,
    release: &crate::updater::ReleaseInfo,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let matched_asset =
        select_best_asset(&release.assets, snapshot.platform, snapshot.install_kind);
    let cb_dl = on_action.clone();
    let cb_notes = on_action.clone();
    let cb_skip = on_action.clone();
    let release_url = release.release_url.clone();
    let skip_ver = release.version.clone();

    let mut title_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(i18n.fmt_shared(AppSettingsKey::updates_available_title(
                    &snapshot.current_version,
                    &release.version,
                ))),
        );

    if release.prerelease {
        title_row = title_row.child(
            Badge::new(
                i18n.msg_shared(AppSettingsKey::UpdatesPrereleaseBadge),
                comp,
            )
            .tone(Tone::Warning),
        );
    }

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(title_row);

    if let Some(asset) = matched_asset {
        let size_str = format_bytes(asset.size);
        let meta_line = if asset.sha256.is_some() {
            format!("{} · {size_str}", asset.filename)
        } else {
            let sha_missing = i18n.msg(AppSettingsKey::UpdatesShaMissing);
            format!("{} · {size_str} · {sha_missing}", asset.filename)
        };
        col = col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(meta_line),
        );
    }

    if let Some(notes) = release.localized_notes(i18n.locale()) {
        col = col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .p(ui_rem(10.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .child(render_release_notes_markdown(
                    "updates-release-notes",
                    notes,
                    180.0,
                    theme,
                )),
        );
    }

    let mut buttons = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(8.0));

    if matched_asset.is_some() {
        buttons = buttons.child(
            Button::new(
                "updates-download-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesDownloadBtn),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(*motion)
            .on_click(move |window, cx| cb_dl(CoreUpdateAction::DownloadUpdate, window, cx)),
        );
    }

    buttons = buttons
        .child(
            Button::new(
                "updates-notes-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesReleaseNotes),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Terminal)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_notes(
                    CoreUpdateAction::OpenReleaseUrl(release_url.clone()),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Button::new(
                "updates-skip-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesSkipVersion),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_skip(CoreUpdateAction::SkipVersion(skip_ver.clone()), window, cx);
            }),
        );

    col.child(buttons).into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI download status renderer threads version, byte counters, theme, motion, and callback"
)]
fn render_downloading_body(
    version: &str,
    downloaded: u64,
    total: Option<u64>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let frac = total.map_or(0.0, |t| download_progress_fraction(downloaded, t));
    let pct = total.map_or(0, |t| download_progress_percent(downloaded, t));
    let progress_label = match total {
        Some(t) if t > 0 => format!(
            "{} / {} ({pct}%)",
            format_bytes(downloaded),
            format_bytes(t)
        ),
        _ => format_bytes(downloaded),
    };
    let cb_cancel = on_action.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(9.0))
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
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.fmt_shared(AppSettingsKey::updates_downloading(version))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(progress_label),
                ),
        )
        .child(
            ProgressBar::new("about-download-progress", frac, comp)
                .height(7.0)
                .tone(Tone::Accent)
                .motion(*motion),
        )
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "updates-cancel-dl-btn",
                    i18n.msg_shared(CoreKey::ActionCancel),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Close)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_cancel(CoreUpdateAction::CancelDownload, window, cx);
                }),
            ),
        )
        .into_any_element()
}

fn render_ready_body(
    prepared: &crate::updater::PreparedUpdate,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_install = on_action.clone();
    let cb_reveal = on_action.clone();
    let file_path = prepared.downloaded_path.clone();
    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Check, ICON_SM, comp.success))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.fmt_shared(AppSettingsKey::updates_ready_title(
                            &prepared.release.version,
                        ))),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(prepared.asset.filename.clone()),
        );

    let mut buttons = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(8.0));

    if let Some(notice) = &prepared.manual_notice {
        col = col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .p(ui_rem(9.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text)
                        .child(notice.message.clone()),
                ),
        );
        if let Some(cmd) = &notice.install_command {
            let cmd_copy = cmd.clone();
            let cb_copy = on_action.clone();
            col = col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .overflow_hidden()
                    .p(ui_rem(8.0))
                    .rounded(ui_rem(comp.radius_sm))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.subtle_border)
                    .font_family(mono_family)
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text)
                    .child(cmd.clone()),
            );
            buttons = buttons.child(
                Button::new(
                    "updates-copy-cmd-btn",
                    i18n.msg_shared(AppSettingsKey::UpdatesCopyCommand),
                    comp,
                )
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Copy)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_copy(CoreUpdateAction::CopyCommand(cmd_copy.clone()), window, cx);
                }),
            );
        }
    } else if prepared.install_kind.supports_in_place_restart() {
        buttons = buttons.child(
            Button::new(
                "updates-install-restart-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesInstallRestart),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Package)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_install(CoreUpdateAction::InstallAndRestart, window, cx);
            }),
        );
    } else {
        buttons = buttons.child(
            Button::new(
                "updates-apply-manual-btn",
                i18n.msg_shared(AppSettingsKey::UpdatesPrepareManual),
                comp,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::FolderOpen)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_install(CoreUpdateAction::InstallAndRestart, window, cx);
            }),
        );
    }

    buttons = buttons.child(
        Button::new(
            "updates-reveal-file-btn",
            i18n.msg_shared(AppSettingsKey::UpdatesRevealFile),
            comp,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::FolderOpen)
        .motion(*motion)
        .on_click(move |window, cx| {
            cb_reveal(CoreUpdateAction::RevealFile(file_path.clone()), window, cx);
        }),
    );

    col.child(buttons).into_any_element()
}

fn render_current_release_notes_section(
    snapshot: &UpdateSnapshot,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let notes = current_release_notes(i18n.locale());
    let release_tag_url = format!(
        "https://github.com/{}/releases/tag/v{}",
        snapshot.repo, snapshot.current_version
    );
    let cb_open = on_action.clone();

    let badge_label = if let Some(date) = current_release_date() {
        format!("v{} · {date}", snapshot.current_version)
    } else {
        format!("v{}", snapshot.current_version)
    };
    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::AboutWhatsNewSection), comp)
        .icon(IconName::FileText)
        .badge(Badge::new(badge_label, comp).tone(Tone::Accent))
        .trailing_element(
            Button::new(
                "about-full-changelog-btn",
                i18n.msg_shared(AppSettingsKey::AboutFullChangelog),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::FileText)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_open(
                    CoreUpdateAction::OpenReleaseUrl(release_tag_url.clone()),
                    window,
                    cx,
                );
            }),
        );

    let body = if notes.trim().is_empty() {
        div()
            .text_size(ui_rem(11.5))
            .text_color(theme.text_muted)
            .child(i18n.msg_shared(AppSettingsKey::AboutReleaseNotesEmpty))
            .into_any_element()
    } else {
        render_release_notes_markdown("about-current-release-notes", notes, 220.0, theme)
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(Card::new(comp).padding(10.0).motion(*motion).child(body))
        .into_any_element()
}

fn render_release_notes_markdown(
    id: &'static str,
    markdown: &str,
    max_height_px: f32,
    theme: &ResolvedTheme,
) -> AnyElement {
    let blocks = parse_release_notes_blocks(markdown);
    let mut scroll = div()
        .id(id)
        .w_full()
        .min_w(ui_rem(0.0))
        .max_h(ui_rem(max_height_px))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(5.0));

    for (idx, block) in blocks.into_iter().enumerate() {
        match block {
            ReleaseNoteBlock::Heading { title, .. } => {
                let mut el = div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(title);
                if idx > 0 {
                    el = el.pt(ui_rem(4.0));
                }
                scroll = scroll.child(el);
            }
            ReleaseNoteBlock::Bullet { spans } => {
                scroll = scroll.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_start()
                        .gap(ui_rem(7.0))
                        .child(
                            div()
                                .w(ui_rem(4.5))
                                .h(ui_rem(4.5))
                                .mt(ui_rem(6.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(theme.accent),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .text_color(theme.text_muted)
                                .child(build_styled_inline_text(&spans, theme)),
                        ),
                );
            }
            ReleaseNoteBlock::Paragraph { spans } => {
                scroll = scroll.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .text_color(theme.text_muted)
                        .child(build_styled_inline_text(&spans, theme)),
                );
            }
        }
    }

    scroll.smooth_scroll().into_any_element()
}

fn build_styled_inline_text(spans: &[InlineSpan], theme: &ResolvedTheme) -> StyledText {
    let mut plain = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = plain.len();
        match span {
            InlineSpan::Text(text) => plain.push_str(text),
            InlineSpan::Bold(text) => {
                plain.push_str(text);
                let end = plain.len();
                if end > start {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(theme.text),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..HighlightStyle::default()
                        },
                    ));
                }
            }
            InlineSpan::Code(code) => {
                plain.push_str(code);
                let end = plain.len();
                if end > start {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(theme.accent),
                            background_color: Some(theme.control_bg),
                            ..HighlightStyle::default()
                        },
                    ));
                }
            }
        }
    }
    StyledText::new(plain).with_highlights(highlights)
}

fn render_preferences_section(
    settings: &UpdateSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_toggle = on_action.clone();
    let next_auto = !settings.auto_check;

    let channels = [UpdateChannel::Stable, UpdateChannel::Prerelease];
    let active_channel_idx = channels
        .iter()
        .position(|&c| c == settings.channel)
        .unwrap_or(0);
    let channel_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::UpdatesChannelStable)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::UpdatesChannelPrerelease)),
    ];
    let cb_channel = on_action.clone();
    let channel_track = SegmentedControl::new(
        "update-channel-segmented",
        channel_items,
        active_channel_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&ch) = channels.get(idx) {
            cb_channel(CoreUpdateAction::SetChannel(ch), window, cx);
        }
    });

    let presets: [(u32, AppSettingsKey); 3] = [
        (6, AppSettingsKey::UpdatesInterval6h),
        (24, AppSettingsKey::UpdatesInterval24h),
        (168, AppSettingsKey::UpdatesInterval168h),
    ];
    let mut interval_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, (hours, key)) in presets.into_iter().enumerate() {
        let cb = on_action.clone();
        interval_chips = interval_chips.child(
            Chip::new(("update-interval", idx), i18n.msg_shared(key), comp)
                .size(ControlSize::Sm)
                .active(settings.check_interval_hours == hours && settings.auto_check)
                .disabled(!settings.auto_check)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreUpdateAction::SetIntervalHours(hours), window, cx);
                }),
        );
    }

    SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "toggle-auto-update-check",
                i18n.msg_shared(AppSettingsKey::UpdatesAutoCheck),
                settings.auto_check,
                comp,
            )
            .group_position(GroupRowPosition::First)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_toggle(CoreUpdateAction::SetAutoCheck(next_auto), window, cx);
            }),
        )
        .child(
            SettingRow::new(
                "update-interval-row",
                i18n.msg_shared(AppSettingsKey::UpdatesIntervalSection),
                comp,
            )
            .indent(true)
            .disabled(!settings.auto_check)
            .stacked(true)
            .control(interval_chips)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "update-channel-row",
                i18n.msg_shared(AppSettingsKey::UpdatesChannelSection),
                comp,
            )
            .control(channel_track)
            .motion(*motion),
        )
        .into_any_element()
}

fn render_skipped_version_banner(
    skipped: &str,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_clear = on_action.clone();
    Card::new(comp)
        .padding(10.0)
        .motion(*motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(i18n.fmt_shared(AppSettingsKey::updates_skipped_hint(skipped))),
                )
                .child(
                    div().flex_shrink_0().child(
                        Button::new(
                            "updates-clear-skipped-btn",
                            i18n.msg_shared(AppSettingsKey::UpdatesClearSkipped),
                            comp,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .icon(IconName::RotateCcw)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            cb_clear(CoreUpdateAction::ClearSkippedVersion, window, cx);
                        }),
                    ),
                ),
        )
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI build info section threads snapshot, plugin counts, theme, motion, and callback"
)]
fn render_build_info_section(
    snapshot: &UpdateSnapshot,
    active_plugins: usize,
    total_plugins: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let install_label = i18n.tr(snapshot.install_kind.label_i18n_key());
    let plugins_value = if total_plugins == 0 {
        i18n.msg_shared(AppSettingsKey::AboutPluginsPureCore)
    } else {
        i18n.fmt_shared(AppSettingsKey::about_plugins_active(
            active_plugins,
            total_plugins,
        ))
    };
    let diagnostic_summary = format!(
        "Pawsh v{} ({}, {}, {})",
        snapshot.current_version, snapshot.platform.target, install_label, plugins_value
    );
    let cb_copy = on_action.clone();

    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::AboutInfoSection), comp)
        .icon(IconName::Info)
        .trailing_element(
            Button::new(
                "about-copy-info-btn",
                i18n.msg_shared(AppSettingsKey::AboutCopyInfo),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Copy)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_copy(
                    CoreUpdateAction::CopyCommand(diagnostic_summary.clone()),
                    window,
                    cx,
                );
            }),
        );

    let rows: [(SharedString, SharedString); 5] = [
        (
            i18n.msg_shared(AppSettingsKey::AboutVersion),
            SharedString::from(format!("v{}", snapshot.current_version)),
        ),
        (
            i18n.msg_shared(AppSettingsKey::AboutTarget),
            SharedString::new_static(snapshot.platform.target),
        ),
        (
            i18n.msg_shared(AppSettingsKey::AboutDistribution),
            install_label,
        ),
        (i18n.msg_shared(AppSettingsKey::AboutPlugins), plugins_value),
        (
            i18n.msg_shared(AppSettingsKey::AboutLicense),
            i18n.msg_shared(AppSettingsKey::AboutLicenseValue),
        ),
    ];

    let mut group = SettingsGroup::new(comp).motion(*motion);

    for (label, value) in rows {
        let row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(comp.metrics.row_pad_x))
            .py(ui_rem(comp.metrics.row_pad_y))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(12.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(value),
            );
        group = group.child(row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(group)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI compact build summary for About Level 1 threads snapshot, update settings, plugin counts, theme, motion, and callback"
)]
pub(crate) fn render_about_overview_build_summary(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    active_plugins: usize,
    total_plugins: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let install_label = i18n.tr(snapshot.install_kind.label_i18n_key());
    let plugins_value = if total_plugins == 0 {
        i18n.msg_shared(AppSettingsKey::AboutPluginsPureCore)
    } else {
        i18n.fmt_shared(AppSettingsKey::about_plugins_active(
            active_plugins,
            total_plugins,
        ))
    };
    let channel_name = match settings.channel {
        UpdateChannel::Stable => i18n.msg(AppSettingsKey::UpdatesChannelStable),
        UpdateChannel::Prerelease => i18n.msg(AppSettingsKey::UpdatesChannelPrerelease),
    };
    let channel_value = if settings.auto_check {
        i18n.fmt_shared(AppSettingsKey::about_channel_auto(channel_name.as_ref()))
    } else {
        i18n.fmt_shared(AppSettingsKey::about_channel_manual(channel_name.as_ref()))
    };
    let diagnostic_summary = format!(
        "Pawsh v{} ({}, {}, {})",
        snapshot.current_version, snapshot.platform.target, install_label, plugins_value
    );
    let cb_copy = on_action.clone();

    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::AboutInfoSection), comp)
        .icon(IconName::Info)
        .trailing_element(
            Button::new(
                "about-overview-copy-info-btn",
                i18n.msg_shared(AppSettingsKey::AboutCopyInfo),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Copy)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_copy(
                    CoreUpdateAction::CopyCommand(diagnostic_summary.clone()),
                    window,
                    cx,
                );
            }),
        );

    let cells: [(SharedString, SharedString); 4] = [
        (
            i18n.msg_shared(AppSettingsKey::AboutTarget),
            SharedString::new_static(snapshot.platform.target),
        ),
        (
            i18n.msg_shared(AppSettingsKey::AboutChannelLabel),
            channel_value,
        ),
        (i18n.msg_shared(AppSettingsKey::AboutPlugins), plugins_value),
        (
            i18n.msg_shared(AppSettingsKey::AboutLicense),
            i18n.msg_shared(AppSettingsKey::AboutLicenseValue),
        ),
    ];

    let mut row_top = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_wrap()
        .gap(ui_rem(8.0));
    for (label, value) in cells {
        row_top = row_top.child(
            div()
                .flex_1()
                .min_w(ui_rem(140.0))
                .px(ui_rem(10.0))
                .py(ui_rem(8.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(comp.control_bg)
                .border_1()
                .border_color(comp.border_subtle)
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(value),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(row_top)
        .into_any_element()
}

pub(crate) fn render_links_row(
    snapshot: &UpdateSnapshot,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let comp = &theme.components;
    let links: [(&str, IconName, AppSettingsKey, String); 4] = [
        (
            "about-link-website",
            IconName::Globe,
            AppSettingsKey::AboutLinkWebsite,
            PROJECT_WEBSITE_URL.to_string(),
        ),
        (
            "about-link-github",
            IconName::GitBranch,
            AppSettingsKey::AboutLinkGithub,
            PROJECT_GITHUB_URL.to_string(),
        ),
        (
            "about-link-releases",
            IconName::Package,
            AppSettingsKey::AboutLinkReleases,
            snapshot.releases_url.clone(),
        ),
        (
            "about-link-issues",
            IconName::Bug,
            AppSettingsKey::AboutLinkIssues,
            PROJECT_ISSUES_URL.to_string(),
        ),
    ];

    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(8.0));
    for (id, icon, label_key, url) in links {
        let cb = on_action.clone();
        row = row.child(
            Button::new(id, i18n.msg_shared(label_key), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(icon)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreUpdateAction::OpenReleaseUrl(url.clone()), window, cx);
                }),
        );
    }

    row.into_any_element()
}
