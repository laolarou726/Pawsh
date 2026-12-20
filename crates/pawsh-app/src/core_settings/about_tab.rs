//! Core built-in `About` preferences tab featuring app identity, version + Check for Updates
//! button, inline GitHub Releases auto-updater controls, build info, and project links.

use crate::updater::{
    UpdateSnapshot, UpdateStatus, format_bytes, format_epoch_utc, select_best_asset,
};
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, relative,
};
use pawsh_config::{UpdateChannel, UpdateSettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::SmoothScrollExt;
use pawsh_ui::icons::{ICON_EMPTY, ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::widgets::{
    icon_action_button, quiet_chip, section_divider, section_header, segmented_option, toggle_row,
};
use std::path::PathBuf;
use std::rc::Rc;

const PROJECT_WEBSITE_URL: &str = "https://pawsh.larou.io";
const PROJECT_GITHUB_URL: &str = "https://github.com/laolarou726/Pawsh";
const PROJECT_ISSUES_URL: &str = "https://github.com/laolarou726/Pawsh/issues";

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

/// Renders Core's built-in `About` preferences tab (localized in `en` & `zh-CN`).
pub fn render_about_tab(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    active_plugins: usize,
    total_plugins: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let updater_enabled = snapshot.is_auto_updater_enabled();
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_hero_card(snapshot, settings, i18n, theme, on_action));

    if updater_enabled {
        col = col
            .child(section_divider(theme))
            .child(render_preferences_section(settings, i18n, theme, on_action));

        if let Some(skipped) = &settings.skipped_version {
            col = col.child(render_skipped_version_banner(
                skipped, i18n, theme, on_action,
            ));
        }
    }

    col.child(section_divider(theme))
        .child(render_build_info_section(
            snapshot,
            active_plugins,
            total_plugins,
            i18n,
            theme,
            on_action,
        ))
        .child(section_divider(theme))
        .child(render_links_row(snapshot, i18n, theme, on_action))
        .into_any_element()
}

fn render_hero_card(
    snapshot: &UpdateSnapshot,
    settings: &UpdateSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let install_label = i18n.t(snapshot.install_kind.label_i18n_key()).into_owned();

    // 1. App identity header
    let identity_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(44.0))
                .h(px(44.0))
                .flex_shrink_0()
                .rounded(px(10.0))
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
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child("Pawsh"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text_muted)
                        .child(i18n.t("core.about.tagline").into_owned()),
                ),
        );

    // 2. Version pill + platform caption (+ Check for Updates button when auto-updater is enabled)
    let version_info = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(theme.accent_subtle_bg)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .whitespace_nowrap()
                .child(format!("v{}", snapshot.current_version)),
        )
        .child(
            div()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    snapshot.platform.os, snapshot.platform.arch, install_label
                )),
        );

    if !snapshot.is_auto_updater_enabled() {
        return div()
            .w_full()
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(identity_row)
            .child(section_divider(theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(version_info),
            )
            .into_any_element();
    }

    let version_action: AnyElement = match &snapshot.status {
        UpdateStatus::Idle | UpdateStatus::UpToDate { .. } => {
            let cb_check = on_action.clone();
            icon_action_button(
                "about-check-updates-btn",
                IconName::RefreshCw,
                i18n.t("core.updates.check_now").into_owned(),
                true,
                theme,
                move |window, cx| cb_check(CoreUpdateAction::CheckNow, window, cx),
            )
            .into_any_element()
        }
        UpdateStatus::Error { .. } => {
            let cb_retry = on_action.clone();
            icon_action_button(
                "about-check-updates-btn",
                IconName::RefreshCw,
                i18n.t("core.updates.retry").into_owned(),
                true,
                theme,
                move |window, cx| cb_retry(CoreUpdateAction::CheckNow, window, cx),
            )
            .into_any_element()
        }
        UpdateStatus::Checking => div()
            .flex_shrink_0()
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(theme.pill_bg)
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_muted)
            .whitespace_nowrap()
            .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
            .child(i18n.t("core.updates.checking").into_owned())
            .into_any_element(),
        UpdateStatus::Available(release) => div()
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(4.0))
            .rounded_full()
            .bg(rgb_to_hsla(theme.palette.colors.accent, 0.18))
            .border_1()
            .border_color(rgb_to_hsla(theme.palette.colors.accent, 0.42))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.accent)
            .whitespace_nowrap()
            .child(i18n.t_args(
                "core.updates.badge_available",
                &[("version", &release.version)],
            ))
            .into_any_element(),
        UpdateStatus::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let pct = total_bytes.filter(|&t| t > 0).map_or(0, |t| {
                ((*downloaded_bytes as f64 / t as f64) * 100.0).round() as u32
            });
            div()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(4.0))
                .rounded_full()
                .bg(theme.accent_subtle_bg)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .whitespace_nowrap()
                .child(format!("{pct}%"))
                .into_any_element()
        }
        UpdateStatus::ReadyToInstall(_) => {
            let ok_rgb = theme.palette.colors.success;
            div()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(4.0))
                .rounded_full()
                .bg(rgb_to_hsla(ok_rgb, 0.18))
                .border_1()
                .border_color(rgb_to_hsla(ok_rgb, 0.42))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb_to_hsla(ok_rgb, 1.0))
                .whitespace_nowrap()
                .child(i18n.t("core.updates.badge_ready").into_owned())
                .into_any_element()
        }
        UpdateStatus::Installing { .. } => div()
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(4.0))
            .rounded_full()
            .bg(theme.accent_subtle_bg)
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.accent)
            .whitespace_nowrap()
            .child(i18n.t("core.updates.badge_installing").into_owned())
            .into_any_element(),
    };

    let version_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(10.0))
        .child(version_info)
        .child(version_action);

    // 3. Inline update status panel directly below the version row
    let (border_color, bg_color, status_panel) = match &snapshot.status {
        UpdateStatus::Idle => (
            theme.subtle_border,
            theme.control_bg,
            render_idle_or_up_to_date(None, settings.last_checked_epoch_secs, i18n, theme),
        ),
        UpdateStatus::UpToDate {
            checked_at_epoch,
            latest_version,
        } => (
            theme.subtle_border,
            theme.control_bg,
            render_idle_or_up_to_date(
                Some(
                    latest_version
                        .as_deref()
                        .unwrap_or(&snapshot.current_version),
                ),
                Some(*checked_at_epoch),
                i18n,
                theme,
            ),
        ),
        UpdateStatus::Checking => (
            theme.subtle_border,
            theme.control_bg,
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
                .child(i18n.t("core.updates.checking").into_owned())
                .into_any_element(),
        ),
        UpdateStatus::Available(release) => (
            rgb_to_hsla(theme.palette.colors.accent, 0.45),
            rgb_to_hsla(theme.palette.colors.accent, 0.08),
            render_available_body(snapshot, release, i18n, theme, on_action),
        ),
        UpdateStatus::Downloading {
            release,
            downloaded_bytes,
            total_bytes,
        } => (
            rgb_to_hsla(theme.palette.colors.accent, 0.45),
            theme.control_bg,
            render_downloading_body(
                &release.version,
                *downloaded_bytes,
                *total_bytes,
                i18n,
                theme,
                on_action,
            ),
        ),
        UpdateStatus::ReadyToInstall(prepared) => {
            let ok_rgb = theme.palette.colors.success;
            (
                rgb_to_hsla(ok_rgb, 0.48),
                rgb_to_hsla(ok_rgb, 0.08),
                render_ready_body(prepared, i18n, theme, on_action),
            )
        }
        UpdateStatus::Installing { version } => (
            rgb_to_hsla(theme.palette.colors.accent, 0.45),
            theme.control_bg,
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(theme.text)
                .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
                .child(i18n.t_args("core.updates.installing", &[("version", version)]))
                .into_any_element(),
        ),
        UpdateStatus::Error {
            message,
            release_url,
        } => {
            let err_rgb = theme.palette.colors.danger;
            let cb_retry = on_action.clone();
            let cb_open = on_action.clone();
            let open_url = release_url.clone();
            (
                rgb_to_hsla(err_rgb, 0.48),
                rgb_to_hsla(err_rgb, 0.08),
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w_full()
                            .text_size(px(11.5))
                            .text_color(rgb_to_hsla(err_rgb, 1.0))
                            .child(i18n.t_args("core.updates.error_prefix", &[("error", message)])),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(icon_action_button(
                                "updates-retry-btn",
                                IconName::RefreshCw,
                                i18n.t("core.updates.retry").into_owned(),
                                true,
                                theme,
                                move |window, cx| cb_retry(CoreUpdateAction::CheckNow, window, cx),
                            ))
                            .child(icon_action_button(
                                "updates-error-open-btn",
                                IconName::Download,
                                i18n.t("core.updates.open_releases").into_owned(),
                                false,
                                theme,
                                move |window, cx| {
                                    cb_open(
                                        CoreUpdateAction::OpenReleaseUrl(open_url.clone()),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                    )
                    .into_any_element(),
            )
        }
    };

    div()
        .w_full()
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(bg_color)
        .border_1()
        .border_color(border_color)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(identity_row)
        .child(section_divider(theme))
        .child(version_row)
        .child(section_divider(theme))
        .child(status_panel)
        .into_any_element()
}

fn render_idle_or_up_to_date(
    latest_version: Option<&str>,
    last_checked_epoch: Option<u64>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let status_text = if latest_version.is_some() {
        i18n.t("core.updates.up_to_date").into_owned()
    } else {
        i18n.t("core.updates.idle_desc").into_owned()
    };

    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(
                    if latest_version.is_some() {
                        IconName::Check
                    } else {
                        IconName::Download
                    },
                    ICON_SM,
                    if latest_version.is_some() {
                        rgb_to_hsla(theme.palette.colors.success, 1.0)
                    } else {
                        theme.text_muted
                    },
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(status_text),
                ),
        );

    if let Some(ts) = last_checked_epoch {
        let formatted = format_epoch_utc(ts);
        row = row.child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(i18n.t_args("core.updates.last_checked", &[("time", &formatted)])),
        );
    }

    row.into_any_element()
}

