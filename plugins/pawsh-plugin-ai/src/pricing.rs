//! Configurable model pricing table, per-message & per-session token usage tracking, and
//! estimated USD cost calculation for `pawsh.ai`.
//!
//! Design invariants:
//! - Ships a built-in default price table (USD per 1M input/output tokens) for common OpenAI,
//!   Anthropic, Gemini, and DeepSeek models; local Ollama defaults to `$0.00`.
//! - Users can override or add custom entries in `AiConfig::model_prices` (`#[serde(default)]`)
//!   or reset back to built-in defaults in Preferences -> AI.
//! - Unknown models degrade gracefully (`estimated_cost_usd == None`) so token counts still
//!   render cleanly without fabricating a dollar amount.

use crate::config::AiProviderKind;
use crate::i18n::AiKey;
use crate::streaming::StreamUsage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Upper sanity cap for user-configured price per 1M tokens ($10,000 / 1M).
pub const MAX_PRICE_PER_MILLION_USD: f64 = 10_000.0;
/// Maximum number of user-configured pricing override entries stored in `AiConfig`.
pub const MAX_CUSTOM_PRICE_ENTRIES: usize = 256;

/// Token pricing specification in USD per 1,000,000 tokens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPricing {
    /// USD per 1,000,000 input (prompt) tokens.
    pub input_per_million: f64,
    /// USD per 1,000,000 output (completion) tokens.
    pub output_per_million: f64,
    /// Optional USD per 1,000,000 cached input tokens (falls back to `input_per_million`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "cached_input_per_million"
    )]
    pub cached_input_rate: Option<f64>,
}

impl ModelPricing {
    #[inline]
    pub const fn new(input_per_million: f64, output_per_million: f64) -> Self {
        Self {
            input_per_million,
            output_per_million,
            cached_input_rate: None,
        }
    }

    #[inline]
    pub const fn with_cached(
        input_per_million: f64,
        output_per_million: f64,
        cached_input_rate: f64,
    ) -> Self {
        Self {
            input_per_million,
            output_per_million,
            cached_input_rate: Some(cached_input_rate),
        }
    }

    #[inline]
    pub const fn free() -> Self {
        Self::new(0.0, 0.0)
    }

    #[inline]
    pub fn is_free(&self) -> bool {
        self.input_per_million == 0.0
            && self.output_per_million == 0.0
            && self.cached_input_rate.unwrap_or(0.0) == 0.0
    }

    /// Clamps non-finite, negative, or absurdly large rates into `[0.0, MAX_PRICE_PER_MILLION_USD]`.
    pub fn sanitized(&self) -> Self {
        Self {
            input_per_million: sanitize_rate(self.input_per_million),
            output_per_million: sanitize_rate(self.output_per_million),
            cached_input_rate: self.cached_input_rate.map(sanitize_rate),
        }
    }
}

fn sanitize_rate(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    let clamped = raw.min(MAX_PRICE_PER_MILLION_USD);
    (clamped * 10_000.0).round() / 10_000.0
}

