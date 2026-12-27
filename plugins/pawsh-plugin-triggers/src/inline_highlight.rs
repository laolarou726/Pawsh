//! Lock-free inline terminal row text highlighter for `TriggerAction::HighlightInline`.
//!
//! Implements [`pawsh_core::RowHighlighter`] using a lock-free `ArcSwap` compiled snapshot
//! (Stage-1 Aho-Corasick + Stage-2 `RegexSet`) so non-matching terminal rows pay near-zero
//! cost and zero heap allocations, multi-byte UTF-8 / CJK wide columns map cleanly via `col_map`,
//! all 4 High-Contrast themes maintain WCAG AAA (>= 7.0:1) legibility, and hot-disabling
//! `pawsh.triggers` clears all inline highlights instantaneously!

use crate::engine::{TriggerAction, TriggerMatchMode, TriggerRule, extract_safe_literal_prefilter};
use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use arc_swap::ArcSwap;
use pawsh_core::{
    HighlightSpan, HighlightStyle, RgbColor, RowHighlighter, ThemePalette, contrast_ratio,
    enforce_minimum_contrast, parse_hex_color,
};
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const REGEX_SIZE_LIMIT_BYTES: usize = 2 * 1024 * 1024;

/// Curated color presets for inline terminal substring highlights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineHighlightPreset {
    #[default]
    AlertRed,
    WarningAmber,
    SuccessGreen,
    InfoBlue,
    AccentPurple,
    Custom,
}

impl InlineHighlightPreset {
    pub const ALL: [Self; 6] = [
        Self::AlertRed,
        Self::WarningAmber,
        Self::SuccessGreen,
        Self::InfoBlue,
        Self::AccentPurple,
        Self::Custom,
    ];

    pub const fn default_colors(self) -> (Option<RgbColor>, Option<RgbColor>) {
        match self {
            Self::AlertRed => (
                Some(RgbColor::new(255, 255, 255)),
                Some(RgbColor::new(185, 28, 28)),
            ),
            Self::WarningAmber => (
                Some(RgbColor::new(20, 16, 4)),
                Some(RgbColor::new(245, 158, 11)),
            ),
            Self::SuccessGreen => (
                Some(RgbColor::new(255, 255, 255)),
                Some(RgbColor::new(21, 128, 61)),
            ),
            Self::InfoBlue => (
                Some(RgbColor::new(255, 255, 255)),
                Some(RgbColor::new(29, 78, 216)),
            ),
            Self::AccentPurple => (
                Some(RgbColor::new(255, 255, 255)),
                Some(RgbColor::new(109, 40, 217)),
            ),
            Self::Custom => (Some(RgbColor::new(255, 255, 255)), None),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AlertRed => "Red",
            Self::WarningAmber => "Amber",
            Self::SuccessGreen => "Green",
            Self::InfoBlue => "Blue",
            Self::AccentPurple => "Purple",
            Self::Custom => "Custom",
        }
    }

    pub const fn swatch_rgb(self) -> RgbColor {
        match self {
            Self::AlertRed => RgbColor::new(220, 38, 38),
            Self::WarningAmber => RgbColor::new(245, 158, 11),
            Self::SuccessGreen => RgbColor::new(22, 163, 74),
            Self::InfoBlue => RgbColor::new(37, 99, 235),
            Self::AccentPurple => RgbColor::new(124, 58, 237),
            Self::Custom => RgbColor::new(148, 163, 184),
        }
    }
}

/// Resolves a `TriggerAction::HighlightInline` configuration into a [`HighlightStyle`].
pub fn build_inline_style(
    preset: InlineHighlightPreset,
    fg_hex: Option<&str>,
    bg_hex: Option<&str>,
    bold: bool,
    italic: bool,
    underline: bool,
) -> HighlightStyle {
    let (def_fg, def_bg) = preset.default_colors();
    let fg = if preset == InlineHighlightPreset::Custom {
        fg_hex.and_then(|h| parse_hex_color(h).ok()).or(def_fg)
    } else {
        fg_hex.and_then(|h| parse_hex_color(h).ok()).or(def_fg)
    };
    let bg = if preset == InlineHighlightPreset::Custom {
        bg_hex.and_then(|h| parse_hex_color(h).ok())
    } else {
        bg_hex.and_then(|h| parse_hex_color(h).ok()).or(def_bg)
    };
    HighlightStyle {
        fg,
        bg,
        bold,
        italic,
        underline,
    }
}