fn render_available_body(
    snapshot: &UpdateSnapshot,
    release: &crate::updater::ReleaseInfo,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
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
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(i18n.t_args(
                    "core.updates.available_title",
                    &[
                        ("current", &snapshot.current_version),
                        ("latest", &release.version),
                    ],
                )),
        );

    if release.prerelease {
        title_row = title_row.child(
            div()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(theme.palette.colors.warning, 0.22))
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb_to_hsla(theme.palette.colors.warning, 1.0))
                .child(i18n.t("core.updates.prerelease_badge").into_owned()),
        );
    }

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(title_row);

    if let Some(asset) = matched_asset {
        let size_str = format_bytes(asset.size);
        let sha_badge = if asset.sha256.is_some() {
            i18n.t("core.updates.sha_present").into_owned()
        } else {
            i18n.t("core.updates.sha_missing").into_owned()
        };
        col = col.child(
            div()
                .w_full()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(format!("{} · {size_str} · {sha_badge}", asset.filename)),
        );
    }

    if let Some(notes) = &release.notes
        && !notes.trim().is_empty()
    {
        col = col.child(
            div()
                .id("updates-release-notes")
                .w_full()
                .max_h(px(140.0))
                .overflow_y_scroll()
                .p(px(10.0))
                .rounded(px(7.0))
                .bg(theme.window_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(notes.clone())
                .smooth_scroll(),
        );
    }

    let mut buttons = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0));

    if matched_asset.is_some() {
        buttons = buttons.child(icon_action_button(
            "updates-download-btn",
            IconName::Download,
            i18n.t("core.updates.download_btn").into_owned(),
            true,
            theme,
            move |window, cx| cb_dl(CoreUpdateAction::DownloadUpdate, window, cx),
        ));
    }

    buttons = buttons
        .child(icon_action_button(
            "updates-notes-btn",
            IconName::Terminal,
            i18n.t("core.updates.release_notes").into_owned(),
            false,
            theme,
            move |window, cx| {
                cb_notes(
                    CoreUpdateAction::OpenReleaseUrl(release_url.clone()),
                    window,
                    cx,
                );
            },
        ))
        .child(icon_action_button(
            "updates-skip-btn",
            IconName::Close,
            i18n.t("core.updates.skip_version").into_owned(),
            false,
            theme,
            move |window, cx| {
                cb_skip(CoreUpdateAction::SkipVersion(skip_ver.clone()), window, cx);
            },
        ));

    col.child(buttons).into_any_element()
}

