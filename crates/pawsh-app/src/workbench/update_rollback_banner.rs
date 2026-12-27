//! Persistent bilingual post-update rollback notice banner (`P6.2`).
//!
//! Displayed cleanly at the top of `PawshWorkbench` whenever an automatic post-update health-check
//! rollback restored the previous version (`rollback-notice.json`). Uses `DensityMetrics`,
//! `ui_rem`, High-Contrast-safe `Tone::Warning` tokens, and accessibility wiring.

use crate::i18n::WorkbenchKey;
use crate::updater::RollbackNotice;
use crate::workbench::a11y::{
    A11Y_NODE_UPDATE_ROLLBACK_DISMISS, A11Y_NODE_UPDATE_ROLLBACK_RELEASES,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Styled, Window, div, px,
};
use pawsh_components::{Button, ButtonVariant, ControlSize, Tone};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::rc::Rc;

/// Interactive actions emitted by [`render_update_rollback_banner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateRollbackBannerAction {
    OpenReleases,
    Dismiss,
}

pub type UpdateRollbackBannerCallback =
    Rc<dyn Fn(UpdateRollbackBannerAction, &mut Window, &mut App)>;

/// Bundled render props for [`render_update_rollback_banner`].
pub struct UpdateRollbackBannerProps<'a> {
    pub notice: &'a RollbackNotice,
    pub focused_a11y_node: Option<A11yNodeId>,
    pub i18n: &'a I18nSnapshot,
    pub theme: &'a ResolvedTheme,
    pub motion: MotionPolicy,
}

/// Formats the localized detail message explaining which version failed and which was restored.
#[must_use]
pub fn format_rollback_detail(notice: &RollbackNotice, i18n: &I18nSnapshot) -> String {
    i18n.fmt(WorkbenchKey::update_rollback_body(
        notice.failed_version.as_str(),
        notice.restored_version.as_str(),
    ))
}

/// Renders the bilingual, High-Contrast-safe post-update rollback notice banner.
pub fn render_update_rollback_banner(
    props: &UpdateRollbackBannerProps<'_>,
    on_action: &UpdateRollbackBannerCallback,
) -> AnyElement {
    let comp = &props.theme.components;
    let m = comp.metrics;
    let (tone_bg, tone_fg, tone_border) = comp.tone_colors(Tone::Warning);

    let pad_x = m.row_pad_x;
    let pad_y = m.scale_custom_pad(8.0, 5.0);
    let section_gap = m.scale_custom_gap(10.0, 6.0);
    let btn_gap = m.scale_custom_gap(6.0, 4.0);

    let title = props.i18n.msg_shared(WorkbenchKey::UpdateRollbackTitle);
    let detail = format_rollback_detail(props.notice, props.i18n);
    let releases_label = props
        .i18n
        .msg_shared(WorkbenchKey::UpdateRollbackViewReleases);
    let dismiss_label = props.i18n.msg_shared(WorkbenchKey::UpdateRollbackDismiss);

    let cb_releases = Rc::clone(on_action);
    let cb_dismiss = Rc::clone(on_action);

    let releases_btn = Button::new("update-rollback-releases-btn", releases_label.clone(), comp)
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Xs)
        .icon(IconName::Download)
        .a11y_label(releases_label)
        .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_UPDATE_ROLLBACK_RELEASES))
        .motion(props.motion)
        .on_click(move |w, cx| cb_releases(UpdateRollbackBannerAction::OpenReleases, w, cx));

    let dismiss_btn = Button::new("update-rollback-dismiss-btn", dismiss_label.clone(), comp)
        .variant(ButtonVariant::Primary)
        .size(ControlSize::Xs)
        .icon(IconName::Check)
        .a11y_label(dismiss_label)
        .focus_ring(props.focused_a11y_node == Some(A11Y_NODE_UPDATE_ROLLBACK_DISMISS))
        .motion(props.motion)
        .on_click(move |w, cx| cb_dismiss(UpdateRollbackBannerAction::Dismiss, w, cx));

    div()
        .id("update-rollback-banner")
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(pad_x))
        .py(ui_rem(pad_y))
        .bg(tone_bg)
        .border_b_1()
        .border_color(tone_border)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(section_gap))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(220.0))
                .flex()
                .items_start()
                .gap(ui_rem(8.0))
                .child(div().pt(ui_rem(2.0)).flex_shrink_0().child(render_icon(
                    IconName::AlertTriangle,
                    ICON_SM,
                    tone_fg,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(2.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tone_fg)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .text_color(props.theme.text)
                                .child(detail),
                        ),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(btn_gap))
                .child(releases_btn)
                .child(dismiss_btn),
        )
        .into_any_element()
}
