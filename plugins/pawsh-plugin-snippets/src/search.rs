//! Fast multi-token fuzzy search & weighted ranking engine for `pawsh.snippets`.
//!
//! Matches across snippet title, folder path, tags, description, and command body,
//! with folder subtree filtering and Favorites filtering.

use crate::model::{SnippetEntry, is_same_or_descendant_folder};

/// Filter parameters applied before and during fuzzy search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetFilter {
    pub query: String,
    /// `Some("")` means uncategorized (`folder.is_none()`); `Some("Docker")` matches `"Docker"`
    /// and all subfolders `"Docker/..."`; `None` matches all folders.
    pub folder: Option<String>,
    pub favorites_only: bool,
    pub tag: Option<String>,
}

/// Ranked search result pairing a snippet with its computed relevance score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScoredSnippet {
    pub snippet: SnippetEntry,
    pub score: i32,
}

/// Computes a case-insensitive single-token fuzzy score for `token` against `haystack`.
///
/// Exact > prefix > contiguous substring > word/camelCase boundary > subsequence.
pub fn fuzzy_token_score(haystack: &str, token: &str) -> Option<i32> {
    let tok_trimmed = token.trim();
    if tok_trimmed.is_empty() {
        return Some(0);
    }

    let hay_orig: Vec<char> = haystack.chars().collect();
    let hay_lower: Vec<char> = hay_orig.iter().flat_map(|c| c.to_lowercase()).collect();
    let tok_lower: Vec<char> = tok_trimmed.chars().flat_map(char::to_lowercase).collect();

    if tok_lower.is_empty() {
        return Some(0);
    }
    if tok_lower.len() > hay_lower.len() {
        return None;
    }

    let hay_str_lower: String = hay_lower.iter().collect();
    let tok_str_lower: String = tok_lower.iter().collect();

    let mut score = 0i32;
    if hay_str_lower == tok_str_lower {
        score += 1000;
    } else if hay_str_lower.starts_with(&tok_str_lower) {
        score += 450;
    } else if let Some(byte_pos) = hay_str_lower.find(&tok_str_lower) {
        score += 220;
        if byte_pos == 0 || is_word_boundary_byte(&hay_str_lower, byte_pos) {
            score += 60;
        }
    }

    // Greedy subsequence scan rewarding consecutive hits and word/camelCase boundaries.
    let mut h_idx = 0usize;
    let mut last_match: Option<usize> = None;
    let mut consecutive = 0i32;

    for &tc in &tok_lower {
        let mut chosen: Option<usize> = None;
        let mut fallback: Option<usize> = None;

        for (idx, &ch) in hay_lower.iter().enumerate().skip(h_idx) {
            if ch == tc {
                if fallback.is_none() {
                    fallback = Some(idx);
                }
                let is_consec = last_match.is_some_and(|prev| prev + 1 == idx);
                let is_boundary = is_char_boundary(&hay_orig, idx);
                if is_consec || is_boundary {
                    chosen = Some(idx);
                    break;
                }
            }
        }

        let matched_idx = chosen.or(fallback)?;
        score += 16;
        if last_match.is_some_and(|prev| prev + 1 == matched_idx) {
            consecutive += 1;
            score += 20 + consecutive * 6;
        } else {
            consecutive = 0;
            if let Some(prev) = last_match {
                let gap = i32::try_from((matched_idx - prev - 1).min(24)).unwrap_or(24);
                score -= gap * 2;
            }
        }
        if is_char_boundary(&hay_orig, matched_idx) {
            score += 32;
        }
        last_match = Some(matched_idx);
        h_idx = matched_idx + 1;
    }

    score -= i32::try_from(hay_lower.len().min(80)).unwrap_or(80) / 4;
    Some(score)
}

/// Multi-token fuzzy score against a single text field.
pub fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    let q = query.trim();
    if q.is_empty() {
        return Some(0);
    }
    let mut total = 0i32;
    for tok in q.split_whitespace() {
        total += fuzzy_token_score(haystack, tok)?;
    }
    Some(total)
}