fn render_downloading_body(
    version: &str,
    downloaded: u64,
    total: Option<u64>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let frac = total.filter(|&t| t > 0).map_or(0.0, |t| {
        (downloaded as f64 / t as f64).clamp(0.0, 1.0) as f32
    });
    let pct = (frac * 100.0).round() as u32;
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
        .gap(px(9.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.t_args("core.updates.downloading", &[("version", version)])),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(progress_label),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(7.0))
                .rounded_full()
                .bg(theme.control_active_bg)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded_full()
                        .bg(theme.accent),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .justify_end()
                .child(icon_action_button(
                    "updates-cancel-dl-btn",
                    IconName::Close,
                    i18n.t("core.action.cancel").into_owned(),
                    false,
                    theme,
                    move |window, cx| cb_cancel(CoreUpdateAction::CancelDownload, window, cx),
                )),
        )
        .into_any_element()
}

fn render_ready_body(
    prepared: &crate::updater::PreparedUpdate,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let ok_color = rgb_to_hsla(theme.palette.colors.success, 1.0);
    let cb_install = on_action.clone();
    let cb_reveal = on_action.clone();
    let file_path = prepared.downloaded_path.clone();

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Check, ICON_SM, ok_color))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.t_args(
                            "core.updates.ready_title",
                            &[("version", &prepared.release.version)],
                        )),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(prepared.asset.filename.clone()),
        );

    let mut buttons = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0));

    if let Some(notice) = &prepared.manual_notice {
        col = col.child(
            div()
                .w_full()
                .p(px(9.0))
                .rounded(px(7.0))
                .bg(theme.window_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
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
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.subtle_border)
                    .text_size(px(10.5))
                    .text_color(theme.text)
                    .child(cmd.clone()),
            );
            buttons = buttons.child(icon_action_button(
                "updates-copy-cmd-btn",
                IconName::Copy,
                i18n.t("core.updates.copy_command").into_owned(),
                true,
                theme,
                move |window, cx| {
                    cb_copy(CoreUpdateAction::CopyCommand(cmd_copy.clone()), window, cx);
                },
            ));
        }
    } else if prepared.install_kind.supports_in_place_restart() {
        buttons = buttons.child(icon_action_button(
            "updates-install-restart-btn",
            IconName::Download,
            i18n.t("core.updates.install_restart").into_owned(),
            true,
            theme,
            move |window, cx| cb_install(CoreUpdateAction::InstallAndRestart, window, cx),
        ));
    } else {
        buttons = buttons.child(icon_action_button(
            "updates-apply-manual-btn",
            IconName::Folder,
            i18n.t("core.updates.prepare_manual").into_owned(),
            true,
            theme,
            move |window, cx| cb_install(CoreUpdateAction::InstallAndRestart, window, cx),
        ));
    }

    buttons = buttons.child(icon_action_button(
        "updates-reveal-file-btn",
        IconName::Folder,
        i18n.t("core.updates.reveal_file").into_owned(),
        false,
        theme,
        move |window, cx| {
            cb_reveal(CoreUpdateAction::RevealFile(file_path.clone()), window, cx);
        },
    ));

    col.child(buttons).into_any_element()
}

