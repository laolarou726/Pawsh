//! Floating Z5 modals for Snippets 2.0:
//! 1. YAML / JSON Import & Export modal (`OVERLAY_IMPORT_EXPORT`)
//! 2. SSH Host-Group Pre-Flight Safety Confirmation modal (`OVERLAY_HOST_GROUP_CONFIRM`)
//! 3. Searchable Host-Group Execution Summary Panel (`OVERLAY_HOST_GROUP_SUMMARY`)

use crate::PLUGIN_ID;
use crate::host_group::{
    HostEnvTier, HostExecResult, HostExecStatus, HostGroupRunSnapshot, HostResultFilter,
    SnippetHazardLevel, filter_host_results, validate_preflight_confirmation,
};
use crate::i18n::SnippetsKey;
use crate::io_format::{ConflictResolution, ExportScope, SnippetFileFormat};
use crate::search::search_snippets;
use crate::state::{
    HostGroupConfirmState, HostGroupSummaryUiState, ImportExportModalState, ImportExportTab,
    SnippetsMessage, SnippetsRuntime,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, Elevation,
    EmptyState, IconButton, Modal, NumericStepper, SearchInput, SectionHeader, SegmentedControl,
    SegmentedItem, SegmentedPillStyle, SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
    VirtualList,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: SnippetsMessage,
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

/// Renders the YAML / JSON Import & Export modal (`OVERLAY_IMPORT_EXPORT`).
pub fn render_import_export_modal(
    io_state: &ImportExportModalState,
    runtime: &SnippetsRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let tab_sink = Rc::clone(sink);
    let tabs = SegmentedControl::new(
        "snippets-io-tabs",
        vec![
            SegmentedItem::new(view.msg(SnippetsKey::IoTabExport)),
            SegmentedItem::new(view.msg(SnippetsKey::IoTabImport)),
        ],
        io_state.tab.index(),
        ct,
    )
    .pill_style(SegmentedPillStyle::Accent)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        tab_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetImportExportTab(ImportExportTab::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let mut body = div().w_full().flex().flex_col().gap(px(10.0)).child(tabs);

    let footer = match io_state.tab {
        ImportExportTab::Export => {
            let export_count = match io_state.export_scope {
                ExportScope::All => runtime.config.snippets.len(),
                ExportScope::CurrentView => {
                    search_snippets(&runtime.config.snippets, &runtime.drawer_filter()).len()
                }
            };

            let fmt_sink = Rc::clone(sink);
            let fmt_ctrl = SegmentedControl::new(
                "snippets-export-format",
                SnippetFileFormat::ALL
                    .iter()
                    .map(|f| SegmentedItem::new(f.label()))
                    .collect(),
                io_state.export_format.index(),
                ct,
            )
            .size(ControlSize::Sm)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                fmt_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SnippetsMessage::SetExportFormat(SnippetFileFormat::from_index(idx)),
                    ),
                    window,
                    cx,
                );
            });

            let scope_sink = Rc::clone(sink);
            let scope_ctrl = SegmentedControl::new(
                "snippets-export-scope",
                vec![
                    SegmentedItem::new(view.msg(SnippetsKey::IoScopeAll)),
                    SegmentedItem::new(view.msg(SnippetsKey::IoScopeCurrent)),
                ],
                io_state.export_scope.index(),
                ct,
            )
            .size(ControlSize::Sm)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                scope_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SnippetsMessage::SetExportScope(ExportScope::from_index(idx)),
                    ),
                    window,
                    cx,
                );
            });

            body = body
                .child(
                    SettingsGroup::new(ct)
                        .motion(motion)
                        .child(
                            SettingRow::new(
                                "snippets-export-fmt-row",
                                view.msg(SnippetsKey::IoFormatLabel),
                                ct,
                            )
                            .control(fmt_ctrl)
                            .motion(motion),
                        )
                        .child(
                            SettingRow::new(
                                "snippets-export-scope-row",
                                view.msg(SnippetsKey::IoScopeLabel),
                                ct,
                            )
                            .stacked(true)
                            .control(scope_ctrl)
                            .motion(motion),
                        ),
                )
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .text_color(theme.text_muted)
                        .child(view.fmt(SnippetsKey::io_export_count(export_count))),
                );

            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(ui_rem(6.0))
                .child(
                    Button::new("snippets-io-cancel", view.msg(CoreKey::CommonClose), ct)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::CloseImportExport)),
                )
                .child(
                    Button::new(
                        "snippets-io-export-btn",
                        view.msg(SnippetsKey::IoActionChooseExport),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Download)
                    .disabled(export_count == 0)
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::TriggerExportPicker)),
                )
        }
        ImportExportTab::Import => {
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(ui_rem(11.5))
                            .text_color(theme.text_muted)
                            .child(view.msg(SnippetsKey::IoImportHint)),
                    )
                    .child(
                        Button::new(
                            "snippets-io-choose-file",
                            view.msg(SnippetsKey::IoActionChooseImport),
                            ct,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Upload)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::TriggerImportPicker)),
                    ),
            );

            if let Some(preview) = &io_state.preview {
                let conflict_sink = Rc::clone(sink);
                let conflict_ctrl = SegmentedControl::new(
                    "snippets-io-conflict-mode",
                    vec![
                        SegmentedItem::new(view.msg(SnippetsKey::IoConflictSkip)),
                        SegmentedItem::new(view.msg(SnippetsKey::IoConflictOverwrite)),
                        SegmentedItem::new(view.msg(SnippetsKey::IoConflictRename)),
                    ],
                    preview.conflict_mode.index(),
                    ct,
                )
                .size(ControlSize::Sm)
                .motion(motion)
                .on_change(move |idx, window, cx| {
                    conflict_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SnippetsMessage::SetImportConflictMode(ConflictResolution::from_index(
                                idx,
                            )),
                        ),
                        window,
                        cx,
                    );
                });

                let mut preview_card = Card::new(ct)
                    .elevation(Elevation::Flat)
                    .padding(10.0)
                    .motion(motion)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(ui_rem(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(ct.text)
                                            .truncate()
                                            .child(preview.source_label.clone()),
                                    )
                                    .child(
                                        Badge::new(preview.format.label(), ct)
                                            .tone(Tone::Accent)
                                            .size(ControlSize::Xs),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(ui_rem(11.5))
                                    .text_color(theme.text_muted)
                                    .child(view.fmt(SnippetsKey::io_preview_summary(
                                        preview.new_count,
                                        preview.conflicts.len(),
                                    ))),
                            ),
                    );

                if !preview.conflicts.is_empty() {
                    let conflict_labels: Rc<Vec<String>> = Rc::new(
                        preview
                            .conflicts
                            .iter()
                            .map(|c| match &c.folder {
                                Some(f) => format!("• {f} / {}", c.title),
                                None => format!("• {}", c.title),
                            })
                            .collect(),
                    );
                    let warning_color = theme.warning;
                    let conflict_list = VirtualList::uniform_measured_item(
                        "snippets-io-conflict-list",
                        conflict_labels.len(),
                        move |idx, _, _| {
                            let Some(label) = conflict_labels.get(idx) else {
                                return div().into_any_element();
                            };
                            div()
                                .text_size(ui_rem(11.0))
                                .text_color(warning_color)
                                .truncate()
                                .child(label.clone())
                                .into_any_element()
                        },
                    )
                    .sizing_behavior(ListSizingBehavior::Infer)
                    .row_gap(ui_rem(3.0))
                    .motion(motion)
                    .w_full()
                    .max_h(ui_rem(120.0));
                    preview_card = preview_card
                        .child(Divider::horizontal(ct))
                        .child(
                            SettingRow::new(
                                "snippets-io-conflict-row",
                                view.msg(SnippetsKey::IoConflictModeLabel),
                                ct,
                            )
                            .stacked(true)
                            .control(conflict_ctrl)
                            .motion(motion),
                        )
                        .child(conflict_list);
                }

                body = body.child(preview_card);
            }

            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(ui_rem(6.0))
                .child(
                    Button::new("snippets-io-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::CloseImportExport)),
                )
                .child(
                    Button::new(
                        "snippets-io-confirm-import",
                        view.msg(SnippetsKey::IoActionConfirmImport),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Check)
                    .disabled(io_state.preview.is_none())
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::ConfirmImport)),
                )
        }
    };

    if let Some(err) = &io_state.error {
        body = body.child(
            Banner::new("snippets-io-err", err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    Modal::new("snippets-import-export-modal", ct)
        .width(540.0)
        .max_height(620.0)
        .scrollable(true)
        .title(view.msg(SnippetsKey::IoTitle))
        .icon(IconName::FileCode)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CloseImportExport))
        .child(body)
        .into_any_element()
}

