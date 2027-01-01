//! VSCode-style cursor-anchored IntelliSense completion popup renderer.
//!
//! Renders cursor-anchored v2 completion popups ([`render_completion_popup_v2`],
//! [`render_pane_completion_popup_v2`], [`compute_popup_anchor_v2`],
//! [`compute_signature_pill_anchor`]) supporting all 12 semantic
//! [`crate::types::CompletionKind`] categories, top command signatures, standalone parameter-hint
//! pills, adaptive 480px width clamping, and enriched selected-item documentation strips.

use crate::i18n::{IntellisenseKey, kind_badge_key};
use crate::types::{
    ActiveParamHint, CommandSignature, CompletionItem as CompletionItemV2,
    CompletionKind as CompletionKindV2, CompletionResult,
};
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui_kit::{
    AnimationExt, AnyElement, Bounds, FontWeight, InteractiveElement, IntoElement,
    ListSizingBehavior, MouseButton, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, div, point, px, size, transparent_black,
};
use pawsh_core::Locale;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{Badge, VirtualList, VirtualScrollHandle};
use pawsh_ui::motion::{
    MotionPolicy, PopoverEdge, PrepaintMotionElement, lerp_hsla, with_hover_motion,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, ControlSize, HostActionSink, IconName, PaneOverlayContext,
    ResolvedTheme, Tone, UiScale, ViewportScaleMetrics, WhenExt, WorkspaceRenderView, render_icon,
};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Maximum logical width of the upgraded adaptive completion popup.
pub const POPUP_MAX_WIDTH: f32 = 480.0;
/// Preferred minimum logical width of a full completion popup when pane space permits.
pub const POPUP_MIN_WIDTH: f32 = 260.0;
/// Hard lower-bound width floor used inside narrow split panes before matching exact pane width.
pub const POPUP_HARD_MIN_WIDTH: f32 = 200.0;

const LEGACY_POPUP_WIDTH_TARGET: f32 = 396.0;
const PILL_MIN_WIDTH: f32 = 160.0;
const PILL_HEIGHT: f32 = 30.0;
const SIGNATURE_HEADER_HEIGHT: f32 = 28.0;
const POPUP_ENTER_TRAVEL_PX: f32 = 6.0;
const POPUP_MAX_ENTER_DURATION: Duration = Duration::from_millis(85);
const ROW_HEIGHT: f32 = 26.0;
const ROW_GAP: f32 = 1.0;
const LIST_PAD_Y: f32 = 8.0;
const BORDER_Y: f32 = 2.0;
const MAX_LIST_HEIGHT: f32 = 260.0;
const DOCS_STRIP_HEIGHT: f32 = 24.0;
const DOCS_STRIP_SINGLE_LINE_HEIGHT: f32 = 28.0;
const DOCS_STRIP_TWO_LINE_HEIGHT: f32 = 46.0;
const DOCS_STRIP_THREE_LINE_HEIGHT: f32 = 62.0;
const FOOTER_HEIGHT: f32 = 24.0;
const CURSOR_GAP: f32 = 4.0;
const EDGE_MARGIN: f32 = 8.0;

#[inline]
const fn monospace_font_family() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

/// Callback invoked when the user clicks completion row `idx` in [`render_completion_popup_v2`].
pub type PopupClickCallback = Rc<dyn Fn(usize, &mut gpui_kit::Window, &mut gpui_kit::App)>;

/// Visual presentation tokens for a v2 [`CompletionKindV2`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindVisual {
    pub icon: IconName,
    pub tone: Tone,
    pub badge_key: IntellisenseKey,
}

/// Maps every v2 [`CompletionKindV2`] to a distinct [`IconName`], semantic [`Tone`], and
/// localized [`IntellisenseKey`] badge label.
#[inline]
#[must_use]
pub const fn completion_kind_visual(kind: CompletionKindV2) -> KindVisual {
    let (icon, tone) = match kind {
        CompletionKindV2::Command => (IconName::Terminal, Tone::Accent),
        CompletionKindV2::Builtin => (IconName::Command, Tone::Accent),
        CompletionKindV2::Subcommand => (IconName::ChevronRight, Tone::Accent),
        CompletionKindV2::Flag => (IconName::Flag, Tone::Warning),
        CompletionKindV2::ArgValue => (IconName::Check, Tone::Success),
        CompletionKindV2::Directory => (IconName::Folder, Tone::Success),
        CompletionKindV2::File => (IconName::File, Tone::Neutral),
        CompletionKindV2::GitRef => (IconName::GitBranch, Tone::Success),
        CompletionKindV2::Target => (IconName::Zap, Tone::Warning),
        CompletionKindV2::Host => (IconName::Server, Tone::Accent),
        CompletionKindV2::EnvVar => (IconName::Key, Tone::Warning),
        CompletionKindV2::History => (IconName::History, Tone::Neutral),
    };
    KindVisual {
        icon,
        tone,
        badge_key: kind_badge_key(kind),
    }
}

/// Maps `anchor.flipped_above` to the matching [`PopoverEdge`] so the popup slides downward from
/// the cursor when anchored below (`Top`) and upward from the cursor when flipped above (`Bottom`).
#[inline]
#[must_use]
pub const fn popup_popover_edge(flipped_above: bool) -> PopoverEdge {
    if flipped_above {
        PopoverEdge::Bottom
    } else {
        PopoverEdge::Top
    }
}

/// Returns `true` when the cursor-anchored completion popup should animate its entrance
/// (`Ultra` / `Balanced`); returns `false` (instant zero-frame reveal) on `LowEnd` / `Minimal` /
/// `Off` or OS reduced motion.
#[inline]
#[must_use]
pub fn popup_should_animate(policy: &MotionPolicy, reduce_motion: bool) -> bool {
    !reduce_motion
        && policy.should_animate_overlay()
        && policy.should_animate_control()
        && !policy.popover_duration.is_zero()
}

/// Computed pane-local anchor coordinates for the completion popup or standalone parameter pill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupAnchor {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub estimated_height: f32,
    pub flipped_above: bool,
}

/// Presentation options passed to [`render_completion_popup_v2`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupRenderOptions {
    pub pane_id: u64,
    pub selected_index: usize,
    pub scroll_offset: usize,
    pub open_epoch: u64,
    pub show_descriptions: bool,
    pub show_parameter_hints: bool,
    pub enter_accepts: bool,
    pub locale: Locale,
    pub reduce_motion: bool,
}

impl Default for PopupRenderOptions {
    fn default() -> Self {
        Self {
            pane_id: 0,
            selected_index: 0,
            scroll_offset: 0,
            open_epoch: 0,
            show_descriptions: true,
            show_parameter_hints: true,
            enter_accepts: false,
            locale: Locale::En,
            reduce_motion: false,
        }
    }
}

/// Strictly clamps a `100%`-authored design width into `[min_design, max_design]` and scales it
/// into logical pane pixels via [`ViewportScaleMetrics`], guaranteeing fit inside
/// `(pane_w - 16.0).max(hard_floor)` and never exceeding `pane_w` on ultra-narrow split panes.
#[inline]
fn clamp_popup_width_scaled(
    metrics: ViewportScaleMetrics,
    desired_design: f32,
    min_design: f32,
    max_design: f32,
) -> f32 {
    let clamped_design = desired_design.clamp(min_design, max_design);
    let hard_floor_px = min_design.min(POPUP_HARD_MIN_WIDTH);
    f32::from(metrics.clamp_width_px(clamped_design, hard_floor_px, max_design, EDGE_MARGIN * 2.0))
}

/// Strictly clamps popup horizontal origin so `left >= 0.0` and `left + width <= pane_w`.
#[inline]
fn clamp_popup_left(rel_x: f32, width: f32, raw_pane_w: f32) -> f32 {
    let pane_w = raw_pane_w.max(1.0);
    if pane_w <= width + EDGE_MARGIN * 2.0 {
        ((pane_w - width) * 0.5).max(0.0)
    } else {
        let max_left = (pane_w - width - EDGE_MARGIN).max(EDGE_MARGIN);
        rel_x.clamp(EDGE_MARGIN, max_left)
    }
}