/// Normalizes a model identifier for price-table lookup (trimmed, lowercase, stripping common
/// gateway/provider prefixes such as `models/`, `openai/`, `anthropic/`, `google/`).
pub fn normalize_model_key(model: &str) -> String {
    let mut s = model.trim().to_ascii_lowercase();
    for prefix in [
        "models/",
        "openai/",
        "anthropic/",
        "google/",
        "deepseek/",
        "ollama/",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    s
}

/// Sanitizes a user-configured `model_prices` map in place (normalized lowercase keys, finite
/// non-negative rates, bounded entry count).
pub fn sanitize_price_table(table: &mut BTreeMap<String, ModelPricing>) {
    let old = std::mem::take(table);
    for (raw_key, pricing) in old {
        let key = raw_key.trim().to_ascii_lowercase();
        if key.is_empty() || key.len() > 160 {
            continue;
        }
        table.insert(key, pricing.sanitized());
        if table.len() >= MAX_CUSTOM_PRICE_ENTRIES {
            break;
        }
    }
}

/// Returns the built-in default price table (USD per 1M input / output / cached input tokens)
/// for common OpenAI, Anthropic, Gemini, and DeepSeek models.
pub fn default_model_pricing_table() -> BTreeMap<String, ModelPricing> {
    let entries: [(&str, ModelPricing); 21] = [
        // OpenAI
        ("gpt-5", ModelPricing::with_cached(1.25, 10.0, 0.125)),
        ("gpt-5-mini", ModelPricing::with_cached(0.25, 2.0, 0.025)),
        ("gpt-4.1", ModelPricing::with_cached(2.0, 8.0, 0.5)),
        ("gpt-4.1-mini", ModelPricing::with_cached(0.4, 1.6, 0.1)),
        ("gpt-4.1-nano", ModelPricing::with_cached(0.1, 0.4, 0.025)),
        ("gpt-4o", ModelPricing::with_cached(2.5, 10.0, 1.25)),
        ("gpt-4o-mini", ModelPricing::with_cached(0.15, 0.6, 0.075)),
        ("o3", ModelPricing::with_cached(2.0, 8.0, 0.5)),
        ("o3-mini", ModelPricing::with_cached(1.1, 4.4, 0.55)),
        ("o4-mini", ModelPricing::with_cached(1.1, 4.4, 0.275)),
        // Anthropic
        ("claude-opus-4", ModelPricing::with_cached(15.0, 75.0, 1.5)),
        ("claude-sonnet-4", ModelPricing::with_cached(3.0, 15.0, 0.3)),
        ("claude-haiku-4-5", ModelPricing::with_cached(1.0, 5.0, 0.1)),
        (
            "claude-3-7-sonnet",
            ModelPricing::with_cached(3.0, 15.0, 0.3),
        ),
        (
            "claude-3-5-sonnet",
            ModelPricing::with_cached(3.0, 15.0, 0.3),
        ),
        (
            "claude-3-5-haiku",
            ModelPricing::with_cached(0.8, 4.0, 0.08),
        ),
        // Google Gemini
        (
            "gemini-2.5-pro",
            ModelPricing::with_cached(1.25, 10.0, 0.3125),
        ),
        (
            "gemini-2.5-flash",
            ModelPricing::with_cached(0.3, 2.5, 0.075),
        ),
        (
            "gemini-2.5-flash-lite",
            ModelPricing::with_cached(0.1, 0.4, 0.025),
        ),
        (
            "gemini-2.0-flash",
            ModelPricing::with_cached(0.1, 0.4, 0.025),
        ),
        // Popular OpenAI-compatible
        ("deepseek-chat", ModelPricing::with_cached(0.27, 1.1, 0.07)),
    ];

    let mut map = BTreeMap::new();
    for (id, pricing) in entries {
        map.insert(id.to_string(), pricing);
    }
    map.insert(
        "deepseek-reasoner".to_string(),
        ModelPricing::with_cached(0.55, 2.19, 0.14),
    );
    map
}

/// View row returned by [`effective_pricing_entries`] for Preferences -> AI price table display.
#[derive(Clone, Debug, PartialEq)]
pub struct PricingEntryView {
    pub model: String,
    pub pricing: ModelPricing,
    /// `true` when this entry comes from user overrides in `AiConfig::model_prices`.
    pub is_custom: bool,
}

/// Merges built-in default pricing with user overrides (`overrides` win on matching keys).
pub fn effective_pricing_entries(
    overrides: &BTreeMap<String, ModelPricing>,
) -> Vec<PricingEntryView> {
    let mut merged: BTreeMap<String, (ModelPricing, bool)> = default_model_pricing_table()
        .into_iter()
        .map(|(k, v)| (k, (v, false)))
        .collect();
    for (raw_k, v) in overrides {
        let k = raw_k.trim().to_ascii_lowercase();
        if !k.is_empty() {
            merged.insert(k, (v.sanitized(), true));
        }
    }
    merged
        .into_iter()
        .map(|(model, (pricing, is_custom))| PricingEntryView {
            model,
            pricing,
            is_custom,
        })
        .collect()
}

fn lookup_in_table(
    table: &BTreeMap<String, ModelPricing>,
    raw_model: &str,
) -> Option<ModelPricing> {
    let exact_lower = raw_model.trim().to_ascii_lowercase();
    if exact_lower.is_empty() {
        return None;
    }
    if let Some(p) = table.get(&exact_lower) {
        return Some(p.sanitized());
    }
    let normalized = normalize_model_key(&exact_lower);
    if let Some(p) = table.get(&normalized) {
        return Some(p.sanitized());
    }

    // Longest-prefix match bounded on `-`, `:`, `@`, `.`, or `/` so versioned snapshots like
    // `gpt-4o-mini-2024-07-18` match `gpt-4o-mini` rather than `gpt-4o` (and `gpt-4` never
    // accidentally matches `gpt-40`).
    let mut best: Option<(usize, &ModelPricing)> = None;
    for (key, pricing) in table {
        let norm_key = normalize_model_key(key);
        if norm_key.is_empty() {
            continue;
        }
        for candidate in [&exact_lower, &normalized] {
            if let Some(suffix) = candidate.strip_prefix(norm_key.as_str()) {
                let boundary_ok = suffix.is_empty()
                    || suffix.starts_with('-')
                    || suffix.starts_with(':')
                    || suffix.starts_with('@')
                    || suffix.starts_with('.');
                if boundary_ok && best.is_none_or(|(len, _)| norm_key.len() > len) {
                    best = Some((norm_key.len(), pricing));
                }
            }
        }
    }
    best.map(|(_, p)| p.sanitized())
}

/// Looks up the effective table entry for `model` (user override first, then built-in table),
/// independent of the active provider's Ollama free fallback.
pub fn lookup_table_pricing(
    model: &str,
    overrides: &BTreeMap<String, ModelPricing>,
) -> Option<ModelPricing> {
    if let Some(custom) = lookup_in_table(overrides, model) {
        return Some(custom);
    }
    let defaults = default_model_pricing_table();
    lookup_in_table(&defaults, model)
}

/// Resolves effective [`ModelPricing`] for `(provider, model)` consulting user overrides first,
/// local Ollama free policy second, and built-in defaults third.
///
/// Returns `None` for unknown cloud/custom models without user overrides so the UI gracefully
/// displays token counts without a fabricated price.
pub fn resolve_model_pricing(
    provider: AiProviderKind,
    model: &str,
    overrides: &BTreeMap<String, ModelPricing>,
) -> Option<ModelPricing> {
    if let Some(custom) = lookup_in_table(overrides, model) {
        return Some(custom);
    }
    if provider == AiProviderKind::Ollama {
        return Some(ModelPricing::free());
    }
    let defaults = default_model_pricing_table();
    lookup_in_table(&defaults, model)
}

/// Computes estimated USD cost for a single [`StreamUsage`] under `pricing`.
///
/// Accounts for cached input token discounts (when `cached_input` and `cached_input_per_million`
/// are available) and Gemini-style separate `thoughtsTokenCount` (billed at output rate when
/// `input + output + reasoning == total`).
pub fn estimate_usage_cost(usage: &StreamUsage, pricing: &ModelPricing) -> Option<f64> {
    if usage.is_empty() {
        return None;
    }
    let pricing = pricing.sanitized();
    if pricing.is_free() {
        return Some(0.0);
    }
    if usage.input.is_none() && usage.output.is_none() {
        let total = usage.total?;
        if (pricing.input_per_million - pricing.output_per_million).abs() < f64::EPSILON {
            return Some((total as f64) * pricing.input_per_million / 1_000_000.0);
        }
        return None;
    }

    let input = usage.input.unwrap_or(0);
    let output = usage.output.unwrap_or(0);
    let cached = usage.cached_input.unwrap_or(0).min(input);
    let uncached_input = input.saturating_sub(cached);
    let cached_rate = pricing
        .cached_input_rate
        .unwrap_or(pricing.input_per_million);

    let billable_output = match (usage.reasoning, usage.total) {
        (Some(reasoning), Some(total))
            if input.saturating_add(output).saturating_add(reasoning) == total =>
        {
            output.saturating_add(reasoning)
        }
        _ => output,
    };

    let usd = ((uncached_input as f64) * pricing.input_per_million
        + (cached as f64) * cached_rate
        + (billable_output as f64) * pricing.output_per_million)
        / 1_000_000.0;
    Some(usd.max(0.0))
}

/// Per-message token usage & estimated USD cost captured on AI response completion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MessageUsageRecord {
    pub provider: AiProviderKind,
    pub model: String,
    pub usage: StreamUsage,
    /// Estimated USD cost (`None` when the model has no known pricing).
    pub estimated_cost_usd: Option<f64>,
}

