use gpui_kit::SharedString;
use rustc_hash::FxHashMap;
use std::ops::Range;

use super::{
    IndexedSettingRecord, MAX_DISPLAYED_RESULTS, SettingsSearchIndex, SettingsSearchKind,
    SettingsSearchMatch, SettingsSearchResults, SettingsSearchScope,
};

/// Splits a search query into lowercase non-empty whitespace-delimited tokens.
#[must_use]
pub fn parse_query_tokens(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_word_boundary_byte(s: &str, byte_pos: usize) -> bool {
    byte_pos == 0
        || s[..byte_pos].chars().next_back().is_none_or(|c| {
            matches!(
                c,
                ' ' | '-' | '_' | '.' | '/' | ':' | '(' | '[' | '{' | '·' | '>'
            )
        })
}

/// Compact subsequence fuzzy matcher used only as a fallback for tokens of length >= 2.
/// Requires at least one word-boundary hit or a consecutive run to reject noisy unrelated hits.
fn compact_fuzzy_score(haystack_lower: &str, token_lower: &str) -> Option<i32> {
    let tok_chars: Vec<char> = token_lower.chars().collect();
    if tok_chars.len() < 2 || tok_chars.len() > 24 {
        return None;
    }
    let hay_chars: Vec<char> = haystack_lower.chars().collect();
    if tok_chars.len() > hay_chars.len() {
        return None;
    }

    let mut h_idx = 0usize;
    let mut last_idx: Option<usize> = None;
    let mut consecutive = 0i32;
    let mut max_consec = 0i32;
    let mut boundary_hits = 0i32;
    let mut total_gap = 0usize;

    for &tc in &tok_chars {
        let mut matched = None;
        for (idx, &hc) in hay_chars.iter().enumerate().skip(h_idx) {
            if hc == tc {
                matched = Some(idx);
                break;
            }
        }
        let idx = matched?;
        let is_boundary = idx == 0
            || hay_chars
                .get(idx - 1)
                .is_some_and(|&c| matches!(c, ' ' | '-' | '_' | '.' | '/' | ':' | '(' | '[' | '>'));
        if is_boundary {
            boundary_hits += 1;
        }
        if let Some(prev) = last_idx {
            if idx == prev + 1 {
                consecutive += 1;
                max_consec = max_consec.max(consecutive);
            } else {
                total_gap += idx - prev - 1;
                consecutive = 0;
            }
        } else {
            total_gap += idx;
        }
        last_idx = Some(idx);
        h_idx = idx + 1;
    }

    if max_consec == 0 && boundary_hits == 0 {
        return None;
    }
    if total_gap > tok_chars.len() * 6 {
        return None;
    }

    let gap_penalty = i32::try_from(total_gap.min(40)).unwrap_or(40);
    Some(35 + max_consec * 14 + boundary_hits * 12 - gap_penalty)
}

fn score_record(
    rec: &IndexedSettingRecord,
    full_query_lower: &str,
    tokens: &[String],
) -> Option<(i32, Option<String>)> {
    // Fast path: check if every token appears somewhere in combined_lower.
    let all_substring = tokens
        .iter()
        .all(|tok| rec.combined_lower.contains(tok.as_str()));

    if !all_substring {
        // Fallback: allow compact fuzzy subsequence only against primary searchable fields.
        let mut fuzzy_total = 0i32;
        let mut matched_alt: Option<String> = None;
        for tok in tokens {
            if let Some(s) = compact_fuzzy_score(&rec.title_lower, tok) {
                fuzzy_total += s + 40;
                continue;
            }
            if !rec.section_lower.is_empty()
                && let Some(s) = compact_fuzzy_score(&rec.section_lower, tok)
            {
                fuzzy_total += s + 15;
                continue;
            }
            if let Some(s) = compact_fuzzy_score(&rec.tab_label_lower, tok) {
                fuzzy_total += s + 10;
                continue;
            }
            let mut found_alt = None;
            for (disp, low) in &rec.alt_texts {
                if low.len() <= 48
                    && let Some(s) = compact_fuzzy_score(low, tok)
                    && found_alt.as_ref().is_none_or(|(best, _)| s > *best)
                {
                    found_alt = Some((s, disp.as_str()));
                }
            }
            if let Some((s, disp)) = found_alt {
                fuzzy_total += s;
                if matched_alt.is_none() {
                    matched_alt = Some(disp.to_string());
                }
                continue;
            }
            return None;
        }
        if rec.is_tab_overview {
            fuzzy_total -= 25;
        }
        return Some((fuzzy_total, matched_alt));
    }

    let mut score = 0i32;
    let mut best_alt: Option<(i32, &str)> = None;
    if rec.title_lower == full_query_lower {
        score += 1200;
    } else if rec.title_lower.starts_with(full_query_lower) {
        score += 650;
    } else if let Some(pos) = rec.title_lower.find(full_query_lower) {
        score += 420
            + if is_word_boundary_byte(&rec.title_lower, pos) {
                80
            } else {
                0
            };
    } else {
        // Bilingual title match: keep alternate-locale official titles at title tier
        // (slightly below active-locale title) so localized settings are not outranked by
        // untranslated substring matches when searching in another language.
        let mut best_full_alt_title: Option<(i32, &str)> = None;
        for (disp, low) in &rec.alt_titles {
            let s = if low == full_query_lower {
                Some(1150)
            } else if low.starts_with(full_query_lower) {
                Some(620)
            } else {
                low.find(full_query_lower).map(|pos| {
                    400 + if is_word_boundary_byte(low, pos) {
                        75
                    } else {
                        0
                    }
                })
            };
            if let Some(s) = s
                && best_full_alt_title.is_none_or(|(b, _)| s > b)
            {
                best_full_alt_title = Some((s, disp.as_str()));
            }
        }
        if let Some((s, disp)) = best_full_alt_title {
            score += s;
            best_alt = Some((s, disp));
        }
    }

    let mut title_hits = 0usize;
    let mut alt_title_hits = 0usize;
    let mut desc_hits = 0usize;

    for tok in tokens {
        let t = tok.as_str();
        if let Some(pos) = rec.title_lower.find(t) {
            title_hits += 1;
            score += 220;
            if pos == 0 {
                score += 60;
            } else if is_word_boundary_byte(&rec.title_lower, pos) {
                score += 35;
            }
        } else if let Some((alt_s, alt_disp)) = rec
            .alt_titles
            .iter()
            .filter_map(|(disp, low)| {
                low.find(t).map(|pos| {
                    let s = 210
                        + if pos == 0 {
                            55
                        } else if is_word_boundary_byte(low, pos) {
                            30
                        } else {
                            0
                        };
                    (s, disp.as_str())
                })
            })
            .max_by_key(|(s, _)| *s)
        {
            alt_title_hits += 1;
            score += alt_s;
            if best_alt.is_none_or(|(b, _)| alt_s > b) {
                best_alt = Some((alt_s, alt_disp));
            }
        } else if !rec.section_lower.is_empty() && rec.section_lower.contains(t) {
            score += 110;
        } else if rec.tab_label_lower.contains(t) {
            score += 95;
        } else if !rec.description_lower.is_empty() && rec.description_lower.contains(t) {
            desc_hits += 1;
            score += 85;
        } else {
            score += 70;
            let mut token_alt_best = 0i32;
            for (disp, low) in &rec.alt_texts {
                if let Some(pos) = low.find(t) {
                    let alt_score = if low == t {
                        100
                    } else if pos == 0 {
                        75
                    } else if is_word_boundary_byte(low, pos) {
                        55
                    } else {
                        30
                    };
                    if alt_score > token_alt_best {
                        token_alt_best = alt_score;
                    }
                    if best_alt.is_none_or(|(b, _)| alt_score > b) {
                        best_alt = Some((alt_score, disp.as_str()));
                    }
                }
            }
            score += token_alt_best;
        }
    }

    // Prefer concise, specific setting items over broad tab overviews when equally matched.
    if rec.is_tab_overview {
        score -= 40;
    }
    if title_hits == tokens.len() {
        score += 90;
    } else if title_hits + alt_title_hits == tokens.len() {
        score += 80;
    }
    score -= i32::try_from(rec.title_lower.len().min(60)).unwrap_or(60) / 3;

    let snippet = if best_alt.is_some() && title_hits < tokens.len() && desc_hits == 0 {
        best_alt.map(|(_, s)| truncate_snippet(s, 72))
    } else {
        None
    };

    Some((score, snippet))
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

pub(super) fn run_search_query(
    index: &SettingsSearchIndex,
    query: &str,
    scope: SettingsSearchScope,
) -> SettingsSearchResults {
    let tokens = parse_query_tokens(query);
    if tokens.is_empty() {
        return SettingsSearchResults {
            index_generation: index.generation,
            query: query.to_string(),
            scope,
            tokens,
            total_all: 0,
            count_settings: 0,
            count_keybindings: 0,
            count_plugins: 0,
            tab_counts: FxHashMap::default(),
            displayed: Vec::new(),
            total_in_scope: 0,
        };
    }

    let full_query_lower = query.to_lowercase();
    let mut total_all = 0usize;
    let mut count_settings = 0usize;
    let mut count_keybindings = 0usize;
    let mut count_plugins = 0usize;
    let mut tab_counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut matches: Vec<SettingsSearchMatch> = Vec::new();

    for rec in &index.records {
        let Some((score, matched_snippet)) = score_record(rec, &full_query_lower, &tokens) else {
            continue;
        };
        total_all += 1;
        match rec.kind {
            SettingsSearchKind::Setting => count_settings += 1,
            SettingsSearchKind::Keybinding => count_keybindings += 1,
            SettingsSearchKind::Plugin => count_plugins += 1,
        }
        *tab_counts.entry(rec.tab_id.clone()).or_insert(0) += 1;

        if rec.kind.matches_scope(scope) {
            matches.push(SettingsSearchMatch {
                kind: rec.kind,
                tab_id: rec.tab_id.clone(),
                tab_label: SharedString::from(rec.tab_label.clone()),
                tab_icon: rec.tab_icon.clone(),
                anchor_id: rec.anchor_id.clone(),
                section_label: rec.section_label.clone().map(SharedString::from),
                title: SharedString::from(rec.title.clone()),
                description: rec.description.clone().map(SharedString::from),
                matched_snippet: matched_snippet.map(SharedString::from),
                badge_text: rec.badge_text.clone().map(SharedString::from),
                badge_tone: rec.badge_tone,
                prefill_sub_query: rec.prefill_sub_query.clone(),
                score,
            });
        }
    }

    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.tab_label.cmp(&b.tab_label))
            .then_with(|| a.title.cmp(&b.title))
    });

    let total_in_scope = matches.len();
    matches.truncate(MAX_DISPLAYED_RESULTS);

    SettingsSearchResults {
        index_generation: index.generation,
        query: query.to_string(),
        scope,
        tokens,
        total_all,
        count_settings,
        count_keybindings,
        count_plugins,
        tab_counts,
        displayed: matches,
        total_in_scope,
    }
}

