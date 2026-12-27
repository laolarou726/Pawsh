//! Ordered multi-font fallback chain resolution (Icon → English → CJK → Emoji),
//! monospace cell metric calculation, and cached `ResolvedFontBundle` with pre-populated
//! 4-style printable ASCII glyph atlases for zero-shaping Tier 1 terminal painting.

use gpui_kit::{
    Font, FontFallbacks, FontFeatures, FontId, FontStyle, FontWeight, GlyphId, Pixels, Point,
    SharedString, TextRun, Window, WindowTextSystem, px,
};
use parking_lot::RwLock;
use pawsh_core::TerminalSize;
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

static NEXT_FONT_GEN: AtomicU64 = AtomicU64::new(1);

/// Maximum distinct `(FontConfigKey, scale_factor_bits)` bundles cached process-wide so
/// opening new tabs, split panes, or windows reuses pre-shaped 4×95 ASCII glyph atlases.
const PROCESS_FONT_BUNDLE_CACHE_CAP: usize = 16;

/// Matches GPUI `text_system::UNDERLINE_DESCENT_OFFSET_FACTOR` for 0px Tier 1 / Tier 2 parity.
const UNDERLINE_DESCENT_OFFSET_FACTOR: f32 = 0.618;

/// Printable ASCII byte range (`' '` = `0x20` ..= `'~'` = `0x7E`, 95 glyphs).
pub const ASCII_ATLAS_START: u8 = 0x20;
pub const ASCII_ATLAS_END: u8 = 0x7E;
pub const ASCII_ATLAS_LEN: usize = (ASCII_ATLAS_END - ASCII_ATLAS_START + 1) as usize;

/// Byte stride between adjacent printable ASCII slots inside [`build_isolated_ascii_probe`].
/// Every printable ASCII character is followed by `' '` so no two punctuation codepoints
/// (such as `<`, `=`, `>`) are ever adjacent during atlas shaping.
const ASCII_PROBE_STRIDE: usize = 2;

/// Returns OpenType [`FontFeatures`] explicitly disabling contextual and standard ligatures
/// (`calt`, `liga`, `clig`, `dlig`, `hlig`) so standalone ASCII atlas shaping never substitutes
/// programming-font ligatures (e.g. `<=>` -> `⇒`).
pub fn no_ligature_font_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![
        ("calt".to_string(), 0),
        ("liga".to_string(), 0),
        ("clig".to_string(), 0),
        ("dlig".to_string(), 0),
        ("hlig".to_string(), 0),
    ]))
}

/// Parses a single OpenType feature token (e.g. `"calt"`, `"+ss01"`, `"-liga"`, `"zero=1"`,
/// `"dlig=0"`) into `(4-char tag, enabled_value)`.
#[must_use]
pub fn parse_opentype_feature_token(raw: &str) -> Option<(String, u32)> {
    let token = raw.trim();
    if token.is_empty() {
        return None;
    }
    let (tag_str, value) = if let Some(rest) = token.strip_prefix('-') {
        (rest.trim(), 0u32)
    } else if let Some(rest) = token.strip_prefix('+') {
        (rest.trim(), 1u32)
    } else if let Some((lhs, rhs)) = token.split_once('=') {
        let parsed = rhs.trim().parse::<u32>().ok()?;
        (lhs.trim(), parsed)
    } else {
        (token, 1u32)
    };
    if tag_str.len() != 4 || !tag_str.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
        return None;
    }
    Some((tag_str.to_string(), value))
}

/// Splits a comma/whitespace-separated OpenType feature list (e.g. `"calt, liga, ss01"`)
/// into deduplicated canonical tokens, filtering out malformed tags.
#[must_use]
pub fn parse_font_features_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for piece in raw.split([',', ';', ' ', '\t', '\n', '\r']) {
        let trimmed = piece.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((tag, val)) = parse_opentype_feature_token(trimmed) {
            let canonical = match val {
                0 => format!("-{tag}"),
                1 => tag,
                n => format!("{tag}={n}"),
            };
            if seen.insert(canonical.clone()) {
                out.push(canonical);
            }
        }
    }
    out
}

/// Probe string used to detect legacy monospace fonts (e.g. Menlo, Monaco) whose OpenType
/// `liga`/`clig` tables replace two ASCII columns (`fi`, `fl`, `ff`) with a single 1-cell glyph.
const LIGATURE_GRID_PROBE: &str = "fi fl ff";

/// Returns `true` when shaping `probe` collapsed multiple columns into fewer glyphs **and**
/// shrank the total advance width below the monospace cell grid (`(chars - 0.5) * cell_width`).
///
/// Spec-compliant programming-font ligatures (e.g. 2-cell `->` or JetBrains Mono spacer `calt`)
/// keep full advance width and return `false`.
#[must_use]
pub fn has_grid_compressing_ligature(
    glyph_count: usize,
    probe_char_count: usize,
    shaped_width: f32,
    cell_width: f32,
) -> bool {
    if probe_char_count == 0
        || !cell_width.is_finite()
        || cell_width <= 0.0
        || !shaped_width.is_finite()
        || shaped_width <= 0.0
    {
        return false;
    }
    glyph_count < probe_char_count && shaped_width < (probe_char_count as f32 - 0.5) * cell_width
}

