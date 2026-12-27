//! Persistent bilingual workbench banner displayed when `config.toml` fails to parse and
//! `ConfigStore` enters read-only recovery mode (`P1.2`).
//!
//! Displays the TOML error with 1-indexed line & column badge (when available) plus the preserved
//! backup filename, and exposes non-blocking **Open file**, **Reload**, and **Reset to defaults**
//! actions compatible with `DensityMetrics`, `ui_rem`, High-Contrast themes, and screen readers.

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_CONFIG_RECOVERY_OPEN, A11Y_NODE_CONFIG_RECOVERY_RELOAD,
    A11Y_NODE_CONFIG_RECOVERY_RESET,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use pawsh_components::{
    AcrylicBackdrop, AcrylicSurfaceKind, Badge, Button, ButtonVariant, ControlSize, Tone,
};
use pawsh_config::ConfigRecoveryState;
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;

/// Maximum displayed error-message characters inside the persistent banner so pathological
/// TOML diagnostics never expand the banner vertically over the terminal viewport.
pub const MAX_BANNER_ERROR_CHARS: usize = 120;

/// User actions triggered from the persistent configuration recovery banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigRecoveryAction {
    OpenFile,
    Reload,
    ResetToDefaults,
}

pub type ConfigRecoveryCallback = Rc<dyn Fn(ConfigRecoveryAction, &mut Window, &mut App)>;

/// Bundled render properties for [`render_config_recovery_banner`].
pub struct ConfigRecoveryBannerProps<'a> {
    pub recovery: &'a ConfigRecoveryState,
    pub busy: bool,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Non-shell OS command specification built for opening `config.toml` in the user's editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenConfigCommand {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// Sanitizes and bounds a raw diagnostic error string for compact banner & toast display.
#[must_use]
pub fn sanitize_error_snippet(raw: &str, max_chars: usize) -> String {
    let mut normalized = String::new();
    for token in raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
    {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(token);
    }
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let keep = max_chars.saturating_sub(1);
    let truncated: String = normalized.chars().take(keep).collect();
    format!("{}…", truncated.trim_end())
}

/// Formats the localized detail line showing the sanitized parse error plus the preserved
/// backup filename (or read-only auto-save notice when no backup file was created).
#[must_use]
pub fn format_recovery_detail(recovery: &ConfigRecoveryState, i18n: &I18nSnapshot) -> String {
    let err = sanitize_error_snippet(&recovery.error_message, MAX_BANNER_ERROR_CHARS);
    if let Some(backup_name) = recovery.backup_file_name() {
        i18n.fmt(WorkbenchKey::config_recovery_detail_with_backup(
            err.as_str(),
            backup_name,
        ))
    } else {
        i18n.fmt(WorkbenchKey::config_recovery_detail_no_backup(err.as_str()))
    }
}

/// Formats a concise localized reload-failure toast message including line & column when known.
#[must_use]
pub fn format_recovery_reload_error(recovery: &ConfigRecoveryState, i18n: &I18nSnapshot) -> String {
    let err = sanitize_error_snippet(&recovery.error_message, MAX_BANNER_ERROR_CHARS);
    if let Some((line, col)) = recovery.location() {
        i18n.fmt(WorkbenchKey::config_recovery_reload_failed_loc(
            line,
            col,
            err.as_str(),
        ))
    } else {
        i18n.fmt(WorkbenchKey::config_recovery_reload_failed(err.as_str()))
    }
}

/// Builds a safe, direct-argv OS opener command for `path` without ever invoking a shell.
pub fn build_open_config_file_command(path: &Path) -> Result<OpenConfigCommand, String> {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("configuration file path is empty".to_string());
    }
    let mut arg = trimmed.to_string();
    if arg.starts_with('-') {
        arg.insert_str(0, "./");
    }

    #[cfg(target_os = "macos")]
    {
        Ok(OpenConfigCommand {
            program: "open",
            args: vec![arg],
        })
    }

    #[cfg(target_os = "windows")]
    {
        Ok(OpenConfigCommand {
            program: "rundll32.exe",
            args: vec!["url.dll,FileProtocolHandler".to_string(), arg],
        })
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(OpenConfigCommand {
            program: "xdg-open",
            args: vec![arg],
        })
    }
}