/// Renders the SSH Host-Group Pre-Flight Safety Confirmation modal (`OVERLAY_HOST_GROUP_CONFIRM`).
struct TargetHostRowData {
    name: String,
    address: String,
    env_label: String,
    env_tone: Tone,
    has_live_session: bool,
}

pub fn render_host_group_confirm_modal(
    confirm: &HostGroupConfirmState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let selected_group = confirm.selected_group();
    let target_count = selected_group.map_or(0, |g| g.hosts.len());
    let members = selected_group.map_or(&[][..], |g| g.hosts.as_slice());
    let can_run = validate_preflight_confirmation(
        &confirm.rendered_command,
        members,
        &confirm.assessment,
        confirm.checkbox_confirmed,
        confirm.typed_confirm.text(),
    )
    .is_ok();

    let (hazard_label, hazard_tone) = match confirm.assessment.hazard_level {
        SnippetHazardLevel::Safe => (view.msg(SnippetsKey::GroupHazardSafe), Tone::Success),
        SnippetHazardLevel::Caution => (view.msg(SnippetsKey::GroupHazardCaution), Tone::Warning),
        SnippetHazardLevel::Dangerous => {
            (view.msg(SnippetsKey::GroupHazardDangerous), Tone::Danger)
        }
        SnippetHazardLevel::Critical => (view.msg(SnippetsKey::GroupHazardCritical), Tone::Danger),
    };

    let mut body = div().w_full().flex().flex_col().gap(px(10.0));

    // Command preview + hazard classification badge
    body = body.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(SectionHeader::new(view.msg(SnippetsKey::PromptPreview), ct))
                    .child(
                        Badge::new(hazard_label, ct)
                            .tone(hazard_tone)
                            .bordered(true)
                            .size(ControlSize::Xs),
                    ),
            )
            .child(
                div()
                    .id("snippets-grp-cmd-preview")
                    .w_full()
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .px(ui_rem(10.0))
                    .py(ui_rem(8.0))
                    .rounded(ui_rem(6.0))
                    .bg(ct.elevated)
                    .border_1()
                    .border_color(ct.border_subtle)
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(12.0))
                    .text_color(ct.text)
                    .child(confirm.rendered_command.clone())
                    .smooth_scroll()
                    .motion(motion),
            ),
    );

    if confirm.groups.is_empty() {
        body = body.child(
            EmptyState::new(view.msg(SnippetsKey::GroupEmptyTitle), ct)
                .icon(IconName::Server)
                .motion(motion),
        );
    } else {
        // Group picker chips
        let mut group_chips = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, group) in confirm.groups.iter().enumerate() {
            let label = format!("{} ({})", group.group_name, group.hosts.len());
            group_chips = group_chips.child(
                Chip::new(("snippets-grp-pick", idx), label, ct)
                    .icon(IconName::Server)
                    .active(idx == confirm.selected_group_index)
                    .bordered(true)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::SelectHostGroupIndex(idx))),
            );
        }
        body = body.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(SectionHeader::new(
                    view.msg(SnippetsKey::GroupSelectLabel),
                    ct,
                ))
                .child(group_chips),
        );

        // Safety warning banner for PROD / STAGING / Dangerous / Blocked
        if let Some(blocked) = &confirm.assessment.blocked_reason {
            body = body.child(
                Banner::new("snippets-grp-blocked", blocked.clone(), ct)
                    .tone(Tone::Danger)
                    .icon(IconName::ShieldAlert)
                    .motion(motion),
            );
        } else if !confirm.assessment.reasons.is_empty() {
            let banner_tone = if confirm.assessment.prod_host_count > 0
                || confirm.assessment.hazard_level >= SnippetHazardLevel::Dangerous
            {
                Tone::Danger
            } else {
                Tone::Warning
            };
            body = body.child(
                Banner::new(
                    "snippets-grp-safety-banner",
                    confirm.assessment.reasons.join(" · "),
                    ct,
                )
                .tone(banner_tone)
                .icon(IconName::ShieldAlert)
                .motion(motion),
            );
        }

        // Target host list (virtualized for large SSH host groups)
        let target_rows: Rc<Vec<TargetHostRowData>> = Rc::new(
            members
                .iter()
                .map(|member| {
                    let env_tone = match member.env_tier {
                        HostEnvTier::Prod => Tone::Danger,
                        HostEnvTier::Staging => Tone::Warning,
                        HostEnvTier::Dev => Tone::Success,
                        _ => Tone::Neutral,
                    };
                    TargetHostRowData {
                        name: member.name.clone(),
                        address: member.display_address(),
                        env_label: member.env_tier.label().to_string(),
                        env_tone,
                        has_live_session: member.has_live_session,
                    }
                })
                .collect(),
        );
        let live_label = view.msg(SnippetsKey::GroupSessionLive);
        let connect_label = view.msg(SnippetsKey::GroupSessionConnect);
        let comp_copy = *ct;
        let muted_fg = theme.text_muted;

        let host_list = VirtualList::uniform_measured_item(
            "snippets-grp-targets-list",
            target_rows.len(),
            move |idx, _, _| {
                let Some(member) = target_rows.get(idx) else {
                    return div().into_any_element();
                };
                let sess_label = if member.has_live_session {
                    live_label.clone()
                } else {
                    connect_label.clone()
                };
                div()
                    .id(("snippets-grp-host", idx))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(comp_copy.elevated)
                    .border_1()
                    .border_color(comp_copy.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(ui_rem(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(comp_copy.text)
                                    .truncate()
                                    .child(member.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(muted_fg)
                                    .truncate()
                                    .child(member.address.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(
                                Badge::new(member.env_label.clone(), &comp_copy)
                                    .tone(member.env_tone)
                                    .size(ControlSize::Xs),
                            )
                            .child(
                                Badge::new(sess_label, &comp_copy)
                                    .tone(if member.has_live_session {
                                        Tone::Accent
                                    } else {
                                        Tone::Neutral
                                    })
                                    .size(ControlSize::Xs),
                            ),
                    )
                    .into_any_element()
            },
        )
        .sizing_behavior(ListSizingBehavior::Infer)
        .row_gap(ui_rem(4.0))
        .motion(motion)
        .w_full()
        .max_h(ui_rem(170.0));

        body = body
            .child(SectionHeader::new(
                view.fmt(SnippetsKey::group_targets_header(target_count)),
                ct,
            ))
            .child(host_list)
            .child(
                SettingsGroup::new(ct)
                    .motion(motion)
                    .child(
                        SettingRow::new(
                            "snippets-grp-conc-row",
                            view.msg(SnippetsKey::GroupConcurrencyLabel),
                            ct,
                        )
                        .control(
                            NumericStepper::new(
                                "snippets-grp-conc",
                                confirm.max_concurrency.to_string(),
                                IconName::Minus,
                                IconName::Plus,
                                ct,
                            )
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_decrement(dispatch(
                                sink,
                                SnippetsMessage::AdjustGroupConcurrency(-1),
                            ))
                            .on_increment(dispatch(
                                sink,
                                SnippetsMessage::AdjustGroupConcurrency(1),
                            )),
                        )
                        .motion(motion),
                    )
                    .child(
                        SettingRow::new(
                            "snippets-grp-timeout-row",
                            view.msg(SnippetsKey::GroupTimeoutLabel),
                            ct,
                        )
                        .control(
                            NumericStepper::new(
                                "snippets-grp-timeout",
                                format!("{}s", confirm.timeout_secs),
                                IconName::Minus,
                                IconName::Plus,
                                ct,
                            )
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_decrement(dispatch(sink, SnippetsMessage::AdjustGroupTimeout(-5)))
                            .on_increment(dispatch(sink, SnippetsMessage::AdjustGroupTimeout(5))),
                        )
                        .motion(motion),
                    )
                    .child(
                        ToggleRow::new(
                            "snippets-grp-redact",
                            view.msg(SnippetsKey::GroupRedactLabel),
                            confirm.redact_output,
                            ct,
                        )
                        .motion(motion)
                        .on_toggle(dispatch(sink, SnippetsMessage::ToggleGroupRedact)),
                    ),
            );

        // Mandatory safety confirmation gates
        if confirm.assessment.requires_checkbox_confirm {
            body = body.child(
                Checkbox::new(
                    "snippets-grp-confirm-chk",
                    confirm.checkbox_confirmed,
                    IconName::Check,
                    ct,
                )
                .label(view.msg(SnippetsKey::GroupCheckboxConfirm))
                .motion(motion)
                .on_toggle(dispatch(sink, SnippetsMessage::ToggleGroupCheckboxConfirm)),
            );
        }

        if let Some(phrase) = &confirm.assessment.required_typed_phrase {
            let sel_sink = Rc::clone(sink);
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.danger)
                            .child(view.fmt(SnippetsKey::group_typed_prompt(phrase))),
                    )
                    .child(
                        TextInput::new(
                            "snippets-grp-typed-confirm",
                            confirm.typed_confirm.text().to_string(),
                            ct,
                        )
                        .selection(
                            confirm.typed_confirm.selection_anchor(),
                            confirm.typed_confirm.cursor(),
                        )
                        .placeholder(phrase.clone())
                        .focused(confirm.typed_confirm_focused)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_focus(dispatch(
                            sink,
                            SnippetsMessage::FocusGroupTypedConfirm(true),
                        ))
                        .on_selection_change(
                            move |anchor, cursor, window, cx| {
                                sel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SnippetsMessage::SetGroupTypedConfirmSelection {
                                            anchor,
                                            cursor,
                                        },
                                    ),
                                    window,
                                    cx,
                                );
                            },
                        ),
                    ),
            );
        }
    }

    if let Some(err) = &confirm.validation_error {
        body = body.child(
            Banner::new("snippets-grp-val-err", err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(ui_rem(6.0))
        .child(
            Button::new("snippets-grp-cancel", view.msg(CoreKey::CommonCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::CancelHostGroupConfirm)),
        )
        .child(
            Button::new(
                "snippets-grp-run",
                view.fmt(SnippetsKey::group_action_run(target_count)),
                ct,
            )
            .variant(if confirm.assessment.prod_host_count > 0 {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            })
            .size(ControlSize::Sm)
            .icon(IconName::Play)
            .disabled(!can_run)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::ConfirmHostGroupRun)),
        );

    Modal::new("snippets-host-group-confirm-modal", ct)
        .width(620.0)
        .max_height(680.0)
        .scrollable(true)
        .title(format!(
            "{}: {}",
            view.msg(SnippetsKey::GroupConfirmTitle),
            confirm.snippet_title
        ))
        .icon(IconName::Server)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CancelHostGroupConfirm))
        .child(body)
        .into_any_element()
}