/// Places the popup directly below the cursor when room exists, flipping cleanly above near the
/// bottom edge of `pane_bounds` and strictly clamping within `[EDGE_MARGIN, pane_h - EDGE_MARGIN]`.
#[inline]
fn place_popup_vertically(
    rel_y: f32,
    cursor_h: f32,
    estimated_height: f32,
    pane_h: f32,
) -> (f32, bool) {
    let below_top = rel_y + cursor_h + CURSOR_GAP;
    let above_top = rel_y - estimated_height - CURSOR_GAP;
    let max_top = (pane_h - estimated_height - EDGE_MARGIN).max(EDGE_MARGIN);

    if below_top + estimated_height <= pane_h - EDGE_MARGIN {
        (below_top.clamp(EDGE_MARGIN, max_top), false)
    } else if above_top >= EDGE_MARGIN || rel_y > pane_h * 0.5 {
        (above_top.clamp(EDGE_MARGIN, max_top), true)
    } else {
        (below_top.clamp(EDGE_MARGIN, max_top), false)
    }
}

/// Computes pane-local `(left, top, width, height)` directly below `cursor_rect`, automatically
/// flipping cleanly above the cursor near the bottom edge of `pane_bounds` and clamping width &
/// height cleanly inside `pane_bounds`.
pub fn compute_popup_anchor(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    item_count: usize,
) -> PopupAnchor {
    compute_popup_anchor_with_docs(pane_bounds, cursor_rect, line_height, item_count, false)
}

/// Variant of [`compute_popup_anchor`] accounting for the optional 1-line selected-item docs strip.
pub fn compute_popup_anchor_with_docs(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    item_count: usize,
    has_docs_strip: bool,
) -> PopupAnchor {
    compute_popup_anchor_with_docs_scaled(
        pane_bounds,
        cursor_rect,
        line_height,
        item_count,
        has_docs_strip,
        UiScale::default(),
    )
}

/// Scale-aware variant of [`compute_popup_anchor_with_docs`] sizing rows, docs strip, footer, and
/// flip thresholds according to `scale` (`0.75..=2.0`) via [`ViewportScaleMetrics`].
pub fn compute_popup_anchor_with_docs_scaled(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    item_count: usize,
    has_docs_strip: bool,
    scale: UiScale,
) -> PopupAnchor {
    let metrics = ViewportScaleMetrics::new(pane_bounds.size, scale);
    let raw_pane_w = metrics.viewport_width_px().max(1.0);
    let pane_h = metrics.viewport_height_px().max(96.0);

    let rel_x = f32::from(cursor_rect.origin.x - pane_bounds.origin.x);
    let rel_y = f32::from(cursor_rect.origin.y - pane_bounds.origin.y);
    let cursor_h = f32::from(cursor_rect.size.height)
        .max(line_height)
        .max(16.0);

    let width = clamp_popup_width_scaled(
        metrics,
        LEGACY_POPUP_WIDTH_TARGET,
        POPUP_MIN_WIDTH,
        POPUP_MAX_WIDTH,
    );
    let row_h = scale.to_px_f32(ROW_HEIGHT);
    let row_gap = scale.to_px_f32(ROW_GAP);
    let list_pad_y = scale.to_px_f32(LIST_PAD_Y);
    let max_list_cap = scale.to_px_f32(MAX_LIST_HEIGHT);
    let footer_h = scale.to_px_f32(FOOTER_HEIGHT);
    let docs_h = if has_docs_strip {
        scale.to_px_f32(DOCS_STRIP_HEIGHT)
    } else {
        0.0
    };
    let chrome_h = footer_h + BORDER_Y + docs_h;
    let avail_total_h = (pane_h - EDGE_MARGIN * 2.0).max(row_h + footer_h + BORDER_Y);
    let min_list_h = (row_h * 2.0 + row_gap + list_pad_y).min(max_list_cap);
    let avail_list_h = (avail_total_h - chrome_h).max(row_h + list_pad_y);
    let max_list_h = avail_list_h.clamp(min_list_h.min(avail_list_h), max_list_cap);
    let n = item_count.max(1) as f32;
    let natural_list_h = n * row_h + (n - 1.0) * row_gap + list_pad_y;
    let list_h = natural_list_h.min(max_list_h);
    let estimated_height = (list_h + chrome_h).min(avail_total_h);

    let (top, flipped_above) = place_popup_vertically(rel_y, cursor_h, estimated_height, pane_h);
    let left = clamp_popup_left(rel_x, width, raw_pane_w);

    PopupAnchor {
        left,
        top,
        width,
        estimated_height,
        flipped_above,
    }
}

/// Estimates natural content width for a standalone parameter-hint or usage pill.
fn estimate_signature_pill_width(signature: &CommandSignature) -> f32 {
    if let Some(param) = signature.active_param.as_ref() {
        let flag_w = param
            .flag_label
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or(0.0, |s| s.chars().count() as f32 * 7.0 + 18.0);
        let name_w = param.name.chars().count() as f32 * 7.4 + 12.0;
        let desc_w = if param.description.is_empty() {
            0.0
        } else {
            param.description.chars().count().min(48) as f32 * 6.5 + 12.0
        };
        let status_badge_w = 58.0;
        // Icon + horizontal padding + gaps
        40.0 + flag_w + name_w + desc_w + status_badge_w
    } else {
        let syntax_src = if signature.syntax.is_empty() {
            signature.command_path.as_str()
        } else {
            signature.syntax.as_str()
        };
        let syntax_w = syntax_src.chars().count().min(56) as f32 * 7.0;
        let ctx_w = signature
            .context_label
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or(0.0, |s| s.chars().count().min(20) as f32 * 6.5 + 24.0);
        48.0 + syntax_w + ctx_w
    }
}

/// Computes pane-local geometry for a sleek 1-line standalone parameter-hint pill (`result.is_signature_only()`).
pub fn compute_signature_pill_anchor(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    signature: &CommandSignature,
) -> PopupAnchor {
    compute_signature_pill_anchor_scaled(
        pane_bounds,
        cursor_rect,
        line_height,
        signature,
        UiScale::default(),
    )
}

/// Scale-aware variant of [`compute_signature_pill_anchor`] using [`ViewportScaleMetrics`].
pub fn compute_signature_pill_anchor_scaled(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    signature: &CommandSignature,
    scale: UiScale,
) -> PopupAnchor {
    let metrics = ViewportScaleMetrics::new(pane_bounds.size, scale);
    let raw_pane_w = metrics.viewport_width_px().max(1.0);
    let pane_h = metrics.viewport_height_px().max(48.0);

    let rel_x = f32::from(cursor_rect.origin.x - pane_bounds.origin.x);
    let rel_y = f32::from(cursor_rect.origin.y - pane_bounds.origin.y);
    let cursor_h = f32::from(cursor_rect.size.height)
        .max(line_height)
        .max(16.0);

    let desired_w = estimate_signature_pill_width(signature);
    let width = clamp_popup_width_scaled(metrics, desired_w, PILL_MIN_WIDTH, POPUP_MAX_WIDTH);
    let natural_pill_h = scale.to_px_f32(PILL_HEIGHT) + BORDER_Y;
    let min_pill_h = scale
        .to_px_f32(24.0)
        .min((pane_h - EDGE_MARGIN * 2.0).max(24.0));
    let estimated_height = natural_pill_h.min((pane_h - EDGE_MARGIN * 2.0).max(min_pill_h));

    let (top, flipped_above) = place_popup_vertically(rel_y, cursor_h, estimated_height, pane_h);
    let left = clamp_popup_left(rel_x, width, raw_pane_w);

    PopupAnchor {
        left,
        top,
        width,
        estimated_height,
        flipped_above,
    }
}

/// Returns `true` when `item` carries rich documentation content worth rendering in the docs strip.
#[inline]
fn item_has_docs_strip(item: &CompletionItemV2, show_descriptions: bool) -> bool {
    show_descriptions
        && (!item.description.is_empty()
            || item.flag_aliases.is_some()
            || item.source_tag.is_some())
}

/// Estimates docs strip height based on whether the selected item shows a description and whether
/// that description wraps onto a second line at `popup_width`.
fn estimate_docs_strip_height(
    item: Option<&CompletionItemV2>,
    show_descriptions: bool,
    popup_width: f32,
) -> f32 {
    let Some(selected) = item.filter(|it| item_has_docs_strip(it, show_descriptions)) else {
        return 0.0;
    };
    if selected.description.is_empty() {
        return DOCS_STRIP_SINGLE_LINE_HEIGHT;
    }
    let usable_w = (popup_width - 20.0).max(140.0);
    let approx_chars_per_line = (usable_w / 6.3).max(20.0);
    let desc_chars = selected.description.chars().count() as f32;
    if desc_chars > approx_chars_per_line {
        DOCS_STRIP_THREE_LINE_HEIGHT
    } else {
        DOCS_STRIP_TWO_LINE_HEIGHT
    }
}