/// Returns `true` when OpenType `tag` is explicitly enabled (non-zero value) in `features`.
#[must_use]
pub fn feature_tag_enabled(features: &FontFeatures, tag: &str) -> bool {
    features
        .tag_value_list()
        .iter()
        .any(|(t, v)| t == tag && *v != 0)
}

/// Returns a copy of `features` with OpenType `tag` explicitly forced to `0`.
#[must_use]
pub fn with_feature_disabled(features: &FontFeatures, tag: &str) -> FontFeatures {
    let mut entries: Vec<(String, u32)> = features.tag_value_list().to_vec();
    if let Some(existing) = entries.iter_mut().find(|(t, _)| t == tag) {
        existing.1 = 0;
    } else {
        entries.push((tag.to_string(), 0));
    }
    FontFeatures(Arc::new(entries))
}

/// Builds GPUI [`FontFeatures`] from `TerminalSettings.font_ligatures` and `font_features`.
///
/// - When `ligatures_enabled == false`, explicitly disables standard/contextual ligatures
///   (`calt=0`, `liga=0`, `clig=0`, `dlig=0`, `hlig=0`) while preserving any non-ligature
///   stylistic features requested in `raw_features`.
/// - When `ligatures_enabled == true`, enables `calt=1` and `liga=1` by default and applies
///   all valid OpenType feature tags in `raw_features` (allowing explicit overrides such as `-liga`).
#[must_use]
pub fn build_font_features(ligatures_enabled: bool, raw_features: &[String]) -> FontFeatures {
    const LIGATURE_TAGS: [&str; 5] = ["calt", "liga", "clig", "dlig", "hlig"];
    let mut entries: Vec<(String, u32)> = Vec::new();

    if ligatures_enabled {
        entries.push(("calt".to_string(), 1));
        entries.push(("liga".to_string(), 1));
    } else {
        for tag in LIGATURE_TAGS {
            entries.push((tag.to_string(), 0));
        }
    }

    for raw in raw_features {
        for piece in raw.split([',', ';', ' ', '\t']) {
            let Some((tag, val)) = parse_opentype_feature_token(piece) else {
                continue;
            };
            if !ligatures_enabled && LIGATURE_TAGS.contains(&tag.as_str()) {
                continue;
            }
            if let Some(existing) = entries.iter_mut().find(|(t, _)| *t == tag) {
                existing.1 = val;
            } else {
                entries.push((tag, val));
            }
        }
    }

    FontFeatures(Arc::new(entries))
}

/// Builds the space-separated printable ASCII (`0x20..=0x7E`) probe string where slot `i`
/// lives at byte index `i * 2` and every non-space glyph is isolated by `' '` on both sides.
pub fn build_isolated_ascii_probe() -> String {
    let mut probe = String::with_capacity(ASCII_ATLAS_LEN * ASCII_PROBE_STRIDE);
    for b in ASCII_ATLAS_START..=ASCII_ATLAS_END {
        probe.push(b as char);
        probe.push(' ');
    }
    probe
}

/// Maps a shaped glyph byte `index` inside [`build_isolated_ascii_probe`] back to its
/// `[0..ASCII_ATLAS_LEN)` atlas slot, returning `None` for inter-glyph separator spaces
/// (odd offsets) or out-of-range indices.
#[inline]
pub const fn isolated_ascii_probe_slot(byte_index: usize) -> Option<usize> {
    if !byte_index.is_multiple_of(ASCII_PROBE_STRIDE) {
        return None;
    }
    let slot = byte_index / ASCII_PROBE_STRIDE;
    if slot < ASCII_ATLAS_LEN {
        Some(slot)
    } else {
        None
    }
}

/// Populates printable ASCII atlas slots from `(byte_index, is_emoji, entry)` items emitted by
/// shaping [`build_isolated_ascii_probe`]. Separator spaces and emoji glyphs are skipped, and
/// each slot is written at most once so multi-glyph substitutions never overwrite a valid entry.
pub fn populate_ascii_atlas_slots<T>(
    glyphs: impl IntoIterator<Item = (usize, bool, T)>,
    slots: &mut [Option<T>; ASCII_ATLAS_LEN],
) -> usize {
    let mut filled = 0usize;
    for (byte_index, is_emoji, entry) in glyphs {
        if is_emoji {
            continue;
        }
        if let Some(slot) = isolated_ascii_probe_slot(byte_index)
            && slots[slot].is_none()
        {
            slots[slot] = Some(entry);
            filled += 1;
        }
    }
    filled
}

/// Safety net monospace, CJK, and emoji families appended after the user's ordered font chain.
pub const SAFETY_FALLBACK_FONTS: &[&str] = &[
    "JetBrains Mono",
    "SF Mono",
    "Menlo",
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "DejaVu Sans Mono",
    "PingFang SC",
    "Hiragino Sans GB",
    "Microsoft YaHei",
    "Sarasa Mono SC",
    "Source Han Sans SC",
    "WenQuanYi Micro Hei Mono",
    "WenQuanYi Micro Hei",
    "Noto Sans Mono CJK SC",
    "Noto Sans CJK SC",
    "Droid Sans Fallback",
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Noto Color Emoji",
    "Monospace",
];

/// GPUI's built-in UI fallback stack names (`gpui/src/text_system.rs`).
const GPUI_FALLBACK_SENTINELS: &[&str] = &[
    ".ZedMono",
    ".ZedSans",
    ".SystemUIFont",
    "Helvetica",
    "Segoe UI",
    "Ubuntu",
    "Adwaita Sans",
    "Cantarell",
    "Noto Sans",
    "DejaVu Sans",
    "Arial",
];

