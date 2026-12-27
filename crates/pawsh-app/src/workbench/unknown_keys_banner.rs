//! Dismissible bilingual workbench warning banner displayed when `config.toml` loads
//! successfully with non-fatal unknown keys or a newer `config_version` (`P6.4`).
//!
//! Preserves forward compatibility (never blocks config loading), lists detected unknown keys
//! compactly, offers **Open `config.toml`** and **Dismiss** actions, clears automatically when
//! fixed on hot-reload, and respects `DensityMetrics`, `ui_rem`, all 4 High-Contrast themes,
//! screen readers, and `--no-default-features`.

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{A11Y_NODE_UNKNOWN_KEYS_DISMISS, A11Y_NODE_UNKNOWN_KEYS_OPEN};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use pawsh_components::{
    AcrylicBackdrop, AcrylicSurfaceKind, Badge, Button, ButtonVariant, ControlSize, Tone,
};
use pawsh_config::{CURRENT_CONFIG_VERSION, ConfigLoadReport};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::path::Path;
use std::rc::Rc;

/// Maximum unknown key paths printed inline inside the banner before appending `(+N more)`.
pub const MAX_INLINE_UNKNOWN_KEYS: usize = 4;

/// User actions emitted by [`render_unknown_keys_banner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownKeysBannerAction {
    OpenConfig,
    Dismiss,
}

pub type UnknownKeysBannerCallback = Rc<dyn Fn(UnknownKeysBannerAction, &mut Window, &mut App)>;

/// Bundled render properties for [`render_unknown_keys_banner`].
pub struct UnknownKeysBannerProps<'a> {
    pub report: &'a ConfigLoadReport,
    pub config_path: &'a Path,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Formats the localized detail line summarizing unknown keys and/or future schema version.
#[must_use]
pub fn format_unknown_keys_detail(report: &ConfigLoadReport, i18n: &I18nSnapshot) -> String {
    if !report.unknown_keys.is_empty() {
        let (joined, remaining) = report.unknown_keys.preview_keys(MAX_INLINE_UNKNOWN_KEYS);
        if remaining > 0 {
            i18n.fmt(WorkbenchKey::config_unknown_keys_detail_more(
                joined.as_str(),
                remaining,
            ))
        } else {
            i18n.fmt(WorkbenchKey::config_unknown_keys_detail(joined.as_str()))
        }
    } else if let Some(file_ver) = report.future_config_version {
        i18n.fmt(WorkbenchKey::config_unknown_keys_future_detail(
            file_ver,
            CURRENT_CONFIG_VERSION,
        ))
    } else {
        String::new()
    }
}

/// Renders the dismissible bilingual warning banner for unknown `config.toml` keys / future schema
/// versions inside `PawshWorkbench`.
pub fn render_unknown_keys_banner(
    props: &UnknownKeysBannerProps<'_>,
    on_action: &UnknownKeysBannerCallback,
) -> AnyElement {
    let comp = &props.theme.components;
    let m = comp.metrics;
    let (tone_bg, tone_fg, tone_border) = comp.tone_colors(Tone::Warning);

    let pad_x = m.row_pad_x;
    let pad_y = m.scale_custom_pad(8.0, 5.0);
    let section_gap = m.scale_custom_gap(10.0, 6.0);
    let btn_gap = m.scale_custom_gap(6.0, 4.0);

    let title = if props.report.unknown_keys.is_empty() {
        props
            .i18n
            .msg_shared(WorkbenchKey::ConfigUnknownKeysFutureTitle)
    } else {
        props.i18n.msg_shared(WorkbenchKey::ConfigUnknownKeysTitle)
    };
    let detail = format_unknown_keys_detail(props.report, props.i18n);
    let a11y_label = props
        .i18n
        .fmt_shared(WorkbenchKey::config_unknown_keys_banner_a11y(
            detail.as_str(),
        ));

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

    if !props.report.unknown_keys.is_empty() {
        let count_label = props
            .i18n
            .fmt_shared(WorkbenchKey::config_unknown_keys_count_badge(
                props.report.unknown_keys.total_count,
            ));
        title_row = title_row.child(
            div().flex_shrink_0().child(
                Badge::new(count_label, comp)
                    .tone(Tone::Warning)
                    .monospace(true)
                    .size(ControlSize::Xs),
            ),
        );
    }

    if let Some(file_ver) = props.report.future_config_version {
        let ver_label = props
            .i18n
            .fmt_shared(WorkbenchKey::config_unknown_keys_future_badge(
                file_ver,
                CURRENT_CONFIG_VERSION,
            ));
        title_row = title_row.child(
            div().flex_shrink_0().child(
                Badge::new(ver_label, comp)
                    .tone(Tone::Warning)
                    .monospace(true)
                    .size(ControlSize::Xs),
            ),
        );
    }

    let text_block = div()
        .flex_1()
        .min_w(ui_rem(280.0))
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

    let open_label = props
        .i18n
        .msg_shared(WorkbenchKey::ConfigUnknownKeysOpenConfig);
    let dismiss_label = props
        .i18n
        .msg_shared(WorkbenchKey::ConfigUnknownKeysDismiss);
    let open_tooltip = props.config_path.display().to_string();

    let cb_open = on_action.clone();
    let cb_dismiss = on_action.clone();

    let actions_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(btn_gap))
        .flex_shrink_0()
        .child(
            Button::new("unknown-keys-open-config-btn", open_label.clone(), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::ExternalLink)
                .tooltip(open_tooltip)
                .a11y_label(open_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_UNKNOWN_KEYS_OPEN))
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_open(UnknownKeysBannerAction::OpenConfig, window, cx);
                }),
        )
        .child(
            Button::new("unknown-keys-dismiss-btn", dismiss_label.clone(), comp)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::Close)
                .a11y_label(dismiss_label)
                .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_UNKNOWN_KEYS_DISMISS))
                .motion(props.motion)
                .on_click(move |window, cx| {
                    cb_dismiss(UnknownKeysBannerAction::Dismiss, window, cx);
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
        .id("pawsh-unknown-keys-banner")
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
    use crate::i18n::{APP_BUNDLES, APP_I18N_OWNER};
    use pawsh_config::UnknownKeysReport;
    use pawsh_core::{I18nRegistry, Locale, PluginId};

    #[test]
    fn format_unknown_keys_detail_is_bilingual_and_truncates_extra_keys() {
        let report = ConfigLoadReport {
            unknown_keys: UnknownKeysReport {
                keys: vec![
                    "terminal.typo_a".to_string(),
                    "terminal.typo_b".to_string(),
                    "ui.bad_flag".to_string(),
                    "window.extra".to_string(),
                    "logging.bogus".to_string(),
                ],
                total_count: 7,
            },
            ..ConfigLoadReport::default()
        };

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let en = reg.snapshot();
        let en_detail = format_unknown_keys_detail(&report, &en);
        assert!(en_detail.contains("terminal.typo_a"));
        assert!(en_detail.contains("+3 more"));

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        let zh_detail = format_unknown_keys_detail(&report, &zh);
        assert!(zh_detail.contains("terminal.typo_a"));
        assert!(zh_detail.contains("另有 3 项"));
    }
}
