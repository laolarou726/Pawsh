//! Built-in GPUI 0.3 Asciinema v2 (`.cast`) Replay Viewer modal for `pawsh.recorder`.
//!
//! Renders decoded `.cast` frames from an isolated [`pawsh_term::TerminalEngine`] snapshot
//! with true ANSI foreground/background colors, Play/Pause, Restart, interactive Seek Bar,
//! Speed Control (`0.5x`, `1x`, `1.5x`, `2x`, `4x`), elapsed/total duration, markers,
//! recent recordings browser, and one-click session export actions.

use crate::ACTIONS;
use crate::i18n::RecorderKey;
use crate::replay::{RecordingFileEntry, ReplayMarker, ReplaySpeed, format_duration_mmss};
use crate::state::{RecorderFeedback, RecorderInputFocus, RecorderMessage, RecorderState};
use gpui_kit::{
    AnyElement, FontWeight, Hsla, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{CellFlags, ColorSpec, PackedColor, TerminalRow, TerminalSnapshot};
use pawsh_term::ExportFormat;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Chip, ComponentTheme, ControlSize, EmptyState,
    IconButton, ListRow, Modal, Slider, TextInput, Tone, VirtualList,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, IconName, MotionPolicy, ResolvedTheme, SliderPickHandler, WhenExt,
    WorkspaceRenderView, rgb_to_hsla,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Immutable snapshot passed into [`render_replay_overlay`] so no lock is held during GPUI painting.
pub struct ReplayRenderSnapshot {
    pub has_recording: bool,
    pub title: String,
    pub file_label: String,
    pub cols: u16,
    pub rows: u16,
    pub playing: bool,
    pub speed: ReplaySpeed,
    pub current_time: f64,
    pub total_duration: f64,
    pub progress: f32,
    pub event_count: usize,
    pub markers: Vec<ReplayMarker>,
    pub snapshot: Option<Arc<TerminalSnapshot>>,
    pub recent: Vec<RecordingFileEntry>,
    pub active_path: Option<PathBuf>,
    pub path_input_text: String,
    pub path_input_cursor: usize,
    pub path_input_anchor: Option<usize>,
    pub path_input_focused: bool,
    pub feedback: Option<RecorderFeedback>,
}

impl ReplayRenderSnapshot {
    pub fn capture(state: &RecorderState) -> Self {
        let path_field = &state.inputs.replay_file_path;
        let (
            has_recording,
            title,
            file_label,
            cols,
            rows,
            playing,
            speed,
            current_time,
            total_duration,
            progress,
            event_count,
            markers,
            snapshot,
            active_path,
        ) = if let Some(player) = &state.replay_player {
            let rec = player.recording();
            let src = player.source_path().map(PathBuf::from);
            let file_label = src
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("recording.cast")
                .to_string();
            let title = rec
                .header
                .title
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| file_label.clone());
            let sz = player.current_size();
            (
                true,
                title,
                file_label,
                sz.cols,
                sz.rows,
                player.is_playing(),
                player.speed(),
                player.current_time(),
                player.total_duration(),
                player.progress_normalized(),
                player.total_event_count(),
                player.markers().to_vec(),
                Some(Arc::clone(player.snapshot())),
                src,
            )
        } else {
            (
                false,
                String::new(),
                String::new(),
                80,
                24,
                false,
                ReplaySpeed::Normal,
                0.0,
                0.0,
                0.0,
                0,
                Vec::new(),
                None,
                None,
            )
        };

        Self {
            has_recording,
            title,
            file_label,
            cols,
            rows,
            playing,
            speed,
            current_time,
            total_duration,
            progress,
            event_count,
            markers,
            snapshot,
            recent: state.recent_recordings.clone(),
            active_path,
            path_input_text: path_field.text().to_string(),
            path_input_cursor: path_field.cursor(),
            path_input_anchor: path_field.selection_anchor(),
            path_input_focused: state.inputs.focused == Some(RecorderInputFocus::ReplayFilePath),
            feedback: state.feedback.clone(),
        }
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: RecorderMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the centered Z5 Asciinema Replay Viewer modal.
pub fn render_replay_overlay(
    snap: &ReplayRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let modal_w = 960.0_f32;
    let modal_max_h = 700.0_f32;
    let stacked_layout = view.viewport_metrics().design_width_or(960.0) < 760.0;

    // Quick export toolbar row for the active live session
    let mut top_bar = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(200.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        TextInput::new(
                            "recorder-replay-path-input",
                            snap.path_input_text.clone(),
                            ct,
                        )
                        .placeholder(view.msg(RecorderKey::ReplayPlaceholderPath))
                        .focused(snap.path_input_focused)
                        .selection(snap.path_input_anchor, snap.path_input_cursor)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_focus(dispatch(
                            sink,
                            RecorderMessage::FocusInput(Some(RecorderInputFocus::ReplayFilePath)),
                        ))
                        .on_selection_change({
                            let sink = Rc::clone(sink);
                            move |anchor, cursor, window, cx| {
                                sink(
                                    ACTIONS.message(RecorderMessage::SetSelection {
                                        focus: RecorderInputFocus::ReplayFilePath,
                                        anchor,
                                        cursor,
                                    }),
                                    window,
                                    cx,
                                );
                            }
                        }),
                    ),
                )
                .child(
                    Button::new(
                        "recorder-replay-load-btn",
                        view.msg(RecorderKey::ActionLoadFile),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::FolderOpen)
                    .motion(motion)
                    .on_click(dispatch(sink, RecorderMessage::LoadReplayFromPathInput)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "recorder-quick-export-txt",
                        view.msg(RecorderKey::ActionExportText),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::FileText)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        RecorderMessage::ExportActive(ExportFormat::PlainText),
                    )),
                )
                .child(
                    Button::new(
                        "recorder-quick-export-ans",
                        view.msg(RecorderKey::ActionExportAnsi),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Terminal)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        RecorderMessage::ExportActive(ExportFormat::RawAnsi),
                    )),
                )
                .child(
                    Button::new(
                        "recorder-quick-export-html",
                        view.msg(RecorderKey::ActionExportHtml),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::FileCode)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        RecorderMessage::ExportActive(ExportFormat::StyledHtml),
                    )),
                ),
        );

    if let Some(fb) = &snap.feedback {
        let (msg, tone) = match fb {
            RecorderFeedback::Success(m) => (m.clone(), Tone::Success),
            RecorderFeedback::Error(m) => (m.clone(), Tone::Danger),
        };
        top_bar = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(top_bar)
            .child(
                Banner::new("recorder-replay-feedback", msg, ct)
                    .tone(tone)
                    .motion(motion)
                    .dismiss(
                        IconName::Close,
                        dispatch(sink, RecorderMessage::DismissFeedback),
                    ),
            );
    }

    // Left rail: Recent recordings list
    let recent_panel = render_recent_recordings_rail(snap, stacked_layout, view, ct, motion, sink);

    // Right main stage: Terminal frame preview + transport controls
    let stage = render_replay_stage(snap, view, theme, ct, motion, sink);

    let main_body = if stacked_layout {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(stage)
            .child(recent_panel)
    } else {
        let mut row = div()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            .gap(px(12.0));
        if snap.has_recording {
            row = row.min_h(px(280.0));
        }
        row.child(recent_panel).child(stage)
    };

    Modal::new("recorder-replay-modal", ct)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.msg(RecorderKey::ReplayTitle))
        .icon(IconName::CircleDot)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(RecorderKey::ActionClose))
        .motion(motion)
        .on_dismiss(dispatch(sink, RecorderMessage::CloseReplayOverlay))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(top_bar)
                .child(main_body),
        )
        .into_any_element()
}

