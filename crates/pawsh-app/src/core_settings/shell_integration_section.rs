//! `Shell Integration` preferences section for Core's `Terminal` settings tab:
//! `auto | manual | off` injection mode selector and safe, previewable legacy RC-patch cleanup.

use crate::core_settings::{CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState};
use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, SectionHeader, SegmentedControl,
    SegmentedItem, SettingRow, SettingsGroup, Tone,
};
use pawsh_config::{ShellIntegrationMode, TerminalSettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;

/// Renders the `SHELL INTEGRATION` section inside Core's `Terminal` preferences tab.
pub(crate) fn render_shell_integration_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mode = terminal.shell_integration;

    let mode_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ShellIntegrationModeAuto)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ShellIntegrationModeManual)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ShellIntegrationModeOff)),
    ];
    let cb_mode = on_action.clone();
    let mode_segmented = SegmentedControl::new(
        "term-shell-integration-mode-segmented",
        mode_items,
        mode.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_mode(
            CoreTerminalAction::SetShellIntegrationMode(ShellIntegrationMode::from_index(idx)),
            window,
            cx,
        );
    });

    let mode_desc_key = match mode {
        ShellIntegrationMode::Auto => AppSettingsKey::ShellIntegrationModeDescAuto,
        ShellIntegrationMode::Manual => AppSettingsKey::ShellIntegrationModeDescManual,
        ShellIntegrationMode::Off => AppSettingsKey::ShellIntegrationModeDescOff,
    };

    let busy = ui.legacy_rc_scanning || ui.legacy_rc_removing;
    let has_scanned = ui.legacy_rc_scan_report.is_some();
    let has_removable = ui
        .legacy_rc_scan_report
        .as_ref()
        .is_some_and(pawsh_term::LegacyRcScanReport::has_removable);

    let scan_label = if ui.legacy_rc_scanning {
        i18n.msg_shared(AppSettingsKey::ShellIntegrationScanning)
    } else if has_scanned {
        i18n.msg_shared(AppSettingsKey::ShellIntegrationRescanBtn)
    } else {
        i18n.msg_shared(AppSettingsKey::ShellIntegrationScanBtn)
    };
    let cb_scan = on_action.clone();
    let scan_btn = Button::new("term-legacy-rc-scan-btn", scan_label, comp)
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::RefreshCw)
        .disabled(busy)
        .motion(*motion)
        .on_click(move |window, cx| {
            cb_scan(CoreTerminalAction::ScanLegacyRcPatches, window, cx);
        });

    let mut action_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(comp.metrics.form_field_gap))
        .child(scan_btn);

    if has_removable {
        let remove_label = if ui.legacy_rc_removing {
            i18n.msg_shared(AppSettingsKey::ShellIntegrationRemoving)
        } else {
            i18n.msg_shared(AppSettingsKey::ShellIntegrationRemoveBtn)
        };
        let cb_remove = on_action.clone();
        action_row = action_row.child(
            Button::new("term-legacy-rc-remove-btn", remove_label, comp)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .disabled(busy)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_remove(CoreTerminalAction::RemoveLegacyRcPatches, window, cx);
                }),
        );
    }

    let mut migration_body = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(comp.metrics.form_field_gap + 2.0))
        .child(action_row);

    if let Some(ref removal) = ui.legacy_rc_removal_report {
        if let Some((path, err)) = removal.first_error() {
            let path_str = path.display().to_string();
            migration_body = migration_body.child(
                Banner::new(
                    "term-legacy-rc-removal-error",
                    i18n.fmt_shared(AppSettingsKey::shell_integration_legacy_error(
                        &path_str, err,
                    )),
                    comp,
                )
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(*motion),
            );
        } else if removal.removed_count() > 0 {
            let files = removal.removed_labels().join(", ");
            migration_body = migration_body.child(
                Banner::new(
                    "term-legacy-rc-removal-ok",
                    i18n.fmt_shared(AppSettingsKey::shell_integration_legacy_removed(&files)),
                    comp,
                )
                .tone(Tone::Success)
                .icon(IconName::Check)
                .motion(*motion),
            );
        }
    }

    if let Some(ref scan) = ui.legacy_rc_scan_report {
        for (idx, (path, err)) in scan.read_errors.iter().enumerate() {
            let path_str = path.display().to_string();
            migration_body = migration_body.child(
                Banner::new(
                    ("term-legacy-rc-scan-error", idx),
                    i18n.fmt_shared(AppSettingsKey::shell_integration_legacy_error(
                        &path_str, err,
                    )),
                    comp,
                )
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(*motion),
            );
        }

        let removable = scan.removable_count();
        if should_show_legacy_clean_banner(scan, ui.legacy_rc_removal_report.as_ref()) {
            migration_body = migration_body.child(
                Banner::new(
                    "term-legacy-rc-clean-banner",
                    i18n.msg_shared(AppSettingsKey::ShellIntegrationLegacyNoneFound),
                    comp,
                )
                .tone(Tone::Success)
                .icon(IconName::Check)
                .motion(*motion),
            );
        } else if !scan.matches.is_empty() {
            if removable > 0 {
                migration_body = migration_body.child(
                    Banner::new(
                        "term-legacy-rc-found-banner",
                        i18n.fmt_shared(AppSettingsKey::shell_integration_legacy_found_summary(
                            removable,
                        )),
                        comp,
                    )
                    .tone(Tone::Warning)
                    .icon(IconName::AlertTriangle)
                    .motion(*motion),
                );
            }

            let mono_font = SharedString::from(terminal.font_family.clone());
            let mut preview_list = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(4.0));

            for item in &scan.matches {
                let badge = if item.malformed {
                    Badge::new(
                        i18n.msg_shared(AppSettingsKey::ShellIntegrationLegacyMalformedBadge),
                        comp,
                    )
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs)
                } else {
                    Badge::new(
                        i18n.fmt_shared(AppSettingsKey::shell_integration_legacy_lines_badge(
                            item.removed_lines,
                        )),
                        comp,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs)
                };

                preview_list = preview_list.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .px(ui_rem(comp.metrics.row_pad_x - 2.0))
                        .py(ui_rem(5.0))
                        .rounded(ui_rem(comp.radius_sm))
                        .bg(theme.control_bg)
                        .border_1()
                        .border_color(theme.subtle_border)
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
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(ui_rem(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text)
                                        .child(item.label.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(ui_rem(0.0))
                                        .font_family(mono_font.clone())
                                        .text_size(ui_rem(10.5))
                                        .text_color(theme.text_muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(item.path.display().to_string()),
                                ),
                        )
                        .child(badge),
                );
            }

            migration_body = migration_body.child(preview_list);
        }
    }

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-shell-integration-mode-row",
                i18n.msg_shared(AppSettingsKey::ShellIntegrationModeLabel),
                comp,
            )
            .subtitle(i18n.msg_shared(mode_desc_key))
            .stacked(true)
            .control(mode_segmented)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "term-shell-integration-legacy-row",
                i18n.msg_shared(AppSettingsKey::ShellIntegrationLegacyLabel),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::ShellIntegrationLegacySubtitle))
            .stacked(true)
            .control(migration_body)
            .motion(*motion),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::ShellIntegrationSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