fn render_preferences_section(
    settings: &UpdateSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let cb_toggle = on_action.clone();
    let next_auto = !settings.auto_check;

    let cb_stable = on_action.clone();
    let cb_pre = on_action.clone();
    let channel_track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "update-channel-stable",
            i18n.t("core.updates.channel.stable").into_owned(),
            None,
            settings.channel == UpdateChannel::Stable,
            theme,
            move |window, cx| {
                cb_stable(
                    CoreUpdateAction::SetChannel(UpdateChannel::Stable),
                    window,
                    cx,
                );
            },
        ))
        .child(segmented_option(
            "update-channel-prerelease",
            i18n.t("core.updates.channel.prerelease").into_owned(),
            None,
            settings.channel == UpdateChannel::Prerelease,
            theme,
            move |window, cx| {
                cb_pre(
                    CoreUpdateAction::SetChannel(UpdateChannel::Prerelease),
                    window,
                    cx,
                );
            },
        ));

    let presets: [(u32, &str); 3] = [
        (6, "core.updates.interval.6h"),
        (24, "core.updates.interval.24h"),
        (168, "core.updates.interval.168h"),
    ];
    let mut interval_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (hours, key) in presets {
        let cb = on_action.clone();
        interval_chips = interval_chips.child(quiet_chip(
            format!("update-interval-{hours}"),
            i18n.t(key).into_owned(),
            settings.check_interval_hours == hours,
            !settings.auto_check,
            theme,
            move |window, cx| cb(CoreUpdateAction::SetIntervalHours(hours), window, cx),
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(toggle_row(
            "toggle-auto-update-check",
            i18n.t("core.updates.auto_check").into_owned(),
            i18n.t("core.updates.auto_check_desc").into_owned(),
            settings.auto_check,
            theme,
            move |window, cx| cb_toggle(CoreUpdateAction::SetAutoCheck(next_auto), window, cx),
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_header(
                    i18n.t("core.updates.channel.section").into_owned(),
                    None,
                    theme,
                ))
                .child(channel_track),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_header(
                    i18n.t("core.updates.interval.section").into_owned(),
                    None,
                    theme,
                ))
                .child(interval_chips),
        )
        .into_any_element()
}

fn render_skipped_version_banner(
    skipped: &str,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let cb_clear = on_action.clone();
    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t_args("core.updates.skipped_hint", &[("version", skipped)])),
        )
        .child(icon_action_button(
            "updates-clear-skipped-btn",
            IconName::RotateCcw,
            i18n.t("core.updates.clear_skipped").into_owned(),
            false,
            theme,
            move |window, cx| cb_clear(CoreUpdateAction::ClearSkippedVersion, window, cx),
        ))
        .into_any_element()
}