fn render_recent_recordings_rail(
    snap: &ReplayRenderSnapshot,
    full_width: bool,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text_muted)
                .child(view.msg(RecorderKey::ReplayRecent)),
        )
        .child(
            IconButton::new("recorder-replay-refresh", IconName::RefreshCw, ct)
                .variant(ButtonVariant::Ghost)
                .icon_size(13.0)
                .box_size(22.0)
                .motion(motion)
                .on_click(dispatch(sink, RecorderMessage::RefreshRecentRecordings)),
        );

    let list_el: AnyElement = if snap.recent.is_empty() {
        div()
            .id("recorder-recent-list")
            .w_full()
            .child(EmptyState::new(view.msg(RecorderKey::ReplayNoRecordings), ct).motion(motion))
            .into_any_element()
    } else {
        struct RecentRowData {
            title: String,
            subtitle: String,
            path: PathBuf,
            selected: bool,
        }
        let rows: Rc<Vec<RecentRowData>> = Rc::new(
            snap.recent
                .iter()
                .map(|item| {
                    let selected = snap.active_path.as_ref() == Some(&item.path);
                    let title = item.title.clone().unwrap_or_else(|| item.file_name.clone());
                    let kb = (item.file_size_bytes / 1024).max(1);
                    let subtitle = format!("{}×{} · {} KB", item.width, item.height, kb);
                    RecentRowData {
                        title,
                        subtitle,
                        path: item.path.clone(),
                        selected,
                    }
                })
                .collect(),
        );
        let comp_copy = *ct;
        let list_sink = Rc::clone(sink);

        VirtualList::uniform_measured_item("recorder-recent-list", rows.len(), move |idx, _, _| {
            let Some(item) = rows.get(idx) else {
                return div().into_any_element();
            };
            ListRow::new(("recorder-recent-row", idx), item.title.clone(), &comp_copy)
                .subtitle(item.subtitle.clone())
                .selected(item.selected)
                .motion(motion)
                .on_click(dispatch(
                    &list_sink,
                    RecorderMessage::LoadRecordingFile(item.path.clone()),
                ))
                .into_any_element()
        })
        .sizing_behavior(ListSizingBehavior::Infer)
        .row_gap(ui_rem(4.0))
        .motion(motion)
        .w_full()
        .max_h(ui_rem(400.0))
        .into_any_element()
    };

    let mut panel = div()
        .rounded(px(ct.radius_md))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(list_el);

    panel = if full_width {
        panel.w_full()
    } else {
        panel.w(ui_rem(230.0)).flex_shrink_0()
    };

    panel.into_any_element()
}