/// Renders the searchable Host-Group Execution Summary Panel (`OVERLAY_HOST_GROUP_SUMMARY`).
struct SummaryCardItem {
    idx: usize,
    res: HostExecResult,
    expanded: bool,
    status_label: SharedString,
    exit_badge: Option<(SharedString, u32)>,
}

pub fn render_host_group_summary_modal(
    snapshot: &HostGroupRunSnapshot,
    ui: &HostGroupSummaryUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let filtered = filter_host_results(snapshot, ui.search.text(), ui.status_filter);
    let is_running = !snapshot.is_finished();
    let failed_count = snapshot.failed_count();
    let redacted_total = snapshot.total_redacted_secrets();

    let mut summary_pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Badge::new(snapshot.group_name.clone(), ct)
                .icon(IconName::Server)
                .tone(Tone::Accent)
                .size(ControlSize::Sm),
        )
        .child(
            Badge::new(
                format!(
                    "{}: {}",
                    view.msg(SnippetsKey::GroupFilterSucceeded),
                    snapshot.succeeded_count()
                ),
                ct,
            )
            .tone(Tone::Success)
            .size(ControlSize::Sm),
        )
        .child(
            Badge::new(
                format!(
                    "{}: {}",
                    view.msg(SnippetsKey::GroupFilterFailed),
                    failed_count
                ),
                ct,
            )
            .tone(if failed_count > 0 {
                Tone::Danger
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Sm),
        );

    if is_running {
        summary_pills = summary_pills.child(
            Badge::new(
                format!(
                    "{}: {}",
                    view.msg(SnippetsKey::GroupFilterRunning),
                    snapshot.running_count()
                ),
                ct,
            )
            .tone(Tone::Warning)
            .size(ControlSize::Sm),
        );
    }

    if redacted_total > 0 {
        summary_pills = summary_pills.child(
            Badge::new(
                view.fmt(SnippetsKey::group_redacted_badge(redacted_total)),
                ct,
            )
            .icon(IconName::ShieldCheck)
            .tone(Tone::Warning)
            .size(ControlSize::Sm),
        );
    }

    let sel_sink = Rc::clone(sink);
    let search_bar = SearchInput::new(
        "snippets-grp-summary-search",
        ui.search.text().to_string(),
        IconName::Search,
        ct,
    )
    .selection(ui.search.selection_anchor(), ui.search.cursor())
    .placeholder(view.msg(SnippetsKey::GroupSearchPlaceholder))
    .clear_icon(IconName::Close)
    .focused(ui.search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(dispatch(
        sink,
        SnippetsMessage::FocusGroupSummarySearch(true),
    ))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetGroupSummarySearchSelection { anchor, cursor },
            ),
            window,
            cx,
        );
    })
    .on_clear(dispatch(sink, SnippetsMessage::ClearGroupSummarySearch));

    let filter_sink = Rc::clone(sink);
    let filter_ctrl = SegmentedControl::new(
        "snippets-grp-summary-filter",
        vec![
            SegmentedItem::new(view.msg(SnippetsKey::GroupFilterAll)),
            SegmentedItem::new(view.msg(SnippetsKey::GroupFilterSucceeded)),
            SegmentedItem::new(view.msg(SnippetsKey::GroupFilterFailed)),
            SegmentedItem::new(view.msg(SnippetsKey::GroupFilterRunning)),
        ],
        ui.status_filter.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(motion)
    .on_change(move |idx, window, cx| {
        filter_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetGroupSummaryFilter(HostResultFilter::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let list_el: AnyElement = if filtered.is_empty() {
        div()
            .id("snippets-grp-summary-list")
            .w_full()
            .child(
                EmptyState::new(view.msg(SnippetsKey::DrawerEmptyTitle), ct)
                    .icon(IconName::Server)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let mut heights: Vec<f32> = Vec::with_capacity(filtered.len());
        let items: Rc<Vec<SummaryCardItem>> = Rc::new(
            filtered
                .into_iter()
                .map(|(idx, res)| {
                    let expanded = ui.expanded_hosts.contains(&res.profile_id)
                        || res.status.is_retryable_failure();
                    let status_label = match res.status {
                        HostExecStatus::Pending => view.msg(SnippetsKey::GroupStatusPending),
                        HostExecStatus::Running => view.msg(SnippetsKey::GroupStatusRunning),
                        HostExecStatus::Succeeded => view.msg(SnippetsKey::GroupStatusOk),
                        HostExecStatus::Failed => view.msg(SnippetsKey::GroupStatusFailed),
                        HostExecStatus::TimedOut => view.msg(SnippetsKey::GroupStatusTimedOut),
                        HostExecStatus::Cancelled => view.msg(SnippetsKey::GroupStatusCancelled),
                    };
                    let exit_badge = res
                        .exit_code
                        .map(|code| (view.fmt(SnippetsKey::group_exit_code(code)), code));
                    let mut est_h = 40.0_f32;
                    if expanded {
                        let has_err = res.error_message.is_some();
                        let has_out = !res.stdout.trim().is_empty();
                        let has_stderr = !res.stderr.trim().is_empty();
                        if has_err {
                            est_h += 24.0;
                        }
                        if has_out {
                            let lines = res.stdout.trim_end().lines().count().clamp(1, 7) as f32;
                            est_h += (lines * 15.0 + 18.0).min(126.0);
                        }
                        if has_stderr {
                            let lines = res.stderr.trim_end().lines().count().clamp(1, 5) as f32;
                            est_h += (lines * 15.0 + 18.0).min(96.0);
                        }
                        if !has_err && !has_out && !has_stderr {
                            est_h += 22.0;
                        }
                    }
                    heights.push(est_h);
                    SummaryCardItem {
                        idx,
                        res: res.clone(),
                        expanded,
                        status_label,
                        exit_badge,
                    }
                })
                .collect(),
        );
        let no_output_label = view.msg(SnippetsKey::GroupStatusNoOutput);
        let theme_arc = std::sync::Arc::clone(view.theme);
        let list_sink = Rc::clone(sink);

        VirtualList::variable_item("snippets-grp-summary-list", heights, move |row_ix, _, _| {
            let Some(item) = items.get(row_ix) else {
                return div().into_any_element();
            };
            render_host_result_card(
                item.idx,
                &item.res,
                item.expanded,
                item.status_label.clone(),
                item.exit_badge.as_ref().map(|(s, c)| (s.clone(), *c)),
                no_output_label.clone(),
                theme_arc.as_ref(),
                motion,
                &list_sink,
            )
        })
        .sizing_behavior(ListSizingBehavior::Infer)
        .row_gap(ui_rem(6.0))
        .motion(motion)
        .w_full()
        .max_h(ui_rem(330.0))
        .into_any_element()
    };

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(summary_pills)
        .child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(ct.elevated)
                .font_family(platform_mono_font())
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(format!("$ {}", snapshot.rendered_command)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(180.0)).child(search_bar))
                .child(filter_ctrl),
        )
        .child(list_el);

    if let Some(err) = &ui.export_error {
        body = body.child(
            Banner::new("snippets-grp-export-err", err.clone(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    let mut footer_left = div().flex().items_center().flex_wrap().gap(px(6.0));
    if is_running {
        footer_left = footer_left.child(
            Button::new(
                "snippets-grp-cancel-run",
                view.msg(SnippetsKey::GroupActionCancelRun),
                ct,
            )
            .variant(ButtonVariant::Danger)
            .size(ControlSize::Sm)
            .icon(IconName::Square)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::CancelHostGroupRun)),
        );
    } else if failed_count > 0 {
        footer_left = footer_left.child(
            Button::new(
                "snippets-grp-retry-failed",
                view.msg(SnippetsKey::GroupActionRetryFailed),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::RetryFailedHostGroup)),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(footer_left)
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "snippets-grp-copy-report",
                        view.msg(SnippetsKey::GroupActionCopyReport),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Copy)
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::CopyGroupReport)),
                )
                .child(
                    Button::new(
                        "snippets-grp-export-md",
                        view.msg(SnippetsKey::GroupActionExportMd),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Download)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SnippetsMessage::TriggerExportGroupReport { as_json: false },
                    )),
                )
                .child(
                    Button::new(
                        "snippets-grp-export-json",
                        view.msg(SnippetsKey::GroupActionExportJson),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::FileCode)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        SnippetsMessage::TriggerExportGroupReport { as_json: true },
                    )),
                )
                .child(
                    Button::new(
                        "snippets-grp-summary-close",
                        view.msg(CoreKey::CommonClose),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::CloseHostGroupSummary)),
                ),
        );

    Modal::new("snippets-host-group-summary-modal", ct)
        .width(740.0)
        .max_height(680.0)
        .scrollable(true)
        .title(format!(
            "{}: {}",
            view.msg(SnippetsKey::GroupSummaryTitle),
            snapshot.snippet_title
        ))
        .icon(IconName::Server)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CloseHostGroupSummary))
        .child(body)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "host result card renderer takes index, result, expansion flag, pre-localized labels, theme, motion, and action sink"
)]
fn render_host_result_card(
    idx: usize,
    res: &HostExecResult,
    expanded: bool,
    status_label: SharedString,
    exit_badge_data: Option<(SharedString, u32)>,
    no_output_label: SharedString,
    theme: &pawsh_ui::ResolvedTheme,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let status_tone = match res.status {
        HostExecStatus::Pending => Tone::Neutral,
        HostExecStatus::Running => Tone::Accent,
        HostExecStatus::Succeeded => Tone::Success,
        HostExecStatus::Failed => Tone::Danger,
        HostExecStatus::TimedOut | HostExecStatus::Cancelled => Tone::Warning,
    };

    let exit_badge = exit_badge_data.map(|(label, code)| {
        Badge::new(label, ct)
            .tone(if code == 0 {
                Tone::Success
            } else {
                Tone::Danger
            })
            .size(ControlSize::Xs)
    });

    let toggle_click = dispatch(
        sink,
        SnippetsMessage::ToggleGroupHostExpanded(res.profile_id.clone()),
    );
    let mut header_right = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(
            Badge::new(status_label, ct)
                .tone(status_tone)
                .size(ControlSize::Xs),
        );
    if let Some(eb) = exit_badge {
        header_right = header_right.child(eb);
    }
    header_right = header_right
        .child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(format!("{}ms", res.duration_ms)),
        )
        .child(
            IconButton::new(
                SharedString::from(format!("snippets-grp-copy-host-{idx}")),
                IconName::Copy,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon_size(11.5)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SnippetsMessage::CopyGroupHostOutput(res.profile_id.clone()),
            )),
        );

    let header = div()
        .id(("snippets-grp-res-hdr", idx))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .cursor_pointer()
        .on_click(move |_, window, cx| toggle_click(window, cx))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(res.host_name.clone()),
                )
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(res.host_address.clone()),
                ),
        )
        .child(header_right);

    let mut card_inner = div().w_full().flex().flex_col().gap(px(6.0)).child(header);

    if expanded {
        if let Some(err) = &res.error_message {
            card_inner = card_inner.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.danger)
                    .child(err.clone()),
            );
        }
        let has_stdout = !res.stdout.trim().is_empty();
        let has_stderr = !res.stderr.trim().is_empty();
        if has_stdout {
            card_inner = card_inner.child(
                div()
                    .id(("snippets-grp-stdout", idx))
                    .w_full()
                    .max_h(ui_rem(120.0))
                    .overflow_y_scroll()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(ct.surface)
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text)
                    .child(res.stdout.trim_end().to_string())
                    .smooth_scroll()
                    .motion(motion),
            );
        }
        if has_stderr {
            card_inner = card_inner.child(
                div()
                    .id(("snippets-grp-stderr", idx))
                    .w_full()
                    .max_h(ui_rem(90.0))
                    .overflow_y_scroll()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(ct.surface)
                    .border_1()
                    .border_color(theme.danger.alpha(0.4))
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(11.0))
                    .text_color(theme.danger)
                    .child(res.stderr.trim_end().to_string())
                    .smooth_scroll()
                    .motion(motion),
            );
        }
        if !has_stdout && !has_stderr && res.error_message.is_none() {
            card_inner = card_inner.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(no_output_label),
            );
        }
    }

    Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(8.0)
        .motion(motion)
        .child(card_inner)
        .into_any_element()
}