/// Per-session cumulative token usage & estimated USD cost tracker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUsageTracker {
    pub request_count: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_reasoning_tokens: u64,
    pub total_cached_input_tokens: u64,
    pub total_tokens: u64,
    /// Sum of estimated USD costs across requests whose models had known pricing.
    pub estimated_cost_usd: f64,
    /// Count of requests with known pricing included in `estimated_cost_usd`.
    pub priced_request_count: u64,
    /// Count of requests whose models had no pricing data.
    pub unpriced_request_count: u64,
    /// Most recent completed request's per-message usage record.
    pub last_message: Option<MessageUsageRecord>,
}

impl SessionUsageTracker {
    /// Records one completed request's usage into both `last_message` and session totals.
    pub fn record(
        &mut self,
        provider: AiProviderKind,
        model: &str,
        usage: &StreamUsage,
        overrides: &BTreeMap<String, ModelPricing>,
    ) -> MessageUsageRecord {
        let pricing = resolve_model_pricing(provider, model, overrides);
        let cost = pricing.as_ref().and_then(|p| estimate_usage_cost(usage, p));

        let input = usage.input.unwrap_or(0);
        let output = usage.output.unwrap_or(0);
        let reasoning = usage.reasoning.unwrap_or(0);
        let cached = usage.cached_input.unwrap_or(0);
        let total = usage.total.unwrap_or_else(|| input.saturating_add(output));

        self.request_count = self.request_count.saturating_add(1);
        self.total_input_tokens = self.total_input_tokens.saturating_add(input);
        self.total_output_tokens = self.total_output_tokens.saturating_add(output);
        self.total_reasoning_tokens = self.total_reasoning_tokens.saturating_add(reasoning);
        self.total_cached_input_tokens = self.total_cached_input_tokens.saturating_add(cached);
        self.total_tokens = self.total_tokens.saturating_add(total);

        if let Some(usd) = cost {
            self.estimated_cost_usd += usd;
            self.priced_request_count = self.priced_request_count.saturating_add(1);
        } else {
            self.unpriced_request_count = self.unpriced_request_count.saturating_add(1);
        }

        let rec = MessageUsageRecord {
            provider,
            model: model.to_string(),
            usage: usage.clone(),
            estimated_cost_usd: cost,
        };
        self.last_message = Some(rec.clone());
        rec
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[inline]
    pub const fn has_usage(&self) -> bool {
        self.request_count > 0 || self.total_tokens > 0
    }

    #[inline]
    pub fn display_cost_usd(&self) -> Option<f64> {
        (self.priced_request_count > 0).then_some(self.estimated_cost_usd)
    }

    #[inline]
    pub const fn has_partial_pricing(&self) -> bool {
        self.priced_request_count > 0 && self.unpriced_request_count > 0
    }
}

/// Formats a token count compactly (`340`, `1.2k`, `12.4k`, `1.25M`).
pub fn format_token_count(count: u64) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    if count < 1_000_000 {
        if count >= 99_950 {
            let whole_k = count.saturating_add(500) / 1_000;
            return format!("{whole_k}k");
        }
        let k = (count as f64) / 1_000.0;
        let rounded = (k * 10.0).round() / 10.0;
        let s = format!("{rounded:.1}");
        let trimmed = s.strip_suffix(".0").unwrap_or(&s);
        return format!("{trimmed}k");
    }
    let m = (count as f64) / 1_000_000.0;
    let s = format!("{m:.2}");
    let trimmed = s
        .strip_suffix("00")
        .and_then(|x| x.strip_suffix('.'))
        .unwrap_or(&s);
    format!("{trimmed}M")
}