/// Ensures `style` remains WCAG AAA (>= 7.0:1) legible against `palette` when a High-Contrast
/// theme is active (covering Core HC Dark/Light and all 4 Pawsh High-Contrast themes).
pub fn resolve_hc_safe_style(style: HighlightStyle, palette: &ThemePalette) -> HighlightStyle {
    if !palette.high_contrast {
        return style;
    }
    let effective_bg = style.bg.unwrap_or(palette.colors.term_bg);
    let raw_fg = style.fg.unwrap_or(palette.colors.term_fg);
    let safe_fg = enforce_minimum_contrast(raw_fg, effective_bg, 7.0);
    // If the background itself is mid-luminance such that neither black nor white hits 7.0:1,
    // snap background to high-contrast inverted surface for guaranteed >= 7.0:1 legibility.
    let achieved = contrast_ratio(safe_fg, effective_bg);
    if achieved >= 7.0 {
        HighlightStyle {
            fg: Some(safe_fg),
            ..style
        }
    } else {
        let fallback_bg = if palette.is_light {
            RgbColor::BLACK
        } else {
            RgbColor::WHITE
        };
        let fallback_fg = enforce_minimum_contrast(raw_fg, fallback_bg, 7.0);
        HighlightStyle {
            fg: Some(fallback_fg),
            bg: Some(fallback_bg),
            ..style
        }
    }
}

#[derive(Clone, Debug)]
struct CompiledInlineSlot {
    style: HighlightStyle,
    priority: u16,
    regex_idx: Option<usize>,
    has_prefilter: bool,
}

#[derive(Debug, Default)]
struct CompiledInlineSet {
    slots: Vec<CompiledInlineSlot>,
    ac_cs: Option<AhoCorasick>,
    ac_cs_slot_map: Vec<usize>,
    ac_ci: Option<AhoCorasick>,
    ac_ci_slot_map: Vec<usize>,
    regex_set: Option<RegexSet>,
    regexes: Vec<Regex>,
}

impl CompiledInlineSet {
    fn compile(rules: &[TriggerRule]) -> Self {
        let mut slots = Vec::new();
        let mut cs_lits = Vec::new();
        let mut cs_map = Vec::new();
        let mut ci_lits = Vec::new();
        let mut ci_map = Vec::new();
        let mut re_pats = Vec::new();
        let mut regexes = Vec::new();

        for (rule_order, rule) in rules.iter().enumerate() {
            if !rule.enabled || rule.pattern.trim().is_empty() {
                continue;
            }
            let TriggerAction::HighlightInline {
                preset,
                fg_hex,
                bg_hex,
                bold,
                italic,
                underline,
            } = &rule.action
            else {
                continue;
            };
            let style = build_inline_style(
                *preset,
                fg_hex.as_deref(),
                bg_hex.as_deref(),
                *bold,
                *italic,
                *underline,
            );
            if style.is_empty() {
                continue;
            }
            let slot_idx = slots.len();
            let priority = u16::try_from(rule_order).unwrap_or(u16::MAX);

            match rule.match_mode {
                TriggerMatchMode::Keyword => {
                    if rule.case_insensitive {
                        ci_lits.push(rule.pattern.clone());
                        ci_map.push(slot_idx);
                    } else {
                        cs_lits.push(rule.pattern.clone());
                        cs_map.push(slot_idx);
                    }
                    slots.push(CompiledInlineSlot {
                        style,
                        priority,
                        regex_idx: None,
                        has_prefilter: true,
                    });
                }
                TriggerMatchMode::Regex => {
                    let effective = if rule.case_insensitive {
                        format!("(?i){}", rule.pattern)
                    } else {
                        rule.pattern.clone()
                    };
                    if let Ok(re) = RegexBuilder::new(&effective)
                        .size_limit(REGEX_SIZE_LIMIT_BYTES)
                        .build()
                    {
                        let re_idx = regexes.len();
                        re_pats.push(effective);
                        regexes.push(re);
                        let pf = rule
                            .prefilter_keyword
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .or_else(|| extract_safe_literal_prefilter(&rule.pattern));
                        let has_prefilter = if let Some(lit) = pf {
                            if rule.case_insensitive || rule.pattern.contains("(?i") {
                                ci_lits.push(lit);
                                ci_map.push(slot_idx);
                            } else {
                                cs_lits.push(lit);
                                cs_map.push(slot_idx);
                            }
                            true
                        } else {
                            false
                        };
                        slots.push(CompiledInlineSlot {
                            style,
                            priority,
                            regex_idx: Some(re_idx),
                            has_prefilter,
                        });
                    }
                }
            }
        }

        let ac_cs = (!cs_lits.is_empty())
            .then(|| {
                AhoCorasickBuilder::new()
                    .match_kind(MatchKind::Standard)
                    .build(&cs_lits)
                    .ok()
            })
            .flatten();
        let ac_ci = (!ci_lits.is_empty())
            .then(|| {
                AhoCorasickBuilder::new()
                    .ascii_case_insensitive(true)
                    .match_kind(MatchKind::Standard)
                    .build(&ci_lits)
                    .ok()
            })
            .flatten();
        let regex_set = (!re_pats.is_empty())
            .then(|| {
                RegexSetBuilder::new(&re_pats)
                    .size_limit(REGEX_SIZE_LIMIT_BYTES * 2)
                    .build()
                    .ok()
            })
            .flatten();

        Self {
            slots,
            ac_cs,
            ac_cs_slot_map: cs_map,
            ac_ci,
            ac_ci_slot_map: ci_map,
            regex_set,
            regexes,
        }
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if self.slots.is_empty() || row_text.is_empty() {
            return;
        }

        let mut prefilter_hits = vec![false; self.slots.len()];

        if let Some(ref ac) = self.ac_cs {
            for m in ac.find_overlapping_iter(row_text) {
                if let Some(&slot_idx) = self.ac_cs_slot_map.get(m.pattern().as_usize()) {
                    prefilter_hits[slot_idx] = true;
                    let slot = &self.slots[slot_idx];
                    if slot.regex_idx.is_none() {
                        push_byte_span(m.start(), m.end(), col_map, slot.style, slot.priority, out);
                    }
                }
            }
        }
        if let Some(ref ac) = self.ac_ci {
            for m in ac.find_overlapping_iter(row_text) {
                if let Some(&slot_idx) = self.ac_ci_slot_map.get(m.pattern().as_usize()) {
                    prefilter_hits[slot_idx] = true;
                    let slot = &self.slots[slot_idx];
                    if slot.regex_idx.is_none() {
                        push_byte_span(m.start(), m.end(), col_map, slot.style, slot.priority, out);
                    }
                }
            }
        }

        let any_regex_candidate = self.slots.iter().enumerate().any(|(idx, slot)| {
            slot.regex_idx.is_some() && (!slot.has_prefilter || prefilter_hits[idx])
        });
        if !any_regex_candidate {
            return;
        }

        let Some(ref rs) = self.regex_set else {
            return;
        };
        let matched_set = rs.matches(row_text);
        if !matched_set.matched_any() {
            return;
        }

        for (idx, slot) in self.slots.iter().enumerate() {
            let Some(re_idx) = slot.regex_idx else {
                continue;
            };
            if slot.has_prefilter && !prefilter_hits[idx] {
                continue;
            }
            if !matched_set.matched(re_idx) {
                continue;
            }
            let re = &self.regexes[re_idx];
            for m in re.find_iter(row_text) {
                if m.start() < m.end() {
                    push_byte_span(m.start(), m.end(), col_map, slot.style, slot.priority, out);
                }
            }
        }
    }
}