/// Computes merged, non-overlapping UTF-8 byte ranges inside `text` matching any token in `tokens`.
///
/// Tracks original byte offsets for every lowercased character so multi-byte / CJK / expanding
/// Unicode case-folds never panic or produce invalid slice boundaries.
#[must_use]
pub fn compute_highlight_ranges(text: &str, tokens: &[String]) -> Vec<Range<usize>> {
    if text.is_empty() || tokens.is_empty() {
        return Vec::new();
    }
    let mut folded = String::with_capacity(text.len());
    let mut byte_map: Vec<(usize, usize, usize)> = Vec::new(); // (folded_start, orig_start, orig_end)
    for (orig_start, ch) in text.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        for lower_ch in ch.to_lowercase() {
            let f_start = folded.len();
            folded.push(lower_ch);
            byte_map.push((f_start, orig_start, orig_end));
        }
    }
    if folded.is_empty() {
        return Vec::new();
    }

    let mut raw_ranges: Vec<Range<usize>> = Vec::new();
    for tok in tokens {
        if tok.is_empty() {
            continue;
        }
        let mut offset = 0usize;
        while let Some(rel) = folded[offset..].find(tok.as_str()) {
            let f_start = offset + rel;
            let f_end = f_start + tok.len();
            let start_idx = byte_map.partition_point(|&(fs, _, _)| fs < f_start);
            let mut end_idx = byte_map.partition_point(|&(fs, _, _)| fs < f_end);
            if end_idx == 0 {
                end_idx = 1;
            }
            if let (Some(&(_, orig_start, _)), Some(&(_, _, orig_end))) =
                (byte_map.get(start_idx), byte_map.get(end_idx - 1))
                && orig_start < orig_end
                && text.is_char_boundary(orig_start)
                && text.is_char_boundary(orig_end)
            {
                raw_ranges.push(orig_start..orig_end);
            }
            let step = folded[f_start..].chars().next().map_or(1, char::len_utf8);
            offset = f_start + step;
            if offset >= folded.len() {
                break;
            }
        }
    }

    if raw_ranges.is_empty() {
        return Vec::new();
    }
    raw_ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(raw_ranges.len());
    for r in raw_ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
            continue;
        }
        merged.push(r);
    }
    merged
}
