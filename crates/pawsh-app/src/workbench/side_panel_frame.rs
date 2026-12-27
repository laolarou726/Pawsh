//! Host-side framing for left- and right-docked plugin side panels (`P5.7`).
//!
//! Wraps any rendered [`DockedSidePanel`] with:
//! - Responsive max-width clamping so the center terminal viewport is never crushed.
//! - Edge-aware inner divider border when a plugin is moved to the opposite side from its default.
//! - A sleek, accessible, bilingual Dock Side Toggle control (`Move panel to Left` /
//!   `Move panel to Right`) for dockable plugins that do not render their own header toggle.

use crate::i18n::WorkbenchKey;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, div, px,
};
use pawsh_components::{Button, ButtonVariant, ControlSize};
use pawsh_config::SidePanelDock;
use pawsh_plugin_api::HostAction;
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::{DockedSidePanel, HostActionSink, I18nUiExt, WhenExt, WorkspaceRenderView};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

#[inline]
fn docked_panel_id_hash(id: &str) -> u64 {
    let mut hasher = FxHasher::default();
    id.hash(&mut hasher);
    hasher.finish()
}

/// Frames a left- or right-docked plugin side panel with responsive width clamping,
/// edge-aware inner border, and optional host Dock Side Toggle bar.
pub(super) fn frame_docked_side_panel(
    panel: DockedSidePanel,
    max_panel_w: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let divider_color = if theme.palette.high_contrast {
        theme.border
    } else {
        theme.divider_hairline
    };

    let needs_inner_border =
        !panel.has_own_dock_control && panel.current_dock != panel.default_dock;
    let mut wrapper = div()
        .h_full()
        .max_w(px(max_panel_w))
        .flex_shrink(1.0)
        .flex()
        .flex_col()
        .overflow_hidden()
        .when(needs_inner_border && panel.current_dock.is_left(), |d| {
            d.border_r_1().border_color(divider_color)
        })
        .when(needs_inner_border && panel.current_dock.is_right(), |d| {
            d.border_l_1().border_color(divider_color)
        })
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(panel.output.element),
        );

    if panel.dockable && !panel.has_own_dock_control && !panel.output.is_animating {
        let (toggle_icon, label) = match panel.current_dock {
            SidePanelDock::Left => (
                IconName::PanelRight,
                view.i18n.msg_shared(WorkbenchKey::PanelDockMoveRight),
            ),
            SidePanelDock::Right => (
                IconName::PanelLeft,
                view.i18n.msg_shared(WorkbenchKey::PanelDockMoveLeft),
            ),
        };
        let pid = panel.plugin_id.clone();
        let toggle_sink = Rc::clone(sink);
        let id_hash = docked_panel_id_hash(panel.plugin_id.as_str());

        let dock_bar = div()
            .w_full()
            .flex_shrink_0()
            .bg(theme.sidebar_bg)
            .border_t_1()
            .border_color(divider_color)
            .px(ui_rem(6.0))
            .py(ui_rem(density.scale_custom_pad(3.0, 2.0)))
            .flex()
            .flex_row()
            .items_center()
            .when(panel.current_dock.is_left(), Styled::justify_end)
            .when(panel.current_dock.is_right(), Styled::justify_start)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new(("panel-dock-toggle", id_hash), label.clone(), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(toggle_icon)
                    .tooltip(label.clone())
                    .a11y_label(label)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(HostAction::TogglePluginPanelDock(pid.clone()), window, cx);
                    }),
            );
        wrapper = wrapper.child(dock_bar);
    }

    wrapper.into_any_element()
}