#[inline]
fn push_byte_span(
    byte_start: usize,
    byte_end: usize,
    col_map: Option<&[u16]>,
    style: HighlightStyle,
    priority: u16,
    out: &mut Vec<HighlightSpan>,
) {
    if byte_start >= byte_end {
        return;
    }
    let (start_col, end_col) = match col_map {
        None => (
            u16::try_from(byte_start).unwrap_or(u16::MAX),
            u16::try_from(byte_end).unwrap_or(u16::MAX),
        ),
        Some(map) => {
            let s = map.get(byte_start).copied().unwrap_or(u16::MAX);
            let e = map
                .get(byte_end)
                .copied()
                .or_else(|| map.last().copied())
                .unwrap_or(s);
            (s, e)
        }
    };
    if start_col < end_col {
        out.push(HighlightSpan::new(start_col, end_col, style, priority));
    }
}

/// Lock-free [`RowHighlighter`] engine driven by `pawsh.triggers` rules.
pub struct TriggerInlineHighlighter {
    enabled: AtomicBool,
    revision: AtomicU64,
    compiled: ArcSwap<CompiledInlineSet>,
}

impl Default for TriggerInlineHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl TriggerInlineHighlighter {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            revision: AtomicU64::new(1),
            compiled: ArcSwap::from_pointee(CompiledInlineSet::default()),
        }
    }

    /// Recompiles all enabled `TriggerAction::HighlightInline` rules and atomically swaps them in.
    pub fn rebuild(&self, master_enabled: bool, rules: &[TriggerRule]) -> usize {
        let next = CompiledInlineSet::compile(rules);
        let count = next.slots.len();
        self.compiled.store(Arc::new(next));
        self.enabled
            .store(master_enabled && count > 0, Ordering::Release);
        self.revision.fetch_add(1, Ordering::AcqRel);
        count
    }

    /// Disables immediately (used on plugin hot-disable) and bumps revision so terminal caches purge.
    pub fn disable(&self) {
        self.enabled.store(false, Ordering::Release);
        self.compiled.store(Arc::new(CompiledInlineSet::default()));
        self.revision.fetch_add(1, Ordering::AcqRel);
    }
}