/// Estimates ideal adaptive width (`260..=480px`) from visible items, signature header, and docs strip.
fn estimate_completion_list_width(
    result: &CompletionResult,
    selected_index: usize,
    show_descriptions: bool,
    show_parameter_hints: bool,
) -> f32 {
    let mut desired = POPUP_MIN_WIDTH;

    for item in result.items.iter().take(16) {
        let label_w = item.label.chars().count().min(36) as f32 * 7.5;
        let detail_w = item
            .detail
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or(0.0, |d| d.chars().count().min(20) as f32 * 6.5 + 22.0);
        let desc_w = if show_descriptions && !item.description.is_empty() {
            item.description.chars().count().min(32) as f32 * 6.2 + 20.0
        } else {
            0.0
        };
        // Kind badge (~54px) + gaps + row padding (~32px)
        let row_w = 86.0 + label_w + detail_w + desc_w;
        if row_w > desired {
            desired = row_w;
        }
    }

    if show_parameter_hints && let Some(sig) = result.signature.as_ref() {
        let syntax_src = if sig.syntax.is_empty() {
            sig.command_path.as_str()
        } else {
            sig.syntax.as_str()
        };
        let mut sig_w = 34.0 + syntax_src.chars().count().min(50) as f32 * 6.8;
        if let Some(ctx) = sig.context_label.as_deref().filter(|s| !s.is_empty()) {
            sig_w += ctx.chars().count().min(20) as f32 * 6.5 + 28.0;
        }
        if sig_w > desired {
            desired = sig_w;
        }
    }

    if let Some(selected) = result
        .items
        .get(selected_index.min(result.items.len().saturating_sub(1)))
        .filter(|it| item_has_docs_strip(it, show_descriptions))
    {
        let heading_len = format_selected_item_header(selected)
            .chars()
            .count()
            .min(48) as f32;
        let source_w = selected
            .source_tag
            .as_deref()
            .filter(|s| !s.is_empty())
            .map_or(0.0, |s| s.chars().count().min(14) as f32 * 6.5 + 24.0);
        let heading_w = 32.0 + heading_len * 6.8 + source_w;
        if heading_w > desired {
            desired = heading_w;
        }
        if !selected.description.is_empty() {
            let desc_w = 28.0 + selected.description.chars().count().min(60) as f32 * 6.3;
            if desc_w > desired {
                desired = desc_w;
            }
        }
    }

    desired.clamp(POPUP_MIN_WIDTH, POPUP_MAX_WIDTH)
}

/// Computes adaptive, pane-clamped geometry for a v2 [`CompletionResult`], automatically choosing
/// either the sleek standalone parameter-hint pill or the full completion popup layout.
pub fn compute_popup_anchor_v2(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    result: &CompletionResult,
    selected_index: usize,
    show_descriptions: bool,
    show_parameter_hints: bool,
) -> PopupAnchor {
    compute_popup_anchor_v2_scaled(
        pane_bounds,
        cursor_rect,
        line_height,
        result,
        selected_index,
        show_descriptions,
        show_parameter_hints,
        UiScale::default(),
    )
}

/// Scale-aware variant of [`compute_popup_anchor_v2`] sizing row height, max list height,
/// signature/docs/footer chrome, adaptive width, and above/below flip thresholds via
/// [`ViewportScaleMetrics`] so scaled rows at `1.5×–2.0×` are never clipped.
#[allow(
    clippy::too_many_arguments,
    reason = "public scale-aware anchor calculator takes pane/cursor bounds, line height, completion result, selection, display flags, and UiScale"
)]
pub fn compute_popup_anchor_v2_scaled(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    result: &CompletionResult,
    selected_index: usize,
    show_descriptions: bool,
    show_parameter_hints: bool,
    scale: UiScale,
) -> PopupAnchor {
    if result.is_signature_only()
        && let Some(sig) = result.signature.as_ref()
    {
        return compute_signature_pill_anchor_scaled(
            pane_bounds,
            cursor_rect,
            line_height,
            sig,
            scale,
        );
    }

    let metrics = ViewportScaleMetrics::new(pane_bounds.size, scale);
    let raw_pane_w = metrics.viewport_width_px().max(1.0);
    let pane_h = metrics.viewport_height_px().max(96.0);

    let rel_x = f32::from(cursor_rect.origin.x - pane_bounds.origin.x);
    let rel_y = f32::from(cursor_rect.origin.y - pane_bounds.origin.y);
    let cursor_h = f32::from(cursor_rect.size.height)
        .max(line_height)
        .max(16.0);

    let desired_w = estimate_completion_list_width(
        result,
        selected_index,
        show_descriptions,
        show_parameter_hints,
    );
    let width = clamp_popup_width_scaled(metrics, desired_w, POPUP_MIN_WIDTH, POPUP_MAX_WIDTH);

    let row_h = scale.to_px_f32(ROW_HEIGHT);
    let row_gap = scale.to_px_f32(ROW_GAP);
    let list_pad_y = scale.to_px_f32(LIST_PAD_Y);
    let max_list_cap = scale.to_px_f32(MAX_LIST_HEIGHT);
    let footer_h = scale.to_px_f32(FOOTER_HEIGHT);
    let has_sig_header = show_parameter_hints && result.signature.is_some();
    let sig_h = if has_sig_header {
        scale.to_px_f32(SIGNATURE_HEADER_HEIGHT)
    } else {
        0.0
    };
    let selected_item = result
        .items
        .get(selected_index.min(result.items.len().saturating_sub(1)));
    let docs_h = scale.to_px_f32(estimate_docs_strip_height(
        selected_item,
        show_descriptions,
        scale.to_design(width),
    ));
    let chrome_h = footer_h + BORDER_Y + docs_h + sig_h;

    let min_list_h = row_h + list_pad_y;
    let avail_total_h = (pane_h - EDGE_MARGIN * 2.0).max(row_h + footer_h + BORDER_Y);
    let max_list_h = (avail_total_h - chrome_h).clamp(min_list_h, max_list_cap);
    let n = result.items.len().max(1) as f32;
    let natural_list_h = n * row_h + (n - 1.0) * row_gap + list_pad_y;
    let list_h = natural_list_h.min(max_list_h);
    let estimated_height = (list_h + chrome_h).min(avail_total_h);

    let (top, flipped_above) = place_popup_vertically(rel_y, cursor_h, estimated_height, pane_h);
    let left = clamp_popup_left(rel_x, width, raw_pane_w);

    PopupAnchor {
        left,
        top,
        width,
        estimated_height,
        flipped_above,
    }
}

/// Groups a label into contiguous `(text_slice, is_matched)` runs so the UI renders matched
/// characters with accent bold styling without allocating one element per character.
pub fn split_highlight_runs<'a>(label: &'a str, match_indices: &[usize]) -> Vec<(&'a str, bool)> {
    if label.is_empty() {
        return Vec::new();
    }
    if match_indices.is_empty() {
        return vec![(label, false)];
    }

    let mut runs = Vec::with_capacity(match_indices.len().min(8) * 2 + 1);
    let mut mi = 0usize;
    let mut run_start_byte = 0usize;
    let mut current_matched: Option<bool> = None;

    for (char_idx, (byte_idx, _)) in label.char_indices().enumerate() {
        while mi < match_indices.len() && match_indices[mi] < char_idx {
            mi += 1;
        }
        let is_matched = mi < match_indices.len() && match_indices[mi] == char_idx;
        match current_matched {
            None => {
                run_start_byte = byte_idx;
                current_matched = Some(is_matched);
            }
            Some(prev) if prev != is_matched => {
                runs.push((&label[run_start_byte..byte_idx], prev));
                run_start_byte = byte_idx;
                current_matched = Some(is_matched);
            }
            Some(_) => {}
        }
    }

    if let Some(prev) = current_matched
        && run_start_byte < label.len()
    {
        runs.push((&label[run_start_byte..], prev));
    }

    runs
}