/// Filters and ranks `snippets` according to `filter`.
///
/// Multi-token queries match when every whitespace-separated token matches at least one
/// field of the snippet (`title`, `tags`, `folder`, `command`, `description`), enabling
/// cross-field queries such as `"docker logs"` or `"k8s wide"`.
pub fn search_snippets(snippets: &[SnippetEntry], filter: &SnippetFilter) -> Vec<ScoredSnippet> {
    let tokens: Vec<&str> = filter.query.split_whitespace().collect();
    let tag_filter_lower = filter
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut out = Vec::new();
    for snippet in snippets {
        if filter.favorites_only && !snippet.favorite {
            continue;
        }
        if let Some(folder_filter) = &filter.folder {
            if folder_filter.is_empty() {
                if snippet.folder.is_some() {
                    continue;
                }
            } else if !snippet
                .folder
                .as_deref()
                .is_some_and(|f| is_same_or_descendant_folder(f, folder_filter))
            {
                continue;
            }
        }
        if let Some(ref wanted_tag) = tag_filter_lower
            && !snippet
                .tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case(wanted_tag))
        {
            continue;
        }

        if tokens.is_empty() {
            let base =
                if snippet.favorite { 1000 } else { 0 } + (snippet.use_count.min(500) as i32) * 2;
            out.push(ScoredSnippet {
                snippet: snippet.clone(),
                score: base,
            });
            continue;
        }

        let Some(score) = score_snippet_tokens(snippet, &tokens) else {
            continue;
        };
        let bonus = if snippet.favorite { 40 } else { 0 } + (snippet.use_count.min(25) as i32) * 2;
        out.push(ScoredSnippet {
            snippet: snippet.clone(),
            score: score + bonus,
        });
    }

    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.snippet.favorite.cmp(&a.snippet.favorite))
            .then_with(|| b.snippet.use_count.cmp(&a.snippet.use_count))
            .then_with(|| {
                a.snippet
                    .title
                    .to_ascii_lowercase()
                    .cmp(&b.snippet.title.to_ascii_lowercase())
            })
    });
    out
}

fn score_snippet_tokens(snippet: &SnippetEntry, tokens: &[&str]) -> Option<i32> {
    let mut total = 0i32;
    for &tok in tokens {
        let mut best: Option<i32> = None;

        if let Some(s) = fuzzy_token_score(&snippet.title, tok) {
            best = Some(best.map_or(s * 4, |cur| cur.max(s * 4)));
        }
        for tag in &snippet.tags {
            if let Some(s) = fuzzy_token_score(tag, tok) {
                let weighted = s * 3;
                best = Some(best.map_or(weighted, |cur| cur.max(weighted)));
            }
        }
        if let Some(folder) = &snippet.folder
            && let Some(s) = fuzzy_token_score(folder, tok)
        {
            let weighted = s * 2;
            best = Some(best.map_or(weighted, |cur| cur.max(weighted)));
        }
        if let Some(s) = fuzzy_token_score(&snippet.command, tok) {
            let weighted = s * 2;
            best = Some(best.map_or(weighted, |cur| cur.max(weighted)));
        }
        if let Some(s) = fuzzy_token_score(&snippet.description, tok) {
            best = Some(best.map_or(s, |cur| cur.max(s)));
        }

        total += best?;
    }
    Some(total)
}

fn is_word_boundary_byte(lower: &str, byte_pos: usize) -> bool {
    if byte_pos == 0 {
        return true;
    }
    lower[..byte_pos]
        .chars()
        .next_back()
        .is_some_and(is_sep_char)
}

fn is_char_boundary(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = chars[idx - 1];
    let cur = chars[idx];
    is_sep_char(prev) || (prev.is_lowercase() && cur.is_uppercase())
}

fn is_sep_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '/' | '\\' | '-' | '_' | '.' | ':' | ',')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SnippetsConfig;

    #[test]
    fn fuzzy_search_ranks_title_matches_and_supports_cross_field_queries() {
        let cfg = SnippetsConfig::with_starter_snippets();

        // Cross-field query: folder "Kubernetes" + command flag "wide"
        let results = search_snippets(
            &cfg.snippets,
            &SnippetFilter {
                query: "k8s wide".to_string(),
                ..SnippetFilter::default()
            },
        );
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].snippet.id, "builtin.k8s.pods");

        // Subtree folder filter: "Docker" matches "Docker/Logs"
        let docker_res = search_snippets(
            &cfg.snippets,
            &SnippetFilter {
                folder: Some("Docker".to_string()),
                ..SnippetFilter::default()
            },
        );
        assert_eq!(docker_res.len(), 1);
        assert_eq!(docker_res[0].snippet.id, "builtin.docker.tail_logs");

        // Favorites filter
        let fav_res = search_snippets(
            &cfg.snippets,
            &SnippetFilter {
                favorites_only: true,
                ..SnippetFilter::default()
            },
        );
        assert_eq!(fav_res.len(), 2);
        assert!(fav_res.iter().all(|r| r.snippet.favorite));
    }
}