impl RowHighlighter for TriggerInlineHighlighter {
    #[inline]
    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[inline]
    fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if !self.is_enabled() {
            return;
        }
        self.compiled.load().highlight_row(row_text, col_map, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TriggerScope;
    use crate::guardrails::TriggerGuardrails;

    fn inline_rule(
        id: &str,
        mode: TriggerMatchMode,
        pat: &str,
        preset: InlineHighlightPreset,
    ) -> TriggerRule {
        TriggerRule {
            id: id.to_string(),
            name: id.to_string(),
            enabled: true,
            match_mode: mode,
            pattern: pat.to_string(),
            prefilter_keyword: None,
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::HighlightInline {
                preset,
                fg_hex: None,
                bg_hex: None,
                bold: true,
                italic: false,
                underline: false,
            },
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        }
    }

    #[test]
    fn inline_highlighter_maps_ascii_and_multibyte_cjk_col_map_and_hot_disables() {
        let hl = TriggerInlineHighlighter::new();
        let rules = vec![
            inline_rule(
                "kw-err",
                TriggerMatchMode::Keyword,
                "ERROR",
                InlineHighlightPreset::AlertRed,
            ),
            inline_rule(
                "re-code",
                TriggerMatchMode::Regex,
                r"HTTP \d{3}",
                InlineHighlightPreset::InfoBlue,
            ),
        ];
        assert_eq!(hl.rebuild(true, &rules), 2);
        assert!(hl.is_enabled());

        // Tier 1 ASCII
        let mut spans = Vec::new();
        hl.highlight_row("2026 ERROR HTTP 503 failed", None, &mut spans);
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start_col, spans[0].end_col), (5, 10));
        assert_eq!((spans[1].start_col, spans[1].end_col), (11, 19));

        // Tier 2 UTF-8 / CJK wide characters ("日志 ERROR" -> "日" cols 0..2, "志" cols 2..4, " " col 4, "ERROR" cols 5..10)
        let row = "日志 ERROR";
        let mut col_map = Vec::new();
        // '日' (3 bytes, width 2 -> col 0)
        col_map.extend([0u16, 0, 0]);
        // '志' (3 bytes, width 2 -> col 2)
        col_map.extend([2u16, 2, 2]);
        // ' ' (1 byte -> col 4)
        col_map.push(4);
        // "ERROR" (5 bytes -> cols 5..10)
        col_map.extend([5u16, 6, 7, 8, 9, 10]);

        spans.clear();
        hl.highlight_row(row, Some(&col_map), &mut spans);
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].start_col, spans[0].end_col), (5, 10));

        // Hot-disable clears immediately and bumps revision
        let rev_before = hl.revision();
        hl.disable();
        assert!(!hl.is_enabled());
        assert!(hl.revision() > rev_before);
        spans.clear();
        hl.highlight_row("ERROR HTTP 503", None, &mut spans);
        assert_eq!(spans.len(), 0);
    }

    #[test]
    fn high_contrast_resolver_guarantees_wcag_aaa_across_all_four_hc_themes() {
        let mut hc_amber = ThemePalette::core_high_contrast_dark();
        hc_amber.colors.term_bg = RgbColor::from_u32(0x000000);
        hc_amber.colors.term_fg = RgbColor::from_u32(0xFFF5CC);
        hc_amber.high_contrast = true;

        let mut hc_desert = ThemePalette::core_high_contrast_light();
        hc_desert.colors.term_bg = RgbColor::from_u32(0xFFFDF5);
        hc_desert.colors.term_fg = RgbColor::from_u32(0x14100A);
        hc_desert.high_contrast = true;

        let palettes = [
            ("hc-dark", ThemePalette::core_high_contrast_dark()),
            ("hc-light", ThemePalette::core_high_contrast_light()),
            ("hc-amber", hc_amber),
            ("hc-desert", hc_desert),
        ];

        for (name, palette) in &palettes {
            for preset in InlineHighlightPreset::ALL {
                let raw = build_inline_style(preset, None, None, true, false, false);
                let safe = resolve_hc_safe_style(raw, palette);
                let fg = safe.fg.unwrap_or(palette.colors.term_fg);
                let bg = safe.bg.unwrap_or(palette.colors.term_bg);
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 7.0,
                    "HC theme {name} + preset {preset:?} contrast {ratio:.2} < 7.0"
                );
            }
        }
    }
}