/// Cache key identifying a unique terminal font configuration.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontConfigKey {
    pub chain: Vec<String>,
    pub font_size_bits: u32,
    pub line_height_bits: u32,
    pub ligatures_enabled: bool,
    pub font_features: Vec<String>,
}

impl FontConfigKey {
    pub fn new(chain: Vec<String>, font_size: f32, line_height: f32) -> Self {
        Self::with_ligatures(chain, font_size, line_height, false, Vec::new())
    }

    pub fn with_ligatures(
        chain: Vec<String>,
        font_size: f32,
        line_height: f32,
        ligatures_enabled: bool,
        font_features: Vec<String>,
    ) -> Self {
        Self {
            chain,
            font_size_bits: font_size.to_bits(),
            line_height_bits: line_height.to_bits(),
            ligatures_enabled,
            font_features,
        }
    }
}

/// Resolved primary Latin monospace anchor + ordered fallback cascade list for GPUI shaping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFontPlan {
    pub primary_family: String,
    pub fallback_families: Vec<String>,
}

/// Pure, testable multi-font chain planner that filters uninstalled families, preserves exact
/// user priority order, and selects a Latin-`'m'`-capable anchor while keeping higher-priority
/// icon-only fonts at the front of `fallback_families`.
pub fn build_effective_font_plan<FInstalled, FHasLatinM>(
    user_chain: &[String],
    safety_fallbacks: &[&str],
    mut resolve_installed: FInstalled,
    mut has_latin_m: FHasLatinM,
) -> ResolvedFontPlan
where
    FInstalled: FnMut(&str) -> Option<String>,
    FHasLatinM: FnMut(&str) -> bool,
{
    let mut ordered_installed: Vec<String> = Vec::new();
    let mut seen_lower: HashSet<String> = HashSet::new();

    for candidate in user_chain
        .iter()
        .map(String::as_str)
        .chain(safety_fallbacks.iter().copied())
    {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(exact_name) = resolve_installed(trimmed) else {
            continue;
        };
        let key = exact_name.to_ascii_lowercase();
        if seen_lower.insert(key) {
            ordered_installed.push(exact_name);
        }
    }

    if ordered_installed.is_empty() {
        let fallback_primary = user_chain
            .iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("Menlo")
            .to_string();
        return ResolvedFontPlan {
            primary_family: fallback_primary,
            fallback_families: Vec::new(),
        };
    }

    let anchor_idx = ordered_installed
        .iter()
        .position(|name| has_latin_m(name))
        .unwrap_or(0);

    let primary_family = ordered_installed[anchor_idx].clone();
    let fallback_families = ordered_installed
        .into_iter()
        .enumerate()
        .filter_map(|(i, name)| (i != anchor_idx).then_some(name))
        .collect();

    ResolvedFontPlan {
        primary_family,
        fallback_families,
    }
}

/// Cached lowercase -> canonical system font name map (enumerated once per process).
fn cached_system_font_map(text_system: &WindowTextSystem) -> &'static FxHashMap<String, String> {
    static FONT_MAP: OnceLock<FxHashMap<String, String>> = OnceLock::new();
    FONT_MAP.get_or_init(|| {
        let mut map = FxHashMap::with_hasher(FxBuildHasher);
        for name in text_system.all_font_names() {
            map.entry(name.to_ascii_lowercase()).or_insert(name);
        }
        map
    })
}

/// Resolves an ordered user font chain against the live GPUI `WindowTextSystem`.
pub fn resolve_window_font_plan(
    user_chain: &[String],
    text_system: &WindowTextSystem,
) -> ResolvedFontPlan {
    let sys_map = cached_system_font_map(text_system);

    // On Linux, demote variable-only safety fallbacks behind static safety fallbacks so
    // `gpui_renderer_wgpu 0.3.0` never picks a Thin-weight VF CJK font when static CJK exists.
    // User-explicit entries in `user_chain` are NEVER reordered.
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let ordered_safety: Vec<&'static str> = {
        let var_only = pawsh_ui::linux_variable_only_families();
        let mut static_fb = Vec::with_capacity(SAFETY_FALLBACK_FONTS.len());
        let mut var_fb = Vec::new();
        for &name in SAFETY_FALLBACK_FONTS {
            if var_only.contains(&name.to_ascii_lowercase()) {
                var_fb.push(name);
            } else {
                static_fb.push(name);
            }
        }
        static_fb.extend(var_fb);
        static_fb
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let safety_slice: &[&str] = &ordered_safety;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let safety_slice: &[&str] = SAFETY_FALLBACK_FONTS;

    build_effective_font_plan(
        user_chain,
        safety_slice,
        |candidate| {
            if sys_map.is_empty() {
                Some(candidate.to_string())
            } else {
                sys_map.get(&candidate.to_ascii_lowercase()).cloned()
            }
        },
        |family| {
            let probe = gpui_kit::font(family.to_string());
            let id = text_system.resolve_font(&probe);
            if let Some(resolved) = text_system.get_font_for_id(id)
                && !resolved.family.eq_ignore_ascii_case(family)
                && GPUI_FALLBACK_SENTINELS
                    .iter()
                    .any(|sentinel| resolved.family.eq_ignore_ascii_case(sentinel))
            {
                return false;
            }
            text_system
                .advance(id, px(14.0), 'm')
                .is_ok_and(|adv| f32::from(adv.width) > 1.0)
        },
    )
}