fn render_replay_stage(
    snap: &ReplayRenderSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    if !snap.has_recording {
        return div()
            .flex_1()
            .min_w(px(0.0))
            .rounded(px(ct.radius_md))
            .bg(ct.control_bg)
            .border_1()
            .border_color(ct.border_subtle)
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.0))
            .child(EmptyState::new(view.msg(RecorderKey::ReplayEmptyStage), ct).motion(motion))
            .into_any_element();
    }

    // Metadata header above terminal canvas
    let meta_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(snap.title.clone()),
                )
                .child(
                    Badge::new(view.fmt(RecorderKey::replay_dims(snap.cols, snap.rows)), ct)
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        view.fmt(RecorderKey::replay_events_count(snap.event_count)),
                        ct,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
                ),
        )
        .child(
            div()
                .max_w(ui_rem(180.0))
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(snap.file_label.clone()),
        );

    // Terminal frame viewport rendered from `TerminalSnapshot`
    let viewport = render_terminal_snapshot_preview(snap.snapshot.as_deref(), theme, ct);

    // Optional timeline markers jump bar
    let mut markers_row = None;
    if !snap.markers.is_empty() {
        let mut strip = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(5.0))
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(RecorderKey::ReplayMarkers)),
            );
        for (idx, marker) in snap.markers.iter().take(10).enumerate() {
            let label = if marker.label.trim().is_empty() {
                format_duration_mmss(marker.time_secs)
            } else {
                format!(
                    "{} ({})",
                    marker.label,
                    format_duration_mmss(marker.time_secs)
                )
            };
            strip = strip.child(
                Chip::new(
                    SharedString::from(format!("recorder-marker-{idx}")),
                    label,
                    ct,
                )
                .active(false)
                .bordered(true)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    RecorderMessage::ReplaySeekSecs(marker.time_secs),
                )),
            );
        }
        markers_row = Some(strip);
    }

    // Transport bar: Play/Pause, Restart, Seek Slider, Elapsed/Total, Speed selector
    let play_label = if snap.playing {
        view.msg(RecorderKey::ActionPause)
    } else {
        view.msg(RecorderKey::ActionPlay)
    };

    let on_seek: SliderPickHandler = {
        let sink = Rc::clone(sink);
        Rc::new(move |norm, window, cx| {
            sink(
                ACTIONS.message(RecorderMessage::ReplaySeekNormalized(norm)),
                window,
                cx,
            );
        })
    };

    let time_display = format!(
        "{} / {}",
        format_duration_mmss(snap.current_time),
        format_duration_mmss(snap.total_duration)
    );

    let mut speed_row = div().flex().flex_wrap().items_center().gap(px(4.0));
    for spd in ReplaySpeed::ALL {
        speed_row = speed_row.child(
            Chip::new(
                SharedString::from(format!("recorder-speed-{}", spd.label())),
                spd.label(),
                ct,
            )
            .active(snap.speed == spd)
            .bordered(true)
            .motion(motion)
            .on_click(dispatch(sink, RecorderMessage::ReplaySetSpeed(spd))),
        );
    }

    let transport = div()
        .w_full()
        .rounded(px(ct.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new("recorder-replay-play-btn", play_label, ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(if snap.playing {
                            IconName::Pause
                        } else {
                            IconName::Play
                        })
                        .motion(motion)
                        .on_click(dispatch(sink, RecorderMessage::ReplayTogglePlay)),
                )
                .child(
                    Button::new(
                        "recorder-replay-restart-btn",
                        view.msg(RecorderKey::ActionRestart),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch(sink, RecorderMessage::ReplayRestart)),
                )
                .child(div().flex_1().min_w(ui_rem(120.0)).child(
                    Slider::new("recorder-replay-seek", snap.progress, ct, on_seek).motion(motion),
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .child(time_display),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(ui_rem(11.0))
                                .text_color(ct.text_muted)
                                .child(view.msg(RecorderKey::ReplaySpeed)),
                        )
                        .child(speed_row),
                ),
        );

    let mut stage = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(meta_row)
        .child(viewport);

    if let Some(markers) = markers_row {
        stage = stage.child(markers);
    }
    stage.child(transport).into_any_element()
}