/// Formats an estimated USD cost compactly (`$0.00`, `<$0.0001`, `~$0.0042`, `~$0.042`, `~$1.25`).
pub fn format_usd_cost(usd: f64) -> String {
    if !usd.is_finite() || usd <= 0.0 {
        return "$0.00".to_string();
    }
    if usd < 0.0001 {
        return "<$0.0001".to_string();
    }
    if usd < 0.01 {
        return format!("~${usd:.4}");
    }
    if usd < 1.0 {
        return format!("~${usd:.3}");
    }
    format!("~${usd:.2}")
}

/// Formats a compact price pair for the Preferences pricing table (`$0.15 / $0.60`).
pub fn format_rate_pair(pricing: &ModelPricing) -> String {
    let fmt_one = |v: f64| -> String {
        let s = format!("{v:.4}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.contains('.') {
            format!("${trimmed}")
        } else {
            format!("${v:.2}")
        }
    };
    format!(
        "{} / {}",
        fmt_one(pricing.input_per_million),
        fmt_one(pricing.output_per_million)
    )
}

/// Typed validation errors returned by [`parse_price_input`], mapped to bilingual UI strings via
/// [`format_price_input_error`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PriceInputError {
    Empty,
    InvalidNumber(String),
    Negative,
    TooHigh,
}