/// Builds a GPUI [`Font`] from a [`ResolvedFontPlan`] with the requested bold/italic styling.
pub fn font_from_plan(plan: &ResolvedFontPlan, bold: bool, italic: bool) -> Font {
    font_from_plan_with_features(plan, bold, italic, FontFeatures::default())
}

/// Builds a GPUI [`Font`] from a [`ResolvedFontPlan`] with explicit OpenType [`FontFeatures`].
pub fn font_from_plan_with_features(
    plan: &ResolvedFontPlan,
    bold: bool,
    italic: bool,
    features: FontFeatures,
) -> Font {
    Font {
        family: SharedString::from(plan.primary_family.clone()),
        features,
        fallbacks: (!plan.fallback_families.is_empty())
            .then(|| FontFallbacks::from_fonts(plan.fallback_families.clone())),
        weight: if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

/// Measured monospace glyph cell dimensions in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_width: f32,
    pub line_height: f32,
    pub font_size: f32,
}

#[inline]
fn f32_to_u16_clamped(v: f32, min: u16, max: u16) -> u16 {
    if !v.is_finite() {
        return min;
    }
    let clamped = v.clamp(f32::from(min), f32::from(max));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and clamped into non-negative u16 range [min, max]"
    )]
    {
        clamped as u16
    }
}

impl CellMetrics {
    /// Computes the number of `(cols, rows)` and integer cell pixel dimensions that fit
    /// inside a viewport of `(width_px, height_px)` after subtracting `padding` on all sides.
    pub fn grid_size_for_bounds(
        &self,
        width_px: f32,
        height_px: f32,
        padding: f32,
    ) -> TerminalSize {
        let usable_w = (width_px - padding * 2.0).max(self.cell_width);
        let usable_h = (height_px - padding * 2.0).max(self.line_height);
        let cols = f32_to_u16_clamped((usable_w / self.cell_width.max(1.0)).floor(), 2, 1000);
        let rows = f32_to_u16_clamped((usable_h / self.line_height.max(1.0)).floor(), 1, 500);
        TerminalSize::with_cell_px(
            cols,
            rows,
            f32_to_u16_clamped(self.cell_width.round(), 1, u16::MAX),
            f32_to_u16_clamped(self.line_height.round(), 1, u16::MAX),
        )
    }
}

/// Converts a canvas-local pointer position into clamped `(col, row)` grid coordinates.
pub fn pixel_to_cell(
    local_pos: Point<Pixels>,
    metrics: CellMetrics,
    padding: f32,
    cols: u16,
    rows: u16,
) -> (u16, u16) {
    let x: f32 = local_pos.x.into();
    let y: f32 = local_pos.y.into();
    let max_col = cols.saturating_sub(1);
    let max_row = rows.saturating_sub(1);

    let col = ((x - padding) / metrics.cell_width.max(1.0)).floor();
    let row = ((y - padding) / metrics.line_height.max(1.0)).floor();

    (
        f32_to_u16_clamped(col, 0, max_col),
        f32_to_u16_clamped(row, 0, max_row),
    )
}

/// Single pre-resolved printable ASCII glyph entry inside [`ResolvedFontBundle::ascii_atlas`].
#[derive(Clone, Copy, Debug)]
pub struct AsciiGlyphEntry {
    pub font_id: FontId,
    pub glyph_id: GlyphId,
    /// Per-glyph vertical baseline adjustment from GPUI's `ShapedGlyph.position.y`.
    pub y_offset: Pixels,
}

/// Pre-resolved font plan, metrics, 4-style `Font` objects, baseline offsets, and direct
/// printable-ASCII glyph atlas cached on `TerminalPaneView` and rebuilt ONLY on font changes.
///
/// Eliminates per-frame `resolve_window_font_plan` / `measure_chain_cell_metrics` / CoreText
/// lookup overhead and enables zero-shaping Tier 1 ASCII direct glyph painting.
#[derive(Clone, Debug)]
pub struct ResolvedFontBundle {
    pub font_gen: u64,
    pub plan: ResolvedFontPlan,
    pub metrics: CellMetrics,
    /// `[regular, bold, italic, bold_italic]` indexed by `(bold as usize) | ((italic as usize) << 1)`.
    pub fonts: [Font; 4],
    pub font_ids: [FontId; 4],
    pub ascent: Pixels,
    pub descent: Pixels,
    /// Exact vertical offset matching GPUI `ShapedLine::paint`:
    /// `(line_height - ascent - descent) / 2.0 + ascent`.
    pub baseline_offset_y: Pixels,
    /// Exact underline Y offset matching GPUI `text_system::underline_y_offset`.
    pub underline_y_offset: Pixels,
    /// Exact strikethrough Y offset matching GPUI `ShapedLine::paint`.
    pub strikethrough_y_offset: Pixels,
    /// Pre-shaped printable ASCII glyph atlas (`0x20..=0x7E`) for all 4 bold/italic styles.
    pub ascii_atlas: [[Option<AsciiGlyphEntry>; ASCII_ATLAS_LEN]; 4],
    /// True only if all 4 styles populated cleanly for printable ASCII direct painting.
    pub ascii_atlas_ready: bool,
    /// Optional ligature mode flag; when `true`, ASCII rows with ligatures fall back to Tier 2.
    pub ligatures_enabled: bool,
}