/// Splits a command `syntax` string into `(slice, is_active_param)` runs so the active parameter
/// token (e.g. `<branch>` or `<path>...`) renders in accent bold styling.
///
/// Returns `(runs, matched_inline)` where `matched_inline` is `true` if `active_param_name` was
/// located inside `syntax`.
pub fn split_signature_highlight<'a>(
    syntax: &'a str,
    active_param_name: Option<&str>,
) -> (Vec<(&'a str, bool)>, bool) {
    if syntax.is_empty() {
        return (Vec::new(), false);
    }
    let Some(raw_param) = active_param_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return (vec![(syntax, false)], false);
    };

    // Try matching the parameter as written (`<branch>`), or angle-wrapped (`<branch>` when
    // caller passed `branch`), and include any immediate `...` variadic suffix.
    let bracketed = if raw_param.starts_with('<') && raw_param.ends_with('>') {
        None
    } else {
        Some(format!("<{raw_param}>"))
    };

    let found = bracketed
        .as_deref()
        .and_then(|needle| syntax.find(needle).map(|start| (start, needle.len())))
        .or_else(|| syntax.find(raw_param).map(|start| (start, raw_param.len())));

    let Some((start, base_len)) = found else {
        return (vec![(syntax, false)], false);
    };

    let mut end = start + base_len;
    if syntax[end..].starts_with("...") {
        end += 3;
    }

    let mut runs = Vec::with_capacity(3);
    if start > 0 {
        runs.push((&syntax[..start], false));
    }
    runs.push((&syntax[start..end], true));
    if end < syntax.len() {
        runs.push((&syntax[end..], false));
    }
    (runs, true)
}

/// Formats the heading line of the selected-item documentation strip, preferring full flag aliases
/// (`-m, --message <message>`) when present, else `label + detail`.
#[must_use]
pub fn format_selected_item_header(item: &CompletionItemV2) -> String {
    let detail = item
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(aliases) = item
        .flag_aliases
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(d) = detail
            && !aliases.contains(d)
        {
            return format!("{aliases} {d}");
        }
        return aliases.to_string();
    }
    if let Some(d) = detail {
        format!("{} {d}", item.label)
    } else {
        item.label.clone()
    }
}

/// Renders a v2 [`CompletionResult`] directly inside a terminal pane overlay, automatically
/// subtracting `ctx.scrollbar_inset_px`, computing [`PopupAnchor`], and wiring click acceptance to
/// `sink`.
///
/// Returns `None` when the result is empty or when a signature-only result is suppressed by
/// `show_parameter_hints == false`.
#[allow(
    clippy::too_many_arguments,
    reason = "public GPUI overlay renderer receives completion state, display flags, scroll handle, and render context"
)]
pub fn render_pane_completion_popup_v2(
    result: &CompletionResult,
    selected_index: usize,
    scroll_offset: usize,
    open_epoch: u64,
    show_descriptions: bool,
    show_parameter_hints: bool,
    enter_accepts: bool,
    scroll_handle: &VirtualScrollHandle,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if result.is_empty() || (result.is_signature_only() && !show_parameter_hints) {
        return None;
    }

    let inset = ctx.scrollbar_inset_px.max(0.0);
    let usable_w = (f32::from(ctx.pane_bounds.size.width) - inset).max(1.0);
    let effective_bounds = Bounds::new(
        ctx.pane_bounds.origin,
        size(px(usable_w), ctx.pane_bounds.size.height),
    );
    let scale = view.viewport_metrics().scale;
    let anchor = compute_popup_anchor_v2_scaled(
        effective_bounds,
        ctx.cursor_rect,
        ctx.line_height,
        result,
        selected_index,
        show_descriptions,
        show_parameter_hints,
        scale,
    );

    let click_sink = Rc::clone(sink);
    let on_click: PopupClickCallback = Rc::new(move |idx, window, cx| {
        click_sink(
            ACTIONS.message(IntelliSenseMsg::AcceptIndex(idx)),
            window,
            cx,
        );
    });

    let options = PopupRenderOptions {
        pane_id: ctx.pane_id.as_u64(),
        selected_index,
        scroll_offset,
        open_epoch,
        show_descriptions,
        show_parameter_hints,
        enter_accepts,
        locale: view.i18n.locale(),
        reduce_motion: view.reduce_motion,
    };
    let motion = view.effective_motion();

    Some(render_completion_popup_v2(
        result,
        anchor,
        options,
        scroll_handle,
        view.theme.as_ref(),
        &motion,
        &on_click,
    ))
}

/// Renders the upgraded v2 completion popup (or sleek 1-line standalone parameter-hint pill when
/// `result.is_signature_only()`).
pub fn render_completion_popup_v2(
    result: &CompletionResult,
    anchor: PopupAnchor,
    options: PopupRenderOptions,
    scroll_handle: &VirtualScrollHandle,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_click: &PopupClickCallback,
) -> AnyElement {
    if result.is_empty() || (result.is_signature_only() && !options.show_parameter_hints) {
        return div().into_any_element();
    }

    if result.is_signature_only()
        && let Some(sig) = result.signature.as_ref()
    {
        return render_signature_pill_v2(sig, result.loading, anchor, options, theme, motion);
    }

    let scale = theme.ui_scale();
    let width_design = scale.to_design(anchor.width);
    let locale = options.locale;
    let selected_idx = options
        .selected_index
        .min(result.items.len().saturating_sub(1));
    let selected_item = result.items.get(selected_idx);

    let active_sig = options
        .show_parameter_hints
        .then_some(result.signature.as_ref())
        .flatten();
    let has_sig_header = active_sig.is_some();
    let row_h = scale.to_px_f32(ROW_HEIGHT);
    let list_pad_y = scale.to_px_f32(LIST_PAD_Y);
    let max_list_cap = scale.to_px_f32(MAX_LIST_HEIGHT);
    let docs_h = scale.to_px_f32(estimate_docs_strip_height(
        selected_item,
        options.show_descriptions,
        width_design,
    ));
    let chrome_h = scale.to_px_f32(FOOTER_HEIGHT)
        + BORDER_Y
        + docs_h
        + if has_sig_header {
            scale.to_px_f32(SIGNATURE_HEADER_HEIGHT)
        } else {
            0.0
        };
    let min_list_h = (row_h + list_pad_y)
        .min((anchor.estimated_height - scale.to_px_f32(FOOTER_HEIGHT) - BORDER_Y).max(row_h));
    let max_list_h = (anchor.estimated_height - chrome_h)
        .min(max_list_cap)
        .max(min_list_h);

    let show_desc_col = options.show_descriptions && width_design >= 300.0;
    let desc_max_w = if width_design >= 430.0 {
        200.0
    } else if width_design >= 360.0 {
        156.0
    } else {
        116.0
    };
    let detail_max_w = if width_design >= 400.0 { 120.0 } else { 90.0 };

    let start_offset = if options.scroll_offset < result.items.len() {
        options.scroll_offset
    } else {
        0
    };

    let items_rc: Rc<[CompletionItemV2]> = Rc::from(&result.items[start_offset..]);
    let item_count = items_rc.len();
    let theme_arc = Arc::new(theme.clone());
    let motion_copy = *motion;
    let click_cb = Rc::clone(on_click);

    let rows = VirtualList::uniform_item(
        ("intellisense-rows-v2", options.pane_id),
        item_count,
        ui_rem(ROW_HEIGHT),
        move |rel_idx, _, _| {
            let Some(item) = items_rc.get(rel_idx) else {
                return div().into_any_element();
            };
            let idx = start_offset + rel_idx;
            let is_selected = idx == selected_idx;
            render_completion_row_v2(
                idx,
                item,
                is_selected,
                show_desc_col,
                desc_max_w,
                detail_max_w,
                locale,
                theme_arc.as_ref(),
                &motion_copy,
                Rc::clone(&click_cb),
            )
            .into_any_element()
        },
    )
    .row_gap(ui_rem(ROW_GAP))
    .sizing_behavior(ListSizingBehavior::Infer)
    .motion(*motion)
    .track_scroll(scroll_handle)
    .w_full()
    .max_h(px(max_list_h))
    .min_h(px(0.0))
    .p(ui_rem(4.0));

    let max_surface_h =
        (anchor.estimated_height + scale.to_px_f32(28.0)).max(anchor.estimated_height);
    let mut surface = build_popover_shell(
        ("intellisense-popup-surface-v2", options.pane_id),
        theme,
        motion,
    )
    .max_h(px(max_surface_h));

    if let Some(sig) = active_sig {
        surface = surface.child(render_signature_header_strip(
            sig,
            result.loading,
            width_design,
            locale,
            theme,
        ));
    }

    surface = surface.child(rows);

    if let Some(sel) = selected_item.filter(|it| item_has_docs_strip(it, options.show_descriptions))
    {
        surface = surface.child(render_selected_docs_strip(sel, theme));
    }

    let footer = render_footer_strip_v2(
        selected_idx,
        result.items.len(),
        result.loading && !has_sig_header,
        width_design,
        options.enter_accepts,
        locale,
        theme,
    );
    let surface = surface.child(footer);

    wrap_positioned_popup(
        ("intellisense-popup-v2", options.pane_id),
        ("intellisense-popup-enter-v2", options.open_epoch),
        surface,
        anchor,
        motion,
        options.reduce_motion,
    )
}