fn render_build_info_section(
    snapshot: &UpdateSnapshot,
    active_plugins: usize,
    total_plugins: usize,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let install_label = i18n.t(snapshot.install_kind.label_i18n_key()).into_owned();
    let plugins_value = if total_plugins == 0 {
        i18n.t("core.about.plugins_pure_core").into_owned()
    } else {
        let active_str = active_plugins.to_string();
        let total_str = total_plugins.to_string();
        i18n.t_args(
            "core.about.plugins_active",
            &[("active", &active_str), ("total", &total_str)],
        )
    };
    let diagnostic_summary = format!(
        "Pawsh v{} ({}, {}, {})",
        snapshot.current_version, snapshot.platform.target, install_label, plugins_value
    );
    let cb_copy = on_action.clone();

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(i18n.t("core.about.info_section").into_owned()),
        )
        .child(icon_action_button(
            "about-copy-info-btn",
            IconName::Copy,
            i18n.t("core.about.copy_info").into_owned(),
            false,
            theme,
            move |window, cx| {
                cb_copy(
                    CoreUpdateAction::CopyCommand(diagnostic_summary.clone()),
                    window,
                    cx,
                );
            },
        ));

    let rows: [(String, String); 5] = [
        (
            i18n.t("core.about.version").into_owned(),
            format!("v{}", snapshot.current_version),
        ),
        (
            i18n.t("core.about.target").into_owned(),
            snapshot.platform.target.to_string(),
        ),
        (
            i18n.t("core.about.distribution").into_owned(),
            install_label,
        ),
        (i18n.t("core.about.plugins").into_owned(), plugins_value),
        (
            i18n.t("core.about.license").into_owned(),
            i18n.t("core.about.license_value").into_owned(),
        ),
    ];

    let mut card = div()
        .w_full()
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (idx, (label, value)) in rows.into_iter().enumerate() {
        let mut row = div()
            .w_full()
            .px(px(11.0))
            .py(px(7.5))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(value),
            );
        if idx > 0 {
            row = row.border_t_1().border_color(theme.divider_hairline);
        }
        card = card.child(row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(card)
        .into_any_element()
}

fn render_links_row(
    snapshot: &UpdateSnapshot,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreUpdateCallback,
) -> AnyElement {
    let links: [(&str, IconName, &str, String); 4] = [
        (
            "about-link-website",
            IconName::Sparkles,
            "core.about.link.website",
            PROJECT_WEBSITE_URL.to_string(),
        ),
        (
            "about-link-github",
            IconName::Terminal,
            "core.about.link.github",
            PROJECT_GITHUB_URL.to_string(),
        ),
        (
            "about-link-releases",
            IconName::Download,
            "core.about.link.releases",
            snapshot.releases_url.clone(),
        ),
        (
            "about-link-issues",
            IconName::ShieldAlert,
            "core.about.link.issues",
            PROJECT_ISSUES_URL.to_string(),
        ),
    ];

    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.0));
    for (id, icon, label_key, url) in links {
        let cb = on_action.clone();
        row = row.child(icon_action_button(
            id,
            icon,
            i18n.t(label_key).into_owned(),
            false,
            theme,
            move |window, cx| cb(CoreUpdateAction::OpenReleaseUrl(url.clone()), window, cx),
        ));
    }

    let mut col = div().w_full().flex().flex_col().gap(px(8.0)).child(row);
    if snapshot.is_auto_updater_enabled() {
        col = col.child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(i18n.t_args("core.updates.repo_label", &[("repo", &snapshot.repo)])),
        );
    }
    col.into_any_element()
}