impl ResolvedFontBundle {
    /// Style index in `0..4` for `(bold, italic)`.
    #[inline]
    pub const fn style_index(bold: bool, italic: bool) -> u8 {
        (bold as u8) | ((italic as u8) << 1)
    }

    /// Resolves fonts, metrics, baseline alignment, and the 4×95 ASCII glyph atlas once via GPUI.
    pub fn resolve(
        user_chain: &[String],
        font_size: f32,
        line_height_mult: f32,
        window: &Window,
    ) -> Arc<Self> {
        Self::resolve_with_features(user_chain, font_size, line_height_mult, false, &[], window)
    }

    /// Process-wide cached font bundle lookup keyed by `(FontConfigKey, scale_factor_bits)`.
    ///
    /// Eliminates redundant 4×95 ASCII glyph atlas shaping and system-font resolution when
    /// opening new tabs, split panes, or secondary windows with identical font settings.
    pub fn resolve_cached(key: &FontConfigKey, window: &Window) -> Arc<Self> {
        type CacheEntry = ((FontConfigKey, u32), Arc<ResolvedFontBundle>);
        static CACHE: OnceLock<RwLock<Vec<CacheEntry>>> = OnceLock::new();

        let scale_bits = window.scale_factor().to_bits();
        let cache =
            CACHE.get_or_init(|| RwLock::new(Vec::with_capacity(PROCESS_FONT_BUNDLE_CACHE_CAP)));

        {
            let guard = cache.read();
            if let Some((_, bundle)) = guard
                .iter()
                .rev()
                .find(|((k, s), _)| *s == scale_bits && k == key)
            {
                return Arc::clone(bundle);
            }
        }

        let font_size = f32::from_bits(key.font_size_bits);
        let line_height_mult = f32::from_bits(key.line_height_bits);
        let bundle = Self::resolve_with_features(
            &key.chain,
            font_size,
            line_height_mult,
            key.ligatures_enabled,
            &key.font_features,
            window,
        );

        let mut guard = cache.write();
        if let Some((_, existing)) = guard
            .iter()
            .rev()
            .find(|((k, s), _)| *s == scale_bits && k == key)
        {
            return Arc::clone(existing);
        }
        if guard.len() >= PROCESS_FONT_BUNDLE_CACHE_CAP {
            guard.remove(0);
        }
        guard.push(((key.clone(), scale_bits), Arc::clone(&bundle)));
        bundle
    }