fn build_popover_shell(
    id: (&'static str, u64),
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let ct = &theme.components;
    div()
        .id(id)
        .relative()
        .w_full()
        .rounded(ui_rem(ct.radius_md))
        .when(!ct.acrylic_blur, |d| d.bg(ct.popover_bg))
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.popover_shadow(motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingPopover, ct.popover_bg, ct)
                .radius(ct.radius_md),
        )
        .when(!ct.acrylic_blur, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(ct.specular_rim),
            )
        })
}

fn wrap_positioned_popup(
    outer_id: (&'static str, u64),
    anim_id: (&'static str, u64),
    surface: gpui_kit::Stateful<gpui_kit::Div>,
    anchor: PopupAnchor,
    motion: &MotionPolicy,
    reduce_motion: bool,
) -> AnyElement {
    let animated_surface: AnyElement = if popup_should_animate(motion, reduce_motion) {
        let edge = popup_popover_edge(anchor.flipped_above);
        let travel = if motion.page_slide_motion {
            POPUP_ENTER_TRAVEL_PX
        } else {
            0.0
        };
        let (dx, dy) = edge.enter_offset(travel);
        let anim_dur = motion.popover_duration.min(POPUP_MAX_ENTER_DURATION);
        let anim = motion.build_animation(anim_dur, motion.panel_easing);
        PrepaintMotionElement::new(surface, point(px(0.0), px(0.0)), false)
            .with_animation(anim_id, anim, move |el, t| {
                let inv = 1.0 - t;
                el.with_offset(point(px(dx * inv), px(dy * inv)))
                    .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
            })
            .into_any_element()
    } else {
        surface.into_any_element()
    };

    div()
        .id(outer_id)
        .absolute()
        .left(px(anchor.left))
        .top(px(anchor.top))
        .w(px(anchor.width))
        .child(animated_surface)
        .into_any_element()
}

fn render_signature_pill_v2(
    signature: &CommandSignature,
    loading: bool,
    anchor: PopupAnchor,
    options: PopupRenderOptions,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let ct = &theme.components;
    let width_design = theme.ui_scale().to_design(anchor.width);
    let locale = options.locale;
    let mono = monospace_font_family();

    let mut content = div()
        .min_h(ui_rem(PILL_HEIGHT))
        .w_full()
        .px(ui_rem(10.0))
        .py(ui_rem(5.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .overflow_hidden();

    if let Some(param) = signature.active_param.as_ref() {
        let lead_icon = if param.flag_label.is_some() {
            IconName::Sliders
        } else {
            IconName::Terminal
        };
        content = content.child(render_icon(lead_icon, 12.0, ct.accent));

        if let Some(flag_label) = param
            .flag_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            content = content.child(
                div()
                    .flex_shrink_0()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded(ui_rem(ct.radius_xs))
                    .bg(ct.pill_bg)
                    .font_family(mono)
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
                    .child(flag_label.to_string()),
            );
        }

        let param_display = format_param_placeholder(&param.name);
        content = content.child(
            div()
                .flex_shrink_0()
                .font_family(mono)
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.accent)
                .whitespace_nowrap()
                .child(param_display),
        );

        if !param.description.is_empty() {
            content = content.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(param.description.clone()),
            );
        }

        if width_design >= 210.0 {
            let (status_key, status_tone) = if param.required {
                (IntellisenseKey::PopupParamRequired, Tone::Warning)
            } else {
                (IntellisenseKey::PopupParamOptional, Tone::Neutral)
            };
            content = content.child(
                Badge::new(SharedString::new_static(status_key.resolve(locale)), ct)
                    .tone(status_tone)
                    .size(ControlSize::Xs),
            );
        }
    } else {
        let syntax_text = if signature.syntax.is_empty() {
            signature.command_path.clone()
        } else {
            signature.syntax.clone()
        };
        content = content
            .child(render_icon(IconName::Terminal, 12.0, ct.accent))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .font_family(mono)
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(syntax_text),
            );

        if let Some(ctx_label) = signature
            .context_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && width_design >= 250.0
        {
            content = content.child(
                div()
                    .flex_shrink_0()
                    .max_w(ui_rem(124.0))
                    .truncate()
                    .font_family(mono)
                    .text_size(ui_rem(10.0))
                    .text_color(ct.text_muted)
                    .child(ctx_label.to_string()),
            );
        }
    }

    if loading {
        content = content.child(render_icon(IconName::RefreshCw, 11.0, ct.text_muted));
    }

    let surface = build_popover_shell(
        ("intellisense-param-pill-surface", options.pane_id),
        theme,
        motion,
    )
    .child(content);

    wrap_positioned_popup(
        ("intellisense-param-pill", options.pane_id),
        ("intellisense-param-pill-enter", options.open_epoch),
        surface,
        anchor,
        motion,
        options.reduce_motion,
    )
}

fn render_signature_header_strip(
    signature: &CommandSignature,
    loading: bool,
    popup_width_design: f32,
    locale: Locale,
    theme: &ResolvedTheme,
) -> AnyElement {
    let ct = &theme.components;
    let mono = monospace_font_family();

    let syntax_src = if signature.syntax.is_empty() {
        signature.command_path.as_str()
    } else {
        signature.syntax.as_str()
    };
    let active_param_name = signature.active_param.as_ref().map(|p| p.name.as_str());
    let (runs, matched_inline) = split_signature_highlight(syntax_src, active_param_name);

    let mut syntax_row = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(0.0))
        .font_family(mono)
        .text_size(ui_rem(11.0));

    for (slice, is_active) in runs {
        let mut span = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .child(slice.to_string());
        if is_active {
            span = span.font_weight(FontWeight::SEMIBOLD).text_color(ct.accent);
        } else {
            span = span.text_color(ct.text_muted);
        }
        syntax_row = syntax_row.child(span);
    }

    // If the active parameter (e.g. a flag's value `<message>`) is not part of the base syntax
    // string, append a crisp accented parameter suffix so the cursor's active parameter is clear.
    if !matched_inline && let Some(param) = signature.active_param.as_ref() {
        syntax_row = syntax_row.child(render_inline_active_param_suffix(param, ct));
    }

    let mut right_group = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0));

    if loading {
        let loading_label = SharedString::new_static(IntellisenseKey::PopupLoading.resolve(locale));
        right_group = right_group.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(3.0))
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .child(render_icon(IconName::RefreshCw, 10.0, ct.text_muted))
                .when(popup_width_design >= 360.0, |d| d.child(loading_label)),
        );
    }

    if let Some(ctx_label) = signature
        .context_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && popup_width_design >= 270.0
    {
        let ctx_max_w = if popup_width_design >= 400.0 {
            142.0
        } else {
            96.0
        };
        right_group = right_group.child(
            div()
                .flex_shrink_0()
                .max_w(ui_rem(ctx_max_w))
                .truncate()
                .font_family(mono)
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .child(ctx_label.to_string()),
        );
    }

    div()
        .h(ui_rem(SIGNATURE_HEADER_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .bg(ct.control_bg)
        .border_b_1()
        .border_color(ct.border_divider)
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(syntax_row)
        .child(right_group)
        .into_any_element()
}

fn render_inline_active_param_suffix(
    param: &ActiveParamHint,
    ct: &pawsh_ui::ComponentTheme,
) -> AnyElement {
    let mut suffix = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .ml(ui_rem(6.0));

    suffix = suffix.child(div().text_color(ct.text_muted).child("·"));

    if let Some(flag_label) = param
        .flag_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        suffix = suffix.child(
            div()
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .child(flag_label.to_string()),
        );
    }

    suffix
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.accent)
                .whitespace_nowrap()
                .child(format_param_placeholder(&param.name)),
        )
        .into_any_element()
}

fn format_param_placeholder(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.starts_with('<') || trimmed.starts_with('[') {
        trimmed.to_string()
    } else {
        format!("<{trimmed}>")
    }
}