/// Formats a [`PriceInputError`] into the active bilingual (`en` / `zh-CN`) translation string.
pub fn format_price_input_error(err: &PriceInputError) -> String {
    let i18n = pawsh_core::global_i18n();
    match err {
        PriceInputError::Empty => i18n.msg(AiKey::PricingEmptyPriceError).into_owned(),
        PriceInputError::InvalidNumber(raw) => i18n.fmt(AiKey::pricing_invalid_price_error(raw)),
        PriceInputError::Negative => i18n.msg(AiKey::PricingNegativePriceError).into_owned(),
        PriceInputError::TooHigh => {
            let max_str = format!("{MAX_PRICE_PER_MILLION_USD:.0}");
            i18n.fmt(AiKey::pricing_too_high_price_error(&max_str))
        }
    }
}

/// Parses a user-entered non-negative USD/1M rate string (accepts optional leading `$`).
pub fn parse_price_input(raw: &str) -> Result<f64, PriceInputError> {
    let trimmed = raw.trim().trim_start_matches('$').trim();
    if trimmed.is_empty() {
        return Err(PriceInputError::Empty);
    }
    let val: f64 = trimmed
        .parse()
        .map_err(|_| PriceInputError::InvalidNumber(trimmed.to_string()))?;
    if !val.is_finite() || val < 0.0 {
        return Err(PriceInputError::Negative);
    }
    if val > MAX_PRICE_PER_MILLION_USD {
        return Err(PriceInputError::TooHigh);
    }
    Ok(sanitize_rate(val))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates_token_costs_accurately_for_standard_cached_reasoning_and_ollama_models() {
        let overrides = BTreeMap::new();

        // Standard OpenAI gpt-4o-mini ($0.15 / $0.60 per 1M)
        let p = resolve_model_pricing(AiProviderKind::OpenAi, "gpt-4o-mini-2024-07-18", &overrides)
            .expect("gpt-4o-mini snapshot resolves to gpt-4o-mini");
        assert!((p.input_per_million - 0.15).abs() < 1e-9);
        assert!((p.output_per_million - 0.60).abs() < 1e-9);

        let usage = StreamUsage {
            input: Some(1_000_000),
            output: Some(500_000),
            reasoning: None,
            cached_input: None,
            total: Some(1_500_000),
        };
        let cost = estimate_usage_cost(&usage, &p).expect("cost");
        assert!((cost - 0.45).abs() < 1e-9);

        // Cached input tokens discounted properly (gpt-4o-mini cached = $0.075/1M)
        let cached_usage = StreamUsage {
            input: Some(1_000_000),
            output: Some(0),
            reasoning: None,
            cached_input: Some(400_000),
            total: Some(1_000_000),
        };
        let cached_cost = estimate_usage_cost(&cached_usage, &p).expect("cached cost");
        // 600k * 0.15 + 400k * 0.075 = 0.09 + 0.03 = 0.12
        assert!((cached_cost - 0.12).abs() < 1e-9);

        // Gemini separate thoughtsTokenCount billed at output rate (prompt + candidates + thoughts == total)
        let gem_p = resolve_model_pricing(
            AiProviderKind::Gemini,
            "models/gemini-2.5-flash",
            &overrides,
        )
        .expect("gemini pricing");
        let gem_usage = StreamUsage {
            input: Some(100_000),
            output: Some(20_000),
            reasoning: Some(30_000),
            cached_input: None,
            total: Some(150_000),
        };
        let gem_cost = estimate_usage_cost(&gem_usage, &gem_p).expect("gemini cost");
        // 100k * 0.30 + (20k + 30k) * 2.50 = 0.03 + 0.125 = 0.155
        assert!((gem_cost - 0.155).abs() < 1e-9);

        // Local Ollama defaults to $0.00
        let ollama_p = resolve_model_pricing(AiProviderKind::Ollama, "llama3.2:latest", &overrides)
            .expect("ollama free pricing");
        assert!(ollama_p.is_free());
        let ollama_cost = estimate_usage_cost(&usage, &ollama_p).expect("ollama cost");
        assert!((ollama_cost - 0.0).abs() < 1e-9);
        assert_eq!(format_usd_cost(ollama_cost), "$0.00");
    }

    #[test]
    fn user_price_overrides_take_precedence_and_unknown_models_degrade_gracefully() {
        let mut overrides = BTreeMap::new();

        // Unknown custom model -> None (tokens only, no price)
        assert!(
            resolve_model_pricing(
                AiProviderKind::OpenAiCompatible,
                "my-private-finetune-v3",
                &overrides
            )
            .is_none()
        );

        // Add user override for custom model and override built-in gpt-4o-mini
        overrides.insert(
            "my-private-finetune-v3".to_string(),
            ModelPricing::new(1.5, 4.5),
        );
        overrides.insert("gpt-4o-mini".to_string(), ModelPricing::new(0.5, 2.0));

        let custom = resolve_model_pricing(
            AiProviderKind::OpenAiCompatible,
            "my-private-finetune-v3",
            &overrides,
        )
        .expect("custom override");
        assert!((custom.input_per_million - 1.5).abs() < 1e-9);
        assert!((custom.output_per_million - 4.5).abs() < 1e-9);

        let overridden = resolve_model_pricing(AiProviderKind::OpenAi, "gpt-4o-mini", &overrides)
            .expect("overridden built-in");
        assert!((overridden.input_per_million - 0.5).abs() < 1e-9);
        assert!((overridden.output_per_million - 2.0).abs() < 1e-9);

        // Longest-prefix guard: `gpt-4` override must NOT match `gpt-40`
        overrides.insert("gpt-4".to_string(), ModelPricing::new(30.0, 60.0));
        assert!(resolve_model_pricing(AiProviderKind::OpenAi, "gpt-40", &overrides).is_none());
    }

    #[test]
    fn session_tracker_accumulates_mixed_priced_and_unpriced_messages_cleanly() {
        let overrides = BTreeMap::new();
        let mut tracker = SessionUsageTracker::default();
        assert!(!tracker.has_usage());

        let m1 = tracker.record(
            AiProviderKind::Anthropic,
            "claude-sonnet-4-20250514",
            &StreamUsage {
                input: Some(1_200),
                output: Some(340),
                reasoning: None,
                cached_input: None,
                total: Some(1_540),
            },
            &overrides,
        );
        // 1200 * 3/1e6 + 340 * 15/1e6 = 0.0036 + 0.0051 = 0.0087
        let m1_cost = m1.estimated_cost_usd.expect("sonnet priced");
        assert!((m1_cost - 0.0087).abs() < 1e-9);
        assert_eq!(format_token_count(1_200), "1.2k");
        assert_eq!(format_token_count(340), "340");
        assert_eq!(format_usd_cost(m1_cost), "~$0.0087");

        // Second request uses unknown custom model -> tokens accumulate, price is None
        let m2 = tracker.record(
            AiProviderKind::OpenAiCompatible,
            "corp-internal-llm",
            &StreamUsage {
                input: Some(500),
                output: Some(100),
                reasoning: None,
                cached_input: None,
                total: Some(600),
            },
            &overrides,
        );
        assert!(m2.estimated_cost_usd.is_none());
        assert_eq!(tracker.request_count, 2);
        assert_eq!(tracker.total_input_tokens, 1_700);
        assert_eq!(tracker.total_output_tokens, 440);
        assert_eq!(tracker.total_tokens, 2_140);
        assert!(tracker.has_partial_pricing());
        assert!((tracker.display_cost_usd().expect("partial cost") - 0.0087).abs() < 1e-9);

        tracker.reset();
        assert!(!tracker.has_usage());
        assert!(tracker.last_message.is_none());
    }

    #[test]
    fn formats_tokens_and_usd_costs_compactly() {
        assert_eq!(format_token_count(0), "0");
        assert_eq!(format_token_count(999), "999");
        assert_eq!(format_token_count(1_000), "1k");
        assert_eq!(format_token_count(1_240), "1.2k");
        assert_eq!(format_token_count(125_400), "125k");
        assert_eq!(format_token_count(1_250_000), "1.25M");

        assert_eq!(format_usd_cost(0.0), "$0.00");
        assert_eq!(format_usd_cost(0.00004), "<$0.0001");
        assert_eq!(format_usd_cost(0.0042), "~$0.0042");
        assert_eq!(format_usd_cost(0.042), "~$0.042");
        assert_eq!(format_usd_cost(1.256), "~$1.26");
    }

    #[test]
    fn price_input_validation_errors_localize_in_en_and_zh_cn() {
        use pawsh_core::{Locale, PluginId};

        let i18n = pawsh_core::global_i18n();
        i18n.register_bundles(&PluginId::from(crate::PLUGIN_ID), crate::i18n::BUNDLES);

        assert_eq!(parse_price_input("  "), Err(PriceInputError::Empty));
        assert_eq!(
            parse_price_input("abc"),
            Err(PriceInputError::InvalidNumber("abc".to_string()))
        );
        assert_eq!(parse_price_input("-1.5"), Err(PriceInputError::Negative));
        assert_eq!(parse_price_input("999999"), Err(PriceInputError::TooHigh));
        assert_eq!(parse_price_input(" $0.15 "), Ok(0.15));

        let cases = [
            PriceInputError::Empty,
            PriceInputError::InvalidNumber("abc".to_string()),
            PriceInputError::Negative,
            PriceInputError::TooHigh,
        ];
        i18n.set_locale(Locale::En);
        let en_msgs: Vec<String> = cases.iter().map(format_price_input_error).collect();
        assert!(en_msgs[0].contains("numeric USD"));
        assert!(en_msgs[1].contains("abc"));
        assert!(en_msgs[2].contains("non-negative"));
        assert!(en_msgs[3].contains("10000"));

        i18n.set_locale(Locale::ZhCn);
        let zh_msgs: Vec<String> = cases.iter().map(format_price_input_error).collect();
        assert!(zh_msgs[0].contains("美元数字"));
        assert!(zh_msgs[1].contains("abc") && zh_msgs[1].contains("无效价格"));
        assert!(zh_msgs[2].contains("非负数"));
        assert!(zh_msgs[3].contains("10000") && zh_msgs[3].contains("不能超过"));

        i18n.set_locale(Locale::En);
    }
}
