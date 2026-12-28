//! `Shortcuts` Preferences tab UI for `pawsh.shortcuts_hud`.

use crate::PLUGIN_ID;
use crate::config::{HOLD_DELAY_PRESETS_MS, HoldTriggerKey};
use crate::i18n::ShortcutsHudKey;
use crate::state::{HudMessage, ShortcutsHudShared};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SettingRow, SettingsGroup, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: HudMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the `Shortcuts` Preferences tab inside Core's Preferences drawer.
pub fn render_settings_tab(
    state: &ShortcutsHudShared,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let child_disabled = !cfg.enabled;

    // 1. Trigger key selector
    let trigger_items: Vec<SegmentedItem> = HoldTriggerKey::ALL
        .iter()
        .map(|k| SegmentedItem::new(view.msg(k.i18n_key())))
        .collect();
    let trigger_sink = Rc::clone(sink);
    let trigger_seg = SegmentedControl::new(
        "shortcuts-hud-trigger-seg",
        trigger_items,
        cfg.trigger_key.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        trigger_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                HudMessage::SetTriggerKey(HoldTriggerKey::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    // 2. Hold delay presets selector
    let delay_items: Vec<SegmentedItem> = HOLD_DELAY_PRESETS_MS
        .iter()
        .map(|ms| SegmentedItem::new(format!("{ms}ms")))
        .collect();
    let delay_sink = Rc::clone(sink);
    let delay_seg = SegmentedControl::new(
        "shortcuts-hud-delay-seg",
        delay_items,
        cfg.hold_delay_preset_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&ms) = HOLD_DELAY_PRESETS_MS.get(idx) {
            delay_sink(
                HostAction::plugin_message(PLUGIN_ID, HudMessage::SetHoldDelayMs(ms)),
                window,
                cx,
            );
        }
    });

    let hold_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "shortcuts-hud-enabled",
                view.msg(ShortcutsHudKey::SettingsEnabledTitle),
                cfg.enabled,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(sink, HudMessage::SetEnabled(!cfg.enabled))),
        )
        .child(
            SettingRow::new(
                "shortcuts-hud-trigger-row",
                view.msg(ShortcutsHudKey::SettingsTriggerTitle),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(child_disabled)
            .control(trigger_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "shortcuts-hud-delay-row",
                view.msg(ShortcutsHudKey::SettingsDelayTitle),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(child_disabled)
            .control(delay_seg)
            .motion(motion),
        );

    let actions_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(8.0))
        .pt(ui_rem(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "shortcuts-hud-preview-btn",
                        view.msg(ShortcutsHudKey::SettingsPreviewBtn),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Eye)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, HudMessage::PreviewHud)),
                )
                .child(
                    Button::new(
                        "shortcuts-hud-open-keybindings-btn",
                        view.msg(ShortcutsHudKey::HudEditKeybindingsBtn),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::Edit)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, HudMessage::OpenKeybindingsEditor)),
                ),
        )
        .child(
            Button::new(
                "shortcuts-hud-reset-btn",
                view.msg(ShortcutsHudKey::SettingsResetDefaults),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch_msg(sink, HudMessage::ResetDefaults)),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(view.msg(ShortcutsHudKey::SettingsSectionHold), ct)
                        .icon(IconName::Keyboard),
                )
                .child(hold_group),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(view.msg(ShortcutsHudKey::SettingsSectionDisplay), ct)
                        .icon(IconName::AppWindow),
                )
                .child(
                    SettingsGroup::new(ct).motion(motion).child(
                        ToggleRow::new(
                            "shortcuts-hud-show-unbound",
                            view.msg(ShortcutsHudKey::SettingsShowUnboundTitle),
                            cfg.show_unbound_commands,
                            ct,
                        )
                        .motion(motion)
                        .on_toggle(dispatch_msg(
                            sink,
                            HudMessage::SetShowUnbound(!cfg.show_unbound_commands),
                        )),
                    ),
                ),
        )
        .child(actions_row)
        .into_any_element()
}