fn render_terminal_snapshot_preview(
    snapshot: Option<&TerminalSnapshot>,
    theme: &ResolvedTheme,
    ct: &ComponentTheme,
) -> AnyElement {
    let mut canvas = div()
        .id("recorder-replay-canvas")
        .w_full()
        .h(ui_rem(320.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(theme.term_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .p(ui_rem(10.0))
        .overflow_y_scroll()
        .overflow_x_scroll()
        .flex()
        .flex_col()
        .font_family("monospace")
        .text_size(ui_rem(12.0))
        .line_height(ui_rem(16.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if let Some(snap) = snapshot {
        for (row_idx, row) in snap.rows.iter().enumerate() {
            canvas = canvas.child(render_snapshot_row(row_idx, row, theme));
        }
    }
    canvas.smooth_scroll().into_any_element()
}

fn render_snapshot_row(row_idx: usize, row: &TerminalRow, theme: &ResolvedTheme) -> AnyElement {
    let limit = row
        .last_visible_col
        .map_or(0, |c| (c as usize + 1).min(row.cells.len()));

    if limit == 0 {
        return div()
            .id(SharedString::from(format!("replay-row-{row_idx}")))
            .h(ui_rem(16.0))
            .w_full()
            .child(" ")
            .into_any_element();
    }

    let mut line_div = div()
        .id(SharedString::from(format!("replay-row-{row_idx}")))
        .h(ui_rem(16.0))
        .flex()
        .flex_row()
        .items_center()
        .whitespace_nowrap();

    let mut run_text = String::new();
    let mut run_style: Option<(Hsla, Option<Hsla>, bool, bool, bool)> = None;

    let flush = |container: gpui_kit::Stateful<gpui_kit::Div>,
                 text: &mut String,
                 style: Option<(Hsla, Option<Hsla>, bool, bool, bool)>| {
        if text.is_empty() {
            return container;
        }
        let Some((fg, bg, bold, italic, underline)) = style else {
            text.clear();
            return container;
        };
        let owned = std::mem::take(text);
        let span = div()
            .text_color(fg)
            .when_some(bg, Styled::bg)
            .when(bold, |d| d.font_weight(FontWeight::BOLD))
            .when(italic, Styled::italic)
            .when(underline, Styled::underline)
            .whitespace_nowrap()
            .child(owned);
        container.child(span)
    };

    for cell in row.cells.iter().take(limit) {
        if cell
            .flags
            .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let inverse = cell.flags.contains(CellFlags::INVERSE);
        let mut fg = resolve_packed_fg(cell.fg, theme);
        let mut bg = resolve_packed_bg(cell.bg, theme);
        if inverse {
            let eff_bg = bg.unwrap_or(theme.term_bg);
            bg = Some(fg);
            fg = eff_bg;
        }
        if cell.flags.contains(CellFlags::DIM) {
            fg = fg.alpha(0.65);
        }
        let bold = cell.flags.contains(CellFlags::BOLD);
        let italic = cell.flags.contains(CellFlags::ITALIC);
        let underline = cell
            .flags
            .intersects(CellFlags::UNDERLINE | CellFlags::DOUBLE_UNDERLINE | CellFlags::UNDERCURL);
        let style = (fg, bg, bold, italic, underline);
        if run_style != Some(style) {
            line_div = flush(line_div, &mut run_text, run_style);
            run_style = Some(style);
        }
        run_text.push(if cell.ch == '\0' { ' ' } else { cell.ch });
    }
    line_div = flush(line_div, &mut run_text, run_style);
    line_div.into_any_element()
}

fn resolve_packed_fg(color: PackedColor, theme: &ResolvedTheme) -> Hsla {
    match color.to_spec() {
        ColorSpec::DefaultFg | ColorSpec::DefaultBg => theme.term_fg,
        ColorSpec::Indexed(idx) => theme.ansi256[idx as usize],
        ColorSpec::Rgb(rgb) => rgb_to_hsla(rgb, 1.0),
    }
}

fn resolve_packed_bg(color: PackedColor, theme: &ResolvedTheme) -> Option<Hsla> {
    match color.to_spec() {
        ColorSpec::DefaultFg | ColorSpec::DefaultBg => None,
        ColorSpec::Indexed(idx) => Some(theme.ansi256[idx as usize]),
        ColorSpec::Rgb(rgb) => Some(rgb_to_hsla(rgb, 1.0)),
    }
}