/// Opens `path` in the OS default editor/application. Intended to run exclusively on a
/// background executor thread so the UI thread is never blocked.
pub fn open_config_file_in_os_editor(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("file not found: {}", path.display()));
    }
    let cmd = build_open_config_file_command(path)?;

    #[cfg(target_os = "macos")]
    {
        let status = Command::new(cmd.program)
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
        // Fallback when macOS has no registered handler for `.toml`: open in default text editor.
        let fallback_status = Command::new("open")
            .arg("-t")
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| err.to_string())?;
        if fallback_status.success() {
            Ok(())
        } else {
            Err(format!("open exited with status {fallback_status}"))
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        Command::new(cmd.program)
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|err| err.to_string())
    }
}

/// Renders the persistent bilingual read-only configuration recovery banner for `PawshWorkbench`.
pub fn render_config_recovery_banner(
    props: &ConfigRecoveryBannerProps<'_>,
    on_action: &ConfigRecoveryCallback,
) -> AnyElement {
    let comp = &props.theme.components;
    let m = comp.metrics;
    let (tone_bg, tone_fg, tone_border) = comp.tone_colors(Tone::Danger);

    let pad_x = m.row_pad_x;
    let pad_y = m.scale_custom_pad(8.0, 5.0);
    let section_gap = m.scale_custom_gap(10.0, 6.0);
    let btn_gap = m.scale_custom_gap(6.0, 4.0);

    let title = props.i18n.msg_shared(WorkbenchKey::ConfigRecoveryTitle);
    let detail = format_recovery_detail(props.recovery, props.i18n);
    let a11y_label = props
        .i18n
        .fmt_shared(WorkbenchKey::config_recovery_banner_a11y(detail.as_str()));

    let mut title_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone_fg)
                .child(title),
        );

    if let Some((line, col)) = props.recovery.location() {
        let loc_label = props
            .i18n
            .fmt_shared(WorkbenchKey::config_recovery_location(line, col));
        title_row = title_row.child(
            div().flex_shrink_0().child(
                Badge::new(loc_label, comp)
                    .tone(Tone::Danger)
                    .monospace(true)
                    .size(ControlSize::Xs),
            ),
        );
    }

    let text_block = div()
        .flex_1()
        .min_w(ui_rem(320.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(ui_rem(8.0))
        .child(div().pt(ui_rem(1.0)).flex_shrink_0().child(render_icon(
            IconName::AlertTriangle,
            ICON_SM,
            tone_fg,
        )))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(title_row)
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .text_color(comp.text)
                        .child(detail),
                ),
        );

    let open_label = props.i18n.msg_shared(WorkbenchKey::ConfigRecoveryOpenFile);
    let reload_label = props.i18n.msg_shared(WorkbenchKey::ConfigRecoveryReload);
    let reset_label = props.i18n.msg_shared(WorkbenchKey::ConfigRecoveryReset);
    let open_tooltip = props.recovery.config_path.display().to_string();

    let cb_open = on_action.clone();
    let cb_reload = on_action.clone();
    let cb_reset = on_action.clone();

    let actions_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(btn_gap))
        .flex_shrink_0()
        .child(
            Button::new("config-recovery-open-btn", open_label.clone(), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::ExternalLink)
                .tooltip(open_tooltip)
                .a11y_label(open_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_CONFIG_RECOVERY_OPEN))
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_open(ConfigRecoveryAction::OpenFile, window, cx);
                }),
        )
        .child(
            Button::new("config-recovery-reload-btn", reload_label.clone(), comp)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Xs)
                .icon(IconName::RefreshCw)
                .disabled(props.busy)
                .a11y_label(reload_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_CONFIG_RECOVERY_RELOAD))
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_reload(ConfigRecoveryAction::Reload, window, cx);
                }),
        )
        .child(
            Button::new("config-recovery-reset-btn", reset_label.clone(), comp)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Xs)
                .icon(IconName::RotateCcw)
                .disabled(props.busy)
                .a11y_label(reset_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_CONFIG_RECOVERY_RESET))
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_reset(ConfigRecoveryAction::ResetToDefaults, window, cx);
                }),
        );

    let content_row = div()
        .relative()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(pad_x))
        .py(ui_rem(pad_y))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(section_gap))
        .child(text_block)
        .child(actions_row);

    div()
        .id("pawsh-config-recovery-banner")
        .role(gpui_kit::Role::Alert)
        .aria_label(a11y_label)
        .w_full()
        .min_w(ui_rem(0.0))
        .flex_shrink_0()
        .relative()
        .overflow_hidden()
        .bg(props.theme.titlebar_bg)
        .border_b_1()
        .border_color(tone_border)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            props.theme.titlebar_bg,
            comp,
        ))
        .child(div().absolute().inset_0().bg(tone_bg))
        .child(content_row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, PluginId};
    use std::path::PathBuf;

    fn local_app_i18n(locale: Locale) -> I18nSnapshot {
        let reg = I18nRegistry::with_core_bundles(locale);
        reg.register_bundles(
            &PluginId::new(crate::i18n::APP_I18N_OWNER),
            crate::i18n::APP_BUNDLES,
        );
        reg.snapshot().as_ref().clone()
    }

    #[test]
    fn sanitize_error_snippet_collapses_control_chars_and_bounds_length() {
        let messy = "expected `]`\n\tat\tline 3\r\nmore";
        assert_eq!(
            sanitize_error_snippet(messy, 80),
            "expected `]` at line 3 more"
        );

        let long = "x".repeat(400);
        let bounded = sanitize_error_snippet(&long, 40);
        assert!(bounded.chars().count() <= 40);
        assert!(bounded.ends_with('…'));
    }

    #[test]
    fn format_recovery_detail_and_reload_error_are_bilingual() {
        let state = ConfigRecoveryState {
            config_path: PathBuf::from("/tmp/pawsh/config.toml"),
            backup_path: Some(PathBuf::from(
                "/tmp/pawsh/config.toml.broken-20261226-120105",
            )),
            error_message: "invalid type: string \"oops\", expected f32".to_string(),
            error_line: Some(4),
            error_column: Some(13),
        };

        let en = local_app_i18n(Locale::En);
        let en_detail = format_recovery_detail(&state, &en);
        assert!(en_detail.contains("config.toml.broken-20261226-120105"));
        assert!(en_detail.contains("invalid type"));
        let en_reload = format_recovery_reload_error(&state, &en);
        assert!(en_reload.contains("line 4, col 13"));

        let zh = local_app_i18n(Locale::ZhCn);
        let zh_detail = format_recovery_detail(&state, &zh);
        assert!(zh_detail.contains("config.toml.broken-20261226-120105"));
        assert!(zh_detail.contains("备份已保存至"));
        let zh_reload = format_recovery_reload_error(&state, &zh);
        assert!(zh_reload.contains("第 4 行第 13 列"));
    }

    #[test]
    fn build_open_config_file_command_rejects_empty_and_guards_leading_dash() {
        let _ = build_open_config_file_command(Path::new("")).expect_err("empty path must fail");

        let normal = build_open_config_file_command(Path::new("/tmp/pawsh/config.toml"))
            .expect("valid path");
        assert!(
            matches!(normal.program, "open" | "rundll32.exe" | "xdg-open"),
            "unexpected launcher program: {}",
            normal.program
        );
        assert!(
            normal
                .args
                .last()
                .is_some_and(|arg| arg == "/tmp/pawsh/config.toml")
        );

        let dash = build_open_config_file_command(Path::new("-weird.toml")).expect("dash path");
        assert!(dash.args.last().is_some_and(|arg| arg == "./-weird.toml"));
    }
}