/// Only report shell profiles as "already clean" when the scan found zero legacy matches AND
/// encountered zero file read errors (and no removal result banner is already displayed).
fn should_show_legacy_clean_banner(
    scan: &pawsh_term::LegacyRcScanReport,
    removal: Option<&pawsh_term::LegacyRcRemovalReport>,
) -> bool {
    scan.matches.is_empty()
        && scan.read_errors.is_empty()
        && removal.is_none_or(|r| r.removed_count() == 0 && r.error_count() == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::init_app_i18n;
    use pawsh_core::{I18nRegistry, Locale, SurfaceStyle, ThemePalette};
    use pawsh_term::{LegacyRcMatch, LegacyRcRemovalReport, LegacyRcScanReport, RcFileShell};
    use std::path::PathBuf;
    use std::rc::Rc;

    #[test]
    fn shell_integration_section_renders_all_modes_and_migration_states_bilingual_and_high_contrast()
     {
        for locale in [Locale::En, Locale::ZhCn] {
            let _ = init_app_i18n(Some(locale));
            let reg = I18nRegistry::with_core_bundles(locale);
            reg.register_bundles(
                &pawsh_core::PluginId::new(crate::i18n::APP_I18N_OWNER),
                crate::i18n::APP_BUNDLES,
            );
            let i18n = reg.snapshot();
            let themes = [
                ResolvedTheme::core_default(),
                ResolvedTheme::resolve(
                    &ThemePalette::core_high_contrast_dark(),
                    &SurfaceStyle::core_opaque(),
                )
                .into(),
            ];
            let cb: CoreTerminalCallback = Rc::new(|_, _, _| {});

            for theme in &themes {
                for mode in ShellIntegrationMode::ALL {
                    let term = TerminalSettings {
                        shell_integration: mode,
                        ..TerminalSettings::default()
                    };
                    let mut ui = CoreTerminalUiState::default();
                    let _ = render_shell_integration_section(
                        &ui,
                        &term,
                        &i18n,
                        theme,
                        &MotionPolicy::instant(),
                        &cb,
                    );

                    ui.legacy_rc_scan_report = Some(LegacyRcScanReport {
                        scanned_files: 2,
                        matches: vec![
                            LegacyRcMatch {
                                shell: RcFileShell::Zsh,
                                label: "~/.zshrc".to_string(),
                                path: PathBuf::from("/tmp/.zshrc"),
                                removed_lines: 18,
                                block_count: 1,
                                malformed: false,
                                preview_snippet: "preview".to_string(),
                            },
                            LegacyRcMatch {
                                shell: RcFileShell::Fish,
                                label: "~/.config/fish/config.fish".to_string(),
                                path: PathBuf::from("/tmp/config.fish"),
                                removed_lines: 0,
                                block_count: 1,
                                malformed: true,
                                preview_snippet: "malformed".to_string(),
                            },
                        ],
                        read_errors: Vec::new(),
                    });
                    ui.legacy_rc_removal_report = Some(LegacyRcRemovalReport::default());
                    let _ = render_shell_integration_section(
                        &ui,
                        &term,
                        &i18n,
                        theme,
                        &MotionPolicy::balanced(),
                        &cb,
                    );

                    // Non-empty `read_errors` with empty `matches` must NOT report "already clean"
                    // and must render cleanly with Danger error banners in both locales and HC.
                    let unreadable_scan = LegacyRcScanReport {
                        scanned_files: 1,
                        matches: Vec::new(),
                        read_errors: vec![(
                            PathBuf::from("/tmp/.zshrc"),
                            "permission denied".to_string(),
                        )],
                    };
                    assert!(!should_show_legacy_clean_banner(&unreadable_scan, None));
                    ui.legacy_rc_scan_report = Some(unreadable_scan);
                    ui.legacy_rc_removal_report = None;
                    let _ = render_shell_integration_section(
                        &ui,
                        &term,
                        &i18n,
                        theme,
                        &MotionPolicy::instant(),
                        &cb,
                    );

                    // Clean scan with zero matches AND zero read errors shows the clean banner.
                    let clean_scan = LegacyRcScanReport {
                        scanned_files: 2,
                        matches: Vec::new(),
                        read_errors: Vec::new(),
                    };
                    assert!(should_show_legacy_clean_banner(&clean_scan, None));
                    ui.legacy_rc_scan_report = Some(clean_scan);
                    let _ = render_shell_integration_section(
                        &ui,
                        &term,
                        &i18n,
                        theme,
                        &MotionPolicy::instant(),
                        &cb,
                    );
                }
            }
        }
    }
}