    /// Resolves fonts, metrics, baseline alignment, OpenType ligature/feature settings, and the
    /// 4×95 ASCII glyph atlas once via GPUI.
    ///
    /// When `ligatures_enabled == false`, Tier 1 zero-shaping ASCII direct painting stays active;
    /// when `ligatures_enabled == true`, rows use Tier 2 shaped rendering with the requested
    /// OpenType features (`calt`, `liga`, `ss01`, etc.).
    pub fn resolve_with_features(
        user_chain: &[String],
        font_size: f32,
        line_height_mult: f32,
        ligatures_enabled: bool,
        font_features: &[String],
        window: &Window,
    ) -> Arc<Self> {
        let clamped_size = font_size.clamp(9.0, 32.0);
        let line_height = (clamped_size * line_height_mult.clamp(1.0, 1.8)).ceil();
        let text_system = window.text_system();
        let plan = resolve_window_font_plan(user_chain, text_system);
        let mut resolved_features = build_font_features(ligatures_enabled, font_features);

        let mut fonts = [
            font_from_plan_with_features(&plan, false, false, resolved_features.clone()),
            font_from_plan_with_features(&plan, true, false, resolved_features.clone()),
            font_from_plan_with_features(&plan, false, true, resolved_features.clone()),
            font_from_plan_with_features(&plan, true, true, resolved_features.clone()),
        ];
        let mut font_ids = [
            text_system.resolve_font(&fonts[0]),
            text_system.resolve_font(&fonts[1]),
            text_system.resolve_font(&fonts[2]),
            text_system.resolve_font(&fonts[3]),
        ];

        let cell_width = text_system
            .advance(font_ids[0], px(clamped_size), 'm')
            .map_or(clamped_size * 0.6, |adv| {
                let w: f32 = adv.width.into();
                if w > 1.0 { w } else { clamped_size * 0.6 }
            });

        // Guard against legacy monospace fonts (e.g. Menlo, Monaco) where `liga=1` (or `clig=1`)
        // substitutes 1-cell-wide `fi`/`fl`/`ff` typographic ligatures and shifts every following
        // character on the line one cell left of the true cursor column.
        if ligatures_enabled && feature_tag_enabled(&resolved_features, "liga") {
            let probe_char_count = LIGATURE_GRID_PROBE.len();
            let probe_compresses_grid = |candidate_fonts: &[Font; 4]| -> bool {
                candidate_fonts.iter().any(|font| {
                    let run = TextRun {
                        len: LIGATURE_GRID_PROBE.len(),
                        font: font.clone(),
                        color: gpui_kit::white(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = text_system.shape_line(
                        SharedString::from(LIGATURE_GRID_PROBE),
                        px(clamped_size),
                        &[run],
                        None,
                    );
                    let glyph_count: usize = shaped.runs.iter().map(|r| r.glyphs.len()).sum();
                    has_grid_compressing_ligature(
                        glyph_count,
                        probe_char_count,
                        f32::from(shaped.width),
                        cell_width,
                    )
                })
            };

            if probe_compresses_grid(&fonts) {
                resolved_features = with_feature_disabled(&resolved_features, "liga");
                fonts = [
                    font_from_plan_with_features(&plan, false, false, resolved_features.clone()),
                    font_from_plan_with_features(&plan, true, false, resolved_features.clone()),
                    font_from_plan_with_features(&plan, false, true, resolved_features.clone()),
                    font_from_plan_with_features(&plan, true, true, resolved_features.clone()),
                ];
                font_ids = [
                    text_system.resolve_font(&fonts[0]),
                    text_system.resolve_font(&fonts[1]),
                    text_system.resolve_font(&fonts[2]),
                    text_system.resolve_font(&fonts[3]),
                ];

                if probe_compresses_grid(&fonts) {
                    resolved_features = with_feature_disabled(&resolved_features, "clig");
                    fonts = [
                        font_from_plan_with_features(
                            &plan,
                            false,
                            false,
                            resolved_features.clone(),
                        ),
                        font_from_plan_with_features(&plan, true, false, resolved_features.clone()),
                        font_from_plan_with_features(&plan, false, true, resolved_features.clone()),
                        font_from_plan_with_features(&plan, true, true, resolved_features),
                    ];
                    font_ids = [
                        text_system.resolve_font(&fonts[0]),
                        text_system.resolve_font(&fonts[1]),
                        text_system.resolve_font(&fonts[2]),
                        text_system.resolve_font(&fonts[3]),
                    ];
                }
            }
        }

        let metrics = CellMetrics {
            cell_width,
            line_height,
            font_size: clamped_size,
        };

        // Populate 4×95 ASCII glyph atlas in just 4 `shape_line` calls and harvest exact
        // `ascent`/`descent` from the regular style so Tier 1 aligns to Tier 2 with 0.0px delta.
        //
        // Defense-in-depth against programming-font ligatures (e.g. Cascadia Code collapsing
        // `<=>` in a contiguous `0x20..=0x7E` string into `⇒` and corrupting `<`, `=`, `>`):
        //   1. Disable OpenType `calt`/`liga`/`clig`/`dlig`/`hlig` features on the probe font.
        //   2. Isolate every printable ASCII byte with `' '` separators so no two punctuation
        //      characters are ever adjacent during shaping.
        let ascii_probe = build_isolated_ascii_probe();
        let no_ligatures = no_ligature_font_features();

        let mut ascii_atlas = [[None; ASCII_ATLAS_LEN]; 4];
        let mut ascent = px(clamped_size * 0.80);
        let mut descent = px(clamped_size * 0.20);
        let mut atlas_ok = true;

        for style_idx in 0..4 {
            let mut probe_font = fonts[style_idx].clone();
            probe_font.features = no_ligatures.clone();
            let run = TextRun {
                len: ascii_probe.len(),
                font: probe_font,
                color: gpui_kit::white(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = text_system.shape_line(
                SharedString::from(ascii_probe.clone()),
                px(clamped_size),
                &[run],
                Some(px(cell_width)),
            );

            if style_idx == 0 {
                ascent = shaped.ascent;
                descent = shaped.descent;
            }

            let filled = populate_ascii_atlas_slots(
                shaped.runs.iter().flat_map(|run| {
                    let font_id = run.font_id;
                    run.glyphs.iter().map(move |glyph| {
                        (
                            glyph.index,
                            glyph.is_emoji,
                            AsciiGlyphEntry {
                                font_id,
                                glyph_id: glyph.id,
                                y_offset: glyph.position.y,
                            },
                        )
                    })
                }),
                &mut ascii_atlas[style_idx],
            );
            // If shaping omitted expected printable glyphs, fall back cleanly to Tier 2.
            if filled < 60 {
                atlas_ok = false;
            }
        }

        let line_h_px = px(line_height);
        let padding_top = (line_h_px - ascent - descent) / 2.0;
        let baseline_offset_y = padding_top + ascent;
        let underline_y_offset = padding_top + ascent + descent * UNDERLINE_DESCENT_OFFSET_FACTOR;
        let strikethrough_y_offset = ((ascent * 0.5) + baseline_offset_y) * 0.5;

        let font_gen = NEXT_FONT_GEN.fetch_add(1, Ordering::Relaxed);

        Arc::new(Self {
            font_gen,
            plan,
            metrics,
            fonts,
            font_ids,
            ascent,
            descent,
            baseline_offset_y,
            underline_y_offset,
            strikethrough_y_offset,
            ascii_atlas,
            ascii_atlas_ready: atlas_ok,
            ligatures_enabled,
        })
    }

    #[inline]
    pub fn font_for(&self, bold: bool, italic: bool) -> &Font {
        &self.fonts[Self::style_index(bold, italic) as usize]
    }

    #[inline]
    pub fn ascii_glyph(&self, style_idx: u8, byte: u8) -> Option<AsciiGlyphEntry> {
        if !(ASCII_ATLAS_START..=ASCII_ATLAS_END).contains(&byte) {
            return None;
        }
        self.ascii_atlas[(style_idx & 0x03) as usize][(byte - ASCII_ATLAS_START) as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::point;

    #[test]
    fn multi_font_plan_handles_icon_first_english_cjk_and_missing_fonts() {
        let chain = vec![
            "Symbols Nerd Font Mono".to_string(),
            "NotInstalledFont".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
            "Apple Color Emoji".to_string(),
        ];

        let plan = build_effective_font_plan(
            &chain,
            &["Menlo"],
            |name| match name {
                "Symbols Nerd Font Mono"
                | "JetBrains Mono"
                | "PingFang SC"
                | "Apple Color Emoji"
                | "Menlo" => Some(name.to_string()),
                _ => None,
            },
            |name| name != "Symbols Nerd Font Mono" && name != "Apple Color Emoji",
        );

        assert_eq!(plan.primary_family, "JetBrains Mono");
        assert_eq!(
            plan.fallback_families,
            vec![
                "Symbols Nerd Font Mono",
                "PingFang SC",
                "Apple Color Emoji",
                "Menlo"
            ]
        );
    }

    #[test]
    fn multi_font_plan_uses_patched_nerd_font_directly_as_primary_when_m_exists() {
        let chain = vec![
            "JetBrainsMono Nerd Font".to_string(),
            "PingFang SC".to_string(),
        ];
        let plan =
            build_effective_font_plan(&chain, &["Menlo"], |name| Some(name.to_string()), |_| true);
        assert_eq!(plan.primary_family, "JetBrainsMono Nerd Font");
        assert_eq!(plan.fallback_families, vec!["PingFang SC", "Menlo"]);
    }

    #[test]
    fn pixel_to_cell_accounts_for_padding_and_clamps() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 18.0,
            font_size: 13.5,
        };
        assert_eq!(
            pixel_to_cell(point(px(0.0), px(0.0)), metrics, 12.0, 80, 24),
            (0, 0)
        );
        assert_eq!(
            pixel_to_cell(point(px(12.0), px(12.0)), metrics, 12.0, 80, 24),
            (0, 0)
        );
        assert_eq!(
            pixel_to_cell(point(px(28.0), px(48.0)), metrics, 12.0, 80, 24),
            (2, 2)
        );
        assert_eq!(
            pixel_to_cell(point(px(5000.0), px(5000.0)), metrics, 12.0, 80, 24),
            (79, 23)
        );
    }

    #[test]
    fn grid_size_for_bounds_computes_exact_cols_and_rows() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 18.0,
            font_size: 13.5,
        };
        let sz = metrics.grid_size_for_bounds(824.0, 564.0, 12.0);
        assert_eq!(sz.cols, 100);
        assert_eq!(sz.rows, 30);
        assert_eq!(sz.cell_width_px, 8);
        assert_eq!(sz.cell_height_px, 18);
    }

    #[test]
    fn ascii_atlas_probe_isolates_every_glyph_and_disables_ligatures() {
        let probe = build_isolated_ascii_probe();
        assert_eq!(probe.len(), ASCII_ATLAS_LEN * ASCII_PROBE_STRIDE);

        // No two non-space ASCII characters may ever be adjacent (guards `<=>`, `<=`, `=>`, `::`, etc.).
        for forbidden in [
            "<=>", "<=", "=>", "::", "!=", "==", "->", "<-", "/*", "*/", "//", "||", "&&", "++",
            "--",
        ] {
            assert!(
                !probe.contains(forbidden),
                "isolated ASCII probe must never contain adjacent ligature sequence {forbidden:?}"
            );
        }

        // Every printable ASCII codepoint sits at its exact even offset followed by `' '`.
        let bytes = probe.as_bytes();
        for b in ASCII_ATLAS_START..=ASCII_ATLAS_END {
            let slot = (b - ASCII_ATLAS_START) as usize;
            let offset = slot * ASCII_PROBE_STRIDE;
            assert_eq!(bytes[offset], b);
            assert_eq!(bytes[offset + 1], b' ');
            assert_eq!(isolated_ascii_probe_slot(offset), Some(slot));
            assert_eq!(isolated_ascii_probe_slot(offset + 1), None);
        }
        assert_eq!(
            isolated_ascii_probe_slot(ASCII_ATLAS_LEN * ASCII_PROBE_STRIDE),
            None
        );

        // OpenType ligature features are all explicitly disabled.
        let features = no_ligature_font_features();
        for tag in ["calt", "liga", "clig", "dlig", "hlig"] {
            assert!(
                features
                    .tag_value_list()
                    .iter()
                    .any(|(t, v)| t == tag && *v == 0),
                "expected OpenType feature {tag}=0"
            );
        }

        // Populating slots from probe glyphs maps `<`, `=`, `>` distinctly, skips separator spaces
        // & emojis, and refuses to overwrite an already-populated slot.
        let mut slots: [Option<u8>; ASCII_ATLAS_LEN] = [None; ASCII_ATLAS_LEN];
        let mut synthetic_glyphs: Vec<(usize, bool, u8)> = Vec::new();
        for b in ASCII_ATLAS_START..=ASCII_ATLAS_END {
            let slot = (b - ASCII_ATLAS_START) as usize;
            let offset = slot * ASCII_PROBE_STRIDE;
            synthetic_glyphs.push((offset, false, b));
            // Separator space at odd offset must be ignored.
            synthetic_glyphs.push((offset + 1, false, b' '));
        }
        // Attempt duplicate overwrite of `'>'` slot and emoji injection on an out-of-range offset.
        let gt_slot = (b'>' - ASCII_ATLAS_START) as usize;
        synthetic_glyphs.push((gt_slot * ASCII_PROBE_STRIDE, false, 0xFF));
        synthetic_glyphs.push((0, true, 0xFE));

        let filled = populate_ascii_atlas_slots(synthetic_glyphs, &mut slots);
        assert_eq!(filled, ASCII_ATLAS_LEN);
        assert_eq!(slots[(b'<' - ASCII_ATLAS_START) as usize], Some(b'<'));
        assert_eq!(slots[(b'=' - ASCII_ATLAS_START) as usize], Some(b'='));
        assert_eq!(slots[gt_slot], Some(b'>'));
    }

    #[test]
    fn ligature_font_features_resolve_cleanly_for_disabled_and_enabled_modes() {
        // Disabled: standard/contextual ligatures explicitly turned off; stylistic tags still allowed.
        let off = build_font_features(false, &["calt".to_string(), "ss01".to_string()]);
        let off_list = off.tag_value_list();
        assert!(off_list.iter().any(|(t, v)| t == "calt" && *v == 0));
        assert!(off_list.iter().any(|(t, v)| t == "liga" && *v == 0));
        assert!(off_list.iter().any(|(t, v)| t == "ss01" && *v == 1));

        // Enabled with empty features: defaults to calt=1 & liga=1.
        let on_default = build_font_features(true, &[]);
        let on_def_list = on_default.tag_value_list();
        assert!(on_def_list.iter().any(|(t, v)| t == "calt" && *v == 1));
        assert!(on_def_list.iter().any(|(t, v)| t == "liga" && *v == 1));

        // Enabled with custom tags & overrides (including comma-separated and `-liga`).
        let on_custom = build_font_features(
            true,
            &[
                "ss01, zero".to_string(),
                "-liga".to_string(),
                "invalid_tag".to_string(),
            ],
        );
        let on_list = on_custom.tag_value_list();
        assert!(on_list.iter().any(|(t, v)| t == "calt" && *v == 1));
        assert!(on_list.iter().any(|(t, v)| t == "liga" && *v == 0));
        assert!(on_list.iter().any(|(t, v)| t == "ss01" && *v == 1));
        assert!(on_list.iter().any(|(t, v)| t == "zero" && *v == 1));
        assert!(!on_list.iter().any(|(t, _)| t == "invalid_tag"));

        // CSV parser normalizes and deduplicates tags cleanly.
        assert_eq!(
            parse_font_features_list("calt, liga, ss01, +ss01, -dlig, bad, zero=1"),
            vec!["calt", "liga", "ss01", "-dlig", "zero"]
        );

        // Cache key distinguishes ligature toggle & feature list changes.
        let k1 =
            FontConfigKey::with_ligatures(vec!["JetBrains Mono".into()], 13.5, 1.28, false, vec![]);
        let k2 =
            FontConfigKey::with_ligatures(vec!["JetBrains Mono".into()], 13.5, 1.28, true, vec![]);
        let k3 = FontConfigKey::with_ligatures(
            vec!["JetBrains Mono".into()],
            13.5,
            1.28,
            true,
            vec!["ss01".into()],
        );
        assert_ne!(k1, k2);
        assert_ne!(k2, k3);
    }

    #[test]
    fn grid_compressing_ligature_guard_and_feature_helpers() {
        let cell_w = 8.43;
        // Menlo/Monaco 1-cell fi/fl compression: 6 glyphs occupying 6 cells instead of 8.
        assert!(has_grid_compressing_ligature(6, 8, 6.0 * cell_w, cell_w));
        // JetBrains Mono: 8/8 glyphs, full 8-cell width.
        assert!(!has_grid_compressing_ligature(8, 8, 8.0 * cell_w, cell_w));
        // Spec-compliant 2-cell ligature: fewer glyphs, full 8-cell advance width.
        assert!(!has_grid_compressing_ligature(6, 8, 8.0 * cell_w, cell_w));
        // Degenerate inputs return false safely.
        assert!(!has_grid_compressing_ligature(0, 0, 0.0, cell_w));
        assert!(!has_grid_compressing_ligature(6, 8, 6.0 * cell_w, 0.0));
        assert!(!has_grid_compressing_ligature(6, 8, 0.0, cell_w));
        assert!(!has_grid_compressing_ligature(6, 8, -10.0, cell_w));
        assert!(!has_grid_compressing_ligature(6, 8, f32::NAN, cell_w));

        let features = build_font_features(true, &["ss01".to_string()]);
        assert!(feature_tag_enabled(&features, "calt"));
        assert!(feature_tag_enabled(&features, "liga"));
        assert!(feature_tag_enabled(&features, "ss01"));
        assert!(!feature_tag_enabled(&features, "clig"));

        let no_liga = with_feature_disabled(&features, "liga");
        assert!(!feature_tag_enabled(&no_liga, "liga"));
        assert!(feature_tag_enabled(&no_liga, "calt"));
        assert!(feature_tag_enabled(&no_liga, "ss01"));

        let no_clig = with_feature_disabled(&no_liga, "clig");
        assert!(!feature_tag_enabled(&no_clig, "clig"));
        assert!(!feature_tag_enabled(&no_clig, "liga"));
        assert!(feature_tag_enabled(&no_clig, "calt"));
    }
}
