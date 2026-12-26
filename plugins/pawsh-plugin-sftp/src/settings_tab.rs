//! Preferences -> SFTP settings tab UI for `pawsh.sftp`.
//!
//! Exposes configurable per-request SFTP timeout (default 30s, range 5–300s), default conflict
//! resolution policy, and SFTP browser/transfer behavior toggles using [`pawsh_ui::DensityMetrics`]
//! and [`pawsh_ui::ui_rem`] for full Comfortable/Compact density, 1.0x–1.5x scale, and
//! High-Contrast theme compatibility.

use crate::ACTIONS;
use crate::i18n::SftpKey;
use crate::state::{SftpConfig, SftpUiMsg};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_ssh::TransferConflictPolicy;
use pawsh_ssh::sftp::{MAX_SFTP_REQUEST_TIMEOUT_SECS, MIN_SFTP_REQUEST_TIMEOUT_SECS};
use pawsh_ui::components::{
    Button, ButtonVariant, Chip, ControlSize, Divider, NumericStepper, SectionHeader, SettingRow,
    SettingsGroup, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

const TIMEOUT_STEP_SECS: u64 = 5;
const TIMEOUT_PRESETS_SECS: [u64; 4] = [10, 30, 60, 120];
const CONFLICT_POLICIES: [(TransferConflictPolicy, SftpKey); 5] = [
    (TransferConflictPolicy::Ask, SftpKey::ConflictPolicyAsk),
    (
        TransferConflictPolicy::Overwrite,
        SftpKey::ConflictPolicyOverwrite,
    ),
    (
        TransferConflictPolicy::OverwriteIfNewer,
        SftpKey::ConflictPolicyOverwriteNewer,
    ),
    (
        TransferConflictPolicy::Rename,
        SftpKey::ConflictPolicyRename,
    ),
    (TransferConflictPolicy::Skip, SftpKey::ConflictPolicySkip),
];

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the `Preferences -> SFTP` settings page.
pub fn render_settings_tab(
    cfg: &SftpConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let is_default = cfg.matches_default_preferences();

    let timeout_secs = cfg
        .request_timeout_secs
        .clamp(MIN_SFTP_REQUEST_TIMEOUT_SECS, MAX_SFTP_REQUEST_TIMEOUT_SECS);
    let dec_secs = timeout_secs
        .saturating_sub(TIMEOUT_STEP_SECS)
        .max(MIN_SFTP_REQUEST_TIMEOUT_SECS);
    let inc_secs = timeout_secs
        .saturating_add(TIMEOUT_STEP_SECS)
        .min(MAX_SFTP_REQUEST_TIMEOUT_SECS);

    let mut timeout_presets = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(density.form_field_gap));
    for (idx, preset) in TIMEOUT_PRESETS_SECS.into_iter().enumerate() {
        timeout_presets = timeout_presets.child(
            Chip::new(
                ("sftp-settings-timeout-preset", idx),
                view.fmt(SftpKey::settings_timeout_value(preset)),
                ct,
            )
            .size(ControlSize::Sm)
            .bordered(true)
            .active(timeout_secs == preset)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::SetRequestTimeoutSecs(preset))),
        );
    }

    let timeout_stepper = NumericStepper::new(
        "sftp-settings-timeout-stepper",
        view.fmt(SftpKey::settings_timeout_value(timeout_secs)),
        IconName::Minus,
        IconName::Plus,
        ct,
    )
    .tooltips(
        view.msg(SftpKey::SettingsTimeoutDecrease),
        view.msg(SftpKey::SettingsTimeoutIncrease),
    )
    .size(ControlSize::Sm)
    .min_value_width(58.0)
    .can_decrement(timeout_secs > MIN_SFTP_REQUEST_TIMEOUT_SECS)
    .can_increment(timeout_secs < MAX_SFTP_REQUEST_TIMEOUT_SECS)
    .motion(motion)
    .on_decrement(dispatch(sink, SftpUiMsg::SetRequestTimeoutSecs(dec_secs)))
    .on_increment(dispatch(sink, SftpUiMsg::SetRequestTimeoutSecs(inc_secs)));

    let connection_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "sftp-settings-timeout-row",
                view.msg(SftpKey::SettingsTimeoutTitle),
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsTimeoutSubtitle))
            .control(timeout_stepper)
            .motion(motion),
        )
        .child(
            div()
                .w_full()
                .px(ui_rem(density.row_pad_x))
                .pb(ui_rem(density.row_pad_y))
                .child(timeout_presets),
        );

    let mut conflict_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(density.form_field_gap));
    for (idx, (policy, label_key)) in CONFLICT_POLICIES.into_iter().enumerate() {
        conflict_chips = conflict_chips.child(
            Chip::new(
                ("sftp-settings-conflict-chip", idx),
                view.msg(label_key),
                ct,
            )
            .size(ControlSize::Sm)
            .bordered(true)
            .active(cfg.conflict_policy == policy)
            .motion(motion)
            .on_click(dispatch(sink, SftpUiMsg::SetConflictPolicy(policy))),
        );
    }

    let behavior_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "sftp-settings-conflict-row",
                view.msg(SftpKey::SettingsConflictTitle),
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsConflictSubtitle))
            .stacked(true)
            .control(conflict_chips)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "sftp-settings-follow-ssh",
                view.msg(SftpKey::SettingsFollowSshTitle),
                cfg.follow_active_ssh,
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsFollowSshSubtitle))
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                SftpUiMsg::SetFollowActiveSshGlobal(!cfg.follow_active_ssh),
            )),
        )
        .child(
            ToggleRow::new(
                "sftp-settings-follow-cwd",
                view.msg(SftpKey::SettingsFollowCwdTitle),
                cfg.follow_terminal_cwd,
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsFollowCwdSubtitle))
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                SftpUiMsg::SetFollowTerminalCwdGlobal(!cfg.follow_terminal_cwd),
            )),
        )
        .child(
            ToggleRow::new(
                "sftp-settings-show-hidden",
                view.msg(SftpKey::SettingsShowHiddenTitle),
                cfg.show_hidden,
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsShowHiddenSubtitle))
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                SftpUiMsg::SetShowHiddenGlobal(!cfg.show_hidden),
            )),
        )
        .child(
            ToggleRow::new(
                "sftp-settings-auto-upload",
                view.msg(SftpKey::SettingsAutoUploadTitle),
                cfg.auto_upload_edited_files,
                ct,
            )
            .subtitle(view.msg(SftpKey::SettingsAutoUploadSubtitle))
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                SftpUiMsg::SetAutoUploadEditedFiles(!cfg.auto_upload_edited_files),
            )),
        );

    let section_gap = ui_rem(density.row_gap_h);
    let group_gap = ui_rem(density.row_gap_stacked);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(section_gap)
        .child(
            div().w_full().flex().items_center().justify_end().child(
                Button::new("sftp-settings-reset", view.msg(SftpKey::SettingsReset), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
                    .disabled(is_default)
                    .motion(motion)
                    .on_click(dispatch(sink, SftpUiMsg::ResetSettingsDefaults)),
            ),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(group_gap)
                .child(SectionHeader::new(
                    view.msg(SftpKey::SettingsSectionConnection),
                    ct,
                ))
                .child(connection_group),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(group_gap)
                .child(SectionHeader::new(
                    view.msg(SftpKey::SettingsSectionBehavior),
                    ct,
                ))
                .child(behavior_group),
        )
        .into_any_element()
}