fn render_selected_docs_strip(item: &CompletionItemV2, theme: &ResolvedTheme) -> AnyElement {
    let ct = &theme.components;
    let mono = monospace_font_family();
    let heading = format_selected_item_header(item);

    let mut header_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .font_family(mono)
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(heading),
        );

    if let Some(source) = item
        .source_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        header_row = header_row.child(
            div()
                .flex_shrink_0()
                .max_w(ui_rem(92.0))
                .truncate()
                .font_family(mono)
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .child(source.to_string()),
        );
    }

    let mut strip = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .py(ui_rem(5.0))
        .bg(ct.control_bg)
        .border_t_1()
        .border_color(ct.border_divider)
        .flex()
        .flex_col()
        .gap(ui_rem(2.0))
        .overflow_hidden()
        .child(header_row);

    if !item.description.is_empty() {
        strip = strip.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(ui_rem(11.0))
                .line_height(ui_rem(14.5))
                .text_color(ct.text_muted)
                .child(item.description.clone()),
        );
    }

    strip.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal footer renderer takes selection counts, layout width, key hint mode, locale, and theme tokens"
)]
fn render_footer_strip_v2(
    selected_idx: usize,
    total_items: usize,
    show_loading: bool,
    popup_width_design: f32,
    enter_accepts: bool,
    locale: Locale,
    theme: &ResolvedTheme,
) -> AnyElement {
    let ct = &theme.components;
    let accept_hint = IntellisenseKey::PopupHintAccept.resolve(locale);
    let prev_hint = IntellisenseKey::PopupHintPrev.resolve(locale);
    let dismiss_hint = IntellisenseKey::PopupHintDismiss.resolve(locale);
    let nav_hint = IntellisenseKey::PopupHintNavigate.resolve(locale);
    let counter = format!("{}/{}", selected_idx + 1, total_items);

    let mut hints_row = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0));

    hints_row = hints_row.child(div().flex_shrink_0().whitespace_nowrap().child(
        if enter_accepts {
            format!("Tab/↵ {accept_hint}")
        } else {
            format!("Tab {accept_hint}")
        },
    ));

    if popup_width_design >= 250.0 {
        hints_row = hints_row.child(div().flex_shrink_0().child("·")).child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("⇧Tab {prev_hint}")),
        );
    }

    if popup_width_design >= 325.0 {
        hints_row = hints_row.child(div().flex_shrink_0().child("·")).child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("Esc {dismiss_hint}")),
        );
    }

    if popup_width_design >= 410.0 {
        hints_row = hints_row.child(div().flex_shrink_0().child("·")).child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("↑↓ {nav_hint}")),
        );
    }

    let mut right_meta = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0));

    if show_loading {
        right_meta = right_meta.child(render_icon(IconName::RefreshCw, 10.0, theme.text_muted));
    }

    right_meta = right_meta.child(
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(ui_rem(10.0))
            .text_color(theme.text_muted)
            .child(counter),
    );

    div()
        .h(ui_rem(FOOTER_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(8.0))
        .bg(ct.control_bg)
        .border_t_1()
        .border_color(ct.border_divider)
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .text_size(ui_rem(10.5))
        .text_color(theme.text_muted)
        .child(hints_row)
        .child(right_meta)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal row renderer takes row index, item, layout bounds, locale, theme, motion, and click handler"
)]
fn render_completion_row_v2(
    idx: usize,
    item: &CompletionItemV2,
    is_selected: bool,
    show_descriptions: bool,
    desc_max_w: f32,
    detail_max_w: f32,
    locale: Locale,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_click: PopupClickCallback,
) -> AnyElement {
    let ct = theme.components;
    let visual = completion_kind_visual(item.kind);
    let kind_color = match visual.tone {
        Tone::Accent => ct.accent,
        Tone::Success => ct.success,
        Tone::Warning => ct.warning,
        Tone::Danger => ct.danger,
        Tone::Neutral => ct.text_muted,
    };
    let kind_label = visual.badge_key.resolve(locale);
    let mono = monospace_font_family();

    let mut label_el = div()
        .flex_1()
        .min_w(ui_rem(84.0))
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
        .text_size(ui_rem(12.0));

    let runs = split_highlight_runs(&item.label, &item.match_indices);
    for (slice, matched) in runs {
        let mut span = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .child(slice.to_string());
        if matched {
            span = span.font_weight(FontWeight::SEMIBOLD).text_color(ct.accent);
        } else {
            span = span.text_color(ct.text);
        }
        label_el = label_el.child(span);
    }

    let mut left_group = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .w(ui_rem(16.0))
                .flex()
                .items_center()
                .justify_center()
                .child(render_icon(visual.icon, 13.0, kind_color)),
        )
        .child(label_el);

    let detail_text = item
        .detail
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(kind_label);
    if !detail_text.is_empty() {
        left_group = left_group.child(
            div()
                .flex_shrink_0()
                .max_w(ui_rem(detail_max_w))
                .truncate()
                .font_family(mono)
                .text_size(ui_rem(10.0))
                .text_color(ct.text_muted)
                .child(detail_text.to_string()),
        );
    }

    let description =
        (show_descriptions && !item.description.is_empty()).then(|| item.description.clone());
    let allow_detent = !motion.effective_reduced_motion();
    let row_bg = if is_selected {
        ct.accent_subtle
    } else {
        transparent_black()
    };
    let hover_bg = if is_selected {
        ct.accent_subtle_hover()
    } else {
        ct.control_hover
    };
    let active_bg = if is_selected {
        ct.accent_subtle_pressed()
    } else {
        ct.control_active
    };

    with_hover_motion(
        ("intellisense-item-hover-v2", idx),
        true,
        motion,
        move |hover_t| {
            let click_cb = Rc::clone(&on_click);
            let mut row = div()
                .id(("intellisense-item-v2", idx))
                .h(ui_rem(ROW_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .px(ui_rem(6.0))
                .rounded(ui_rem(ct.radius_sm))
                .overflow_hidden()
                .bg(lerp_hsla(row_bg, hover_bg, hover_t))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click_cb(idx, window, cx);
                })
                .child(left_group);

            if let Some(desc) = description {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .max_w(ui_rem(desc_max_w))
                        .text_size(ui_rem(10.5))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(desc),
                );
            }

            row
        },
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};
    use std::collections::HashSet;

    #[test]
    fn anchor_places_below_cursor_and_flips_above_near_bottom_edge() {
        let pane = Bounds::new(point(px(100.0), px(50.0)), size(px(800.0), px(500.0)));

        // Near top-left -> anchors directly below cursor
        let cursor_top = Bounds::new(point(px(140.0), px(90.0)), size(px(9.0), px(18.0)));
        let a = compute_popup_anchor(pane, cursor_top, 18.0, 6);
        assert!(!a.flipped_above);
        assert!((a.left - 40.0).abs() < 0.01);
        assert!((a.top - (40.0 + 18.0 + CURSOR_GAP)).abs() < 0.01);

        // Near bottom-right -> flips cleanly above cursor AND clamps horizontally inside pane
        let cursor_bottom = Bounds::new(point(px(820.0), px(500.0)), size(px(9.0), px(18.0)));
        let b = compute_popup_anchor(pane, cursor_bottom, 18.0, 6);
        assert!(b.flipped_above);
        assert!(b.top < 450.0);
        assert!(b.left + b.width <= 800.0 - EDGE_MARGIN + 0.01);
    }

    #[test]
    fn anchor_clamps_width_and_height_inside_narrow_and_short_panes() {
        // Narrow & short split pane with 16 items must clamp width to pane_w - 16 and cap height
        let small_pane = Bounds::new(point(px(50.0), px(20.0)), size(px(260.0), px(210.0)));
        let cursor = Bounds::new(point(px(280.0), px(180.0)), size(px(8.0), px(18.0)));
        let a = compute_popup_anchor(small_pane, cursor, 18.0, 16);
        assert!(
            (a.width - 244.0).abs() < 0.01,
            "expected clamped width 244, got {}",
            a.width
        );
        assert!(a.left >= EDGE_MARGIN - 0.01);
        assert!(a.left + a.width <= 260.0 - EDGE_MARGIN + 0.01);
        assert!(a.top >= EDGE_MARGIN - 0.01);
        assert!(
            a.top + a.estimated_height <= 210.0 - EDGE_MARGIN + 0.01,
            "popup overflows short pane: top={} h={}",
            a.top,
            a.estimated_height
        );
    }

    #[test]
    fn v2_anchor_scales_adaptively_up_to_480px_and_strictly_clamps_narrow_panes() {
        let wide_pane = Bounds::new(point(px(0.0), px(0.0)), size(px(1200.0), px(700.0)));
        let cursor = Bounds::new(point(px(40.0), px(60.0)), size(px(9.0), px(18.0)));

        // Compact result stays near min width rather than wasting screen space
        let compact = CompletionResult {
            items: vec![CompletionItemV2::new(
                "src/",
                "src/",
                CompletionKindV2::Directory,
            )],
            signature: None,
            loading: false,
        };
        let a_compact = compute_popup_anchor_v2(wide_pane, cursor, 18.0, &compact, 0, true, true);
        assert!(a_compact.width >= POPUP_MIN_WIDTH - 0.01);
        assert!(
            a_compact.width < 340.0,
            "expected compact width, got {}",
            a_compact.width
        );

        // Rich result with signature + long description expands cleanly up to POPUP_MAX_WIDTH (480)
        let rich = CompletionResult {
            items: vec![
                CompletionItemV2::new("--message", "--message", CompletionKindV2::Flag)
                    .with_detail("<message>")
                    .with_flag_aliases("-m, --message")
                    .with_source_tag("Spec")
                    .with_description(
                        "Use the given message as the commit message without launching an editor",
                    ),
            ],
            signature: Some(CommandSignature {
                command_path: "git commit".to_string(),
                syntax: "git commit [flags] [-- <pathspec>...]".to_string(),
                active_param: Some(ActiveParamHint {
                    name: "<message>".to_string(),
                    description: "Commit message".to_string(),
                    required: true,
                    flag_label: Some("-m, --message".to_string()),
                }),
                context_label: Some("~/GitHub/Pawsh • Arch".to_string()),
            }),
            loading: false,
        };
        let a_rich = compute_popup_anchor_v2(wide_pane, cursor, 18.0, &rich, 0, true, true);
        assert!(
            a_rich.width > 396.0 && a_rich.width <= POPUP_MAX_WIDTH + 0.01,
            "expected expanded width in (396, 480], got {}",
            a_rich.width
        );

        // Narrow split pane (300px) strictly clamps to pane_w - 16 = 284px
        let narrow_pane = Bounds::new(point(px(10.0), px(10.0)), size(px(300.0), px(400.0)));
        let narrow_cursor = Bounds::new(point(px(270.0), px(40.0)), size(px(9.0), px(18.0)));
        let a_narrow =
            compute_popup_anchor_v2(narrow_pane, narrow_cursor, 18.0, &rich, 0, true, true);
        assert!(
            (a_narrow.width - 284.0).abs() < 0.01,
            "expected width 284, got {}",
            a_narrow.width
        );
        assert!(a_narrow.left >= EDGE_MARGIN - 0.01);
        assert!(a_narrow.left + a_narrow.width <= 300.0 - EDGE_MARGIN + 0.01);

        // Ultra-narrow pane (210px) hits 200px floor without overflowing pane_w
        let ultra_narrow = Bounds::new(point(px(0.0), px(0.0)), size(px(210.0), px(220.0)));
        let ultra_cursor = Bounds::new(point(px(190.0), px(180.0)), size(px(8.0), px(18.0)));
        let a_ultra =
            compute_popup_anchor_v2(ultra_narrow, ultra_cursor, 18.0, &rich, 0, true, true);
        assert!((a_ultra.width - POPUP_HARD_MIN_WIDTH).abs() < 0.01);
        assert!(a_ultra.left >= 0.0);
        assert!(a_ultra.left + a_ultra.width <= 210.0 + 0.01);
        assert!(a_ultra.top >= EDGE_MARGIN - 0.01);
        assert!(a_ultra.top + a_ultra.estimated_height <= 220.0 - EDGE_MARGIN + 0.01);
    }

    #[test]
    fn signature_only_pill_geometry_fits_compactly_and_flips_above_near_bottom() {
        let sig = CommandSignature {
            command_path: "git commit".to_string(),
            syntax: "git commit [flags]".to_string(),
            active_param: Some(ActiveParamHint {
                name: "<message>".to_string(),
                description: "Commit message".to_string(),
                required: true,
                flag_label: Some("-m, --message".to_string()),
            }),
            context_label: Some("~/GitHub/Pawsh".to_string()),
        };
        let result = CompletionResult {
            items: Vec::new(),
            signature: Some(sig),
            loading: false,
        };
        assert!(result.is_signature_only());

        let pane = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(400.0)));
        let top_cursor = Bounds::new(point(px(60.0), px(50.0)), size(px(9.0), px(18.0)));
        let a = compute_popup_anchor_v2(pane, top_cursor, 18.0, &result, 0, true, true);
        assert!(!a.flipped_above);
        assert!(a.estimated_height <= PILL_HEIGHT + BORDER_Y + 0.01);
        assert!(a.width >= PILL_MIN_WIDTH && a.width <= POPUP_MAX_WIDTH);
        assert!((a.left - 60.0).abs() < 0.01);

        // Near bottom-right edge -> flips above cursor and clamps inside pane_bounds
        let bottom_cursor = Bounds::new(point(px(760.0), px(375.0)), size(px(9.0), px(18.0)));
        let b = compute_popup_anchor_v2(pane, bottom_cursor, 18.0, &result, 0, true, true);
        assert!(b.flipped_above);
        assert!(b.top + b.estimated_height <= 375.0 - CURSOR_GAP + 0.01);
        assert!(b.left + b.width <= 800.0 - EDGE_MARGIN + 0.01);

        // Narrow pane clamps pill width cleanly
        let narrow = Bounds::new(point(px(0.0), px(0.0)), size(px(230.0), px(180.0)));
        let c = compute_popup_anchor_v2(
            narrow,
            Bounds::new(point(px(150.0), px(40.0)), size(px(9.0), px(18.0))),
            18.0,
            &result,
            0,
            true,
            true,
        );
        assert!(c.width <= 230.0 - EDGE_MARGIN * 2.0 + 0.01);
        assert!(c.left >= EDGE_MARGIN - 0.01);
        assert!(c.left + c.width <= 230.0 - EDGE_MARGIN + 0.01);
    }

    #[test]
    fn all_12_completion_kinds_have_unique_valid_icons_and_file_is_not_folder() {
        let all_kinds = [
            CompletionKindV2::Command,
            CompletionKindV2::Builtin,
            CompletionKindV2::Subcommand,
            CompletionKindV2::Flag,
            CompletionKindV2::ArgValue,
            CompletionKindV2::Directory,
            CompletionKindV2::File,
            CompletionKindV2::GitRef,
            CompletionKindV2::Target,
            CompletionKindV2::Host,
            CompletionKindV2::EnvVar,
            CompletionKindV2::History,
        ];

        let mut seen_icons = HashSet::new();
        let mut seen_keys = HashSet::new();
        for kind in all_kinds {
            let vis = completion_kind_visual(kind);
            assert!(
                IconName::ALL.contains(&vis.icon),
                "icon {:?} for {kind:?} missing from IconName::ALL",
                vis.icon
            );
            assert!(
                seen_icons.insert(vis.icon),
                "duplicate icon {:?} across CompletionKind variants",
                vis.icon
            );
            assert!(
                seen_keys.insert(vis.badge_key),
                "duplicate i18n badge key {:?} across CompletionKind variants",
                vis.badge_key
            );
        }

        let dir_vis = completion_kind_visual(CompletionKindV2::Directory);
        let file_vis = completion_kind_visual(CompletionKindV2::File);
        assert_eq!(dir_vis.icon, IconName::Folder);
        assert_ne!(
            file_vis.icon,
            IconName::Folder,
            "regular files MUST NOT reuse IconName::Folder"
        );
    }

    #[test]
    fn split_signature_highlight_and_docs_header_format_accurately() {
        let (runs, matched) = split_signature_highlight(
            "git checkout [flags] <branch> [-- <path>...]",
            Some("<branch>"),
        );
        assert!(matched);
        assert_eq!(
            runs,
            vec![
                ("git checkout [flags] ", false),
                ("<branch>", true),
                (" [-- <path>...]", false),
            ]
        );

        let (runs_var, matched_var) =
            split_signature_highlight("git add [flags] <path>...", Some("path"));
        assert!(matched_var);
        assert_eq!(
            runs_var,
            vec![("git add [flags] ", false), ("<path>...", true)]
        );

        let (runs_miss, matched_miss) =
            split_signature_highlight("git commit [flags]", Some("<message>"));
        assert!(!matched_miss);
        assert_eq!(runs_miss, vec![("git commit [flags]", false)]);

        let flag_item = CompletionItemV2::new("-m", "-m", CompletionKindV2::Flag)
            .with_flag_aliases("-m, --message")
            .with_detail("<message>");
        assert_eq!(
            format_selected_item_header(&flag_item),
            "-m, --message <message>"
        );

        let branch_item =
            CompletionItemV2::new("main", "main", CompletionKindV2::GitRef).with_detail("HEAD");
        assert_eq!(format_selected_item_header(&branch_item), "main HEAD");
    }

    #[test]
    fn split_highlight_runs_groups_contiguous_indices_utf8_safely() {
        let runs = split_highlight_runs("checkout", &[0, 1, 5, 6]);
        assert_eq!(
            runs,
            vec![("ch", true), ("eck", false), ("ou", true), ("t", false)]
        );
        assert_eq!(split_highlight_runs("git", &[]), vec![("git", false)]);
        assert_eq!(
            split_highlight_runs("中文路径", &[0, 2]),
            vec![("中", true), ("文", false), ("路", true), ("径", false)]
        );
    }

    #[test]
    fn popup_edge_and_motion_degradation_match_anchor_and_low_end_policy() {
        assert_eq!(popup_popover_edge(false), PopoverEdge::Top);
        assert_eq!(popup_popover_edge(true), PopoverEdge::Bottom);
        assert_eq!(
            popup_popover_edge(false).enter_offset(POPUP_ENTER_TRAVEL_PX),
            (0.0, -6.0)
        );
        assert_eq!(
            popup_popover_edge(true).enter_offset(POPUP_ENTER_TRAVEL_PX),
            (0.0, 6.0)
        );

        assert!(popup_should_animate(&MotionPolicy::ultra(), false));
        assert!(popup_should_animate(&MotionPolicy::balanced(), false));
        assert!(!popup_should_animate(&MotionPolicy::ultra(), true));
        assert!(!popup_should_animate(&MotionPolicy::low_end(), false));
        assert!(!popup_should_animate(&MotionPolicy::minimal(), false));
        assert!(!popup_should_animate(&MotionPolicy::instant(), false));
    }

    #[test]
    fn v2_anchor_scales_rows_max_list_height_and_flip_cleanly_at_high_ui_scale() {
        let pane = Bounds::new(point(px(0.0), px(0.0)), size(px(1200.0), px(700.0)));
        let six_items = CompletionResult {
            items: (0..6)
                .map(|i| {
                    CompletionItemV2::new(
                        format!("cmd-{i}"),
                        format!("cmd-{i}"),
                        CompletionKindV2::Command,
                    )
                })
                .collect(),
            signature: None,
            loading: false,
        };

        // At cursor y = 420 inside a 700px pane:
        // - 1.0x popup height is ~195px -> fits cleanly below cursor (`420 + 18 + 4 + 195 = 637 <= 692`).
        // - 2.0x popup height is ~388px -> MUST flip above cursor rather than clipping off bottom!
        let cursor_mid = Bounds::new(point(px(40.0), px(420.0)), size(px(9.0), px(18.0)));
        let a_100 = compute_popup_anchor_v2_scaled(
            pane,
            cursor_mid,
            18.0,
            &six_items,
            0,
            false,
            false,
            UiScale::default(),
        );
        let a_150 = compute_popup_anchor_v2_scaled(
            pane,
            cursor_mid,
            18.0,
            &six_items,
            0,
            false,
            false,
            UiScale::new(1.5),
        );
        let a_200 = compute_popup_anchor_v2_scaled(
            pane,
            cursor_mid,
            18.0,
            &six_items,
            0,
            false,
            false,
            UiScale::new(2.0),
        );

        assert!(!a_100.flipped_above);
        assert!(a_200.flipped_above);
        assert!(a_200.top + a_200.estimated_height <= 420.0 - CURSOR_GAP + 0.01);
        assert!(a_200.top >= EDGE_MARGIN - 0.01);

        // Verify exact scaled height progression: 6 rows + gaps + list padding + footer + 2px border.
        let expected_h_150 =
            (6.0 * ROW_HEIGHT + 5.0 * ROW_GAP + LIST_PAD_Y + FOOTER_HEIGHT) * 1.5 + BORDER_Y;
        let expected_h_200 =
            (6.0 * ROW_HEIGHT + 5.0 * ROW_GAP + LIST_PAD_Y + FOOTER_HEIGHT) * 2.0 + BORDER_Y;
        assert!((a_150.estimated_height - expected_h_150).abs() < 0.01);
        assert!((a_200.estimated_height - expected_h_200).abs() < 0.01);
        assert!(a_200.width > a_150.width && a_150.width > a_100.width);

        // Standalone signature pill also scales height cleanly at 2.0x without overflow.
        let sig_only = CompletionResult {
            items: Vec::new(),
            signature: Some(CommandSignature {
                command_path: "git commit".to_string(),
                syntax: "git commit [flags]".to_string(),
                active_param: None,
                context_label: None,
            }),
            loading: false,
        };
        let pill_200 = compute_popup_anchor_v2_scaled(
            pane,
            Bounds::new(point(px(60.0), px(50.0)), size(px(9.0), px(18.0))),
            18.0,
            &sig_only,
            0,
            true,
            true,
            UiScale::new(2.0),
        );
        assert!((pill_200.estimated_height - (PILL_HEIGHT * 2.0 + BORDER_Y)).abs() < 0.01);
    }

    #[gpui_kit::test]
    fn completion_popup_v2_hugs_small_and_clamps_large_lists_cleanly(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, Render, Window};

        struct PopupLayoutHarness {
            item_count: usize,
            scroll_handle: VirtualScrollHandle,
        }

        impl Render for PopupLayoutHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ResolvedTheme::core_default();
                let motion = MotionPolicy::instant();
                let items: Vec<CompletionItemV2> = (0..self.item_count)
                    .map(|i| {
                        let mut item = CompletionItemV2::new(
                            format!("subcommand-{i}"),
                            format!("subcommand-{i}"),
                            CompletionKindV2::Subcommand,
                        );
                        item.detail = Some(format!("detail-{i}"));
                        item.description = format!("Description for item {i}");
                        item
                    })
                    .collect();
                let result = CompletionResult {
                    items,
                    signature: None,
                    loading: false,
                };
                let pane = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
                let cursor = Bounds::new(point(px(40.0), px(40.0)), size(px(9.0), px(18.0)));
                let anchor = compute_popup_anchor_v2_scaled(
                    pane,
                    cursor,
                    18.0,
                    &result,
                    0,
                    true,
                    true,
                    UiScale::default(),
                );
                let on_click: PopupClickCallback = Rc::new(|_, _, _| {});
                let options = PopupRenderOptions {
                    pane_id: 1,
                    reduce_motion: true,
                    ..PopupRenderOptions::default()
                };
                div()
                    .size_full()
                    .relative()
                    .child(render_completion_popup_v2(
                        &result,
                        anchor,
                        options,
                        &self.scroll_handle,
                        &theme,
                        &motion,
                        &on_click,
                    ))
            }
        }

        let scroll_handle = VirtualScrollHandle::new();
        let win = cx.open_window(size(px(800.0), px(600.0)), {
            let h = scroll_handle.clone();
            move |_, _| PopupLayoutHarness {
                item_count: 30,
                scroll_handle: h,
            }
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let b_30 = scroll_handle.bounds();
        assert!(
            f32::from(b_30.size.height) <= MAX_LIST_HEIGHT + 2.0
                && f32::from(b_30.size.height) >= MAX_LIST_HEIGHT - 2.0,
            "30-item IntelliSense list must clamp to MAX_LIST_HEIGHT ({MAX_LIST_HEIGHT}), got {}",
            f32::from(b_30.size.height)
        );
        assert!(
            f32::from(scroll_handle.max_offset().y) > 400.0,
            "30-item IntelliSense list must remain scrollable, max_offset={:?}",
            scroll_handle.max_offset()
        );

        let _ = win.update(cx, |h, _, cx| {
            h.item_count = 2;
            cx.notify();
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let b_2 = scroll_handle.bounds();
        let expected_2 = 2.0 * ROW_HEIGHT + ROW_GAP + LIST_PAD_Y;
        assert!(
            (f32::from(b_2.size.height) - expected_2).abs() <= 2.0,
            "2-item IntelliSense list must hug tightly (~{expected_2}px), got {}",
            f32::from(b_2.size.height)
        );
    }
}
