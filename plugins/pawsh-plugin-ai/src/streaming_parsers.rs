//! Pure, bounded incremental SSE / NDJSON framing and provider-specific chunk decoders for all
//! 5 BYOK providers (`OpenAI`, `Anthropic`, `Gemini`, `OpenAI-Compatible`, `Ollama`).
//!
//! Design invariants:
//! - Byte-level line framing (`Utf8LineDecoder`) preserves split multi-byte UTF-8 sequences and
//!   split `\r\n` boundaries across arbitrary TCP chunks with zero replacement-char corruption.
//! - Strict line-size and SSE-event-size caps reject untrusted or runaway streams immediately.
//! - Structured reasoning channels (`reasoning_content`, `reasoning`, Anthropic `thinking_delta`,
//!   Gemini `thought: true`, Ollama `message.thinking`) emit strictly as [`StreamDelta::Reasoning`]
//!   and NEVER leak into visible command text.

use crate::config::AiProviderKind;
use crate::providers::{AiError, extract_error_detail};
use crate::streaming::{StreamDelta, StreamEvent, StreamLimits, StreamUsage};
use serde_json::Value;

/// Byte-level bounded incremental UTF-8 line decoder handling `\n`, `\r\n`, and bare `\r`
/// across arbitrary TCP chunk boundaries without splitting multi-byte UTF-8 codepoints.
#[derive(Debug)]
pub struct Utf8LineDecoder {
    buf: Vec<u8>,
    max_line_bytes: usize,
    saw_cr: bool,
    first_line: bool,
}

impl Utf8LineDecoder {
    pub fn new(max_line_bytes: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_line_bytes: max_line_bytes.max(128),
            saw_cr: false,
            first_line: true,
        }
    }

    /// Feeds raw bytes from the network and returns all newly completed lines.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<String>, AiError> {
        let mut lines = Vec::new();
        let mut idx = 0usize;

        while idx < chunk.len() {
            if self.saw_cr {
                self.saw_cr = false;
                if chunk[idx] == b'\n' {
                    idx += 1;
                    continue;
                }
            }

            let rem = &chunk[idx..];
            let delim_pos = rem.iter().position(|&b| b == b'\n' || b == b'\r');
            if let Some(rel) = delim_pos {
                let segment = &rem[..rel];
                self.append_bounded(segment)?;
                let line = self.take_decoded_line();
                lines.push(line);
                if rem[rel] == b'\r' {
                    self.saw_cr = true;
                }
                idx += rel + 1;
            } else {
                self.append_bounded(rem)?;
                break;
            }
        }

        Ok(lines)
    }

    /// Flushes any trailing partial line at EOF (e.g. final NDJSON line without trailing `\n`).
    pub fn finish(&mut self) -> Option<String> {
        self.saw_cr = false;
        if self.buf.is_empty() {
            return None;
        }
        Some(self.take_decoded_line())
    }

    fn append_bounded(&mut self, segment: &[u8]) -> Result<(), AiError> {
        if self.buf.len().saturating_add(segment.len()) > self.max_line_bytes {
            return Err(AiError::StreamLimitExceeded(format!(
                "stream line exceeded limit of {} bytes",
                self.max_line_bytes
            )));
        }
        self.buf.extend_from_slice(segment);
        Ok(())
    }

    fn take_decoded_line(&mut self) -> String {
        let raw = std::mem::take(&mut self.buf);
        let mut line = match String::from_utf8(raw) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        if self.first_line {
            self.first_line = false;
            if let Some(stripped) = line.strip_prefix('\u{FEFF}') {
                line = stripped.to_string();
            }
        }
        line
    }
}

/// One assembled Server-Sent Events (SSE) frame separated by a blank line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseFrame {
    pub event: Option<String>,
    pub data: String,
}

/// Bounded incremental SSE frame decoder built atop [`Utf8LineDecoder`].
#[derive(Debug)]
pub struct SseEventDecoder {
    lines: Utf8LineDecoder,
    max_event_bytes: usize,
    current_event: Option<String>,
    data_lines: Vec<String>,
    data_bytes: usize,
}

impl SseEventDecoder {
    pub fn new(limits: StreamLimits) -> Self {
        Self {
            lines: Utf8LineDecoder::new(limits.line),
            max_event_bytes: limits.event.max(256),
            current_event: None,
            data_lines: Vec::new(),
            data_bytes: 0,
        }
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<SseFrame>, AiError> {
        let mut frames = Vec::new();
        for line in self.lines.push_bytes(chunk)? {
            if let Some(frame) = self.feed_line(&line)? {
                frames.push(frame);
            }
        }
        Ok(frames)
    }

    pub fn finish(&mut self) -> Result<Vec<SseFrame>, AiError> {
        let mut frames = Vec::new();
        if let Some(last_line) = self.lines.finish()
            && let Some(frame) = self.feed_line(&last_line)?
        {
            frames.push(frame);
        }
        if let Some(frame) = self.flush_frame() {
            frames.push(frame);
        }
        Ok(frames)
    }

    fn feed_line(&mut self, line: &str) -> Result<Option<SseFrame>, AiError> {
        if line.is_empty() {
            return Ok(self.flush_frame());
        }
        if line.starts_with(':') {
            // SSE keep-alive comment (e.g. `: ping` or `: OPENROUTER PROCESSING`).
            return Ok(None);
        }
        let (field, raw_val) = match line.split_once(':') {
            Some((k, v)) => (k, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.current_event = Some(raw_val.trim().to_string());
            }
            "data" => {
                let extra = raw_val
                    .len()
                    .saturating_add(usize::from(!self.data_lines.is_empty()));
                if self.data_bytes.saturating_add(extra) > self.max_event_bytes {
                    return Err(AiError::StreamLimitExceeded(format!(
                        "SSE event payload exceeded limit of {} bytes",
                        self.max_event_bytes
                    )));
                }
                self.data_bytes = self.data_bytes.saturating_add(extra);
                self.data_lines.push(raw_val.to_string());
            }
            _ => {
                // Ignore standard `id` / `retry` or unknown SSE metadata fields cleanly.
            }
        }
        Ok(None)
    }

    fn flush_frame(&mut self) -> Option<SseFrame> {
        if self.data_lines.is_empty() && self.current_event.is_none() {
            return None;
        }
        let event = self.current_event.take();
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        self.data_bytes = 0;
        if data.is_empty() && event.is_none() {
            return None;
        }
        Some(SseFrame { event, data })
    }
}

/// Stateful provider-specific streaming decoder transforming raw network byte chunks into
/// normalized [`StreamEvent`] items for all 5 BYOK providers.
#[derive(Debug)]
pub struct ProviderStreamDecoder {
    provider: AiProviderKind,
    framing: ProviderFraming,
    last_finish_reason: Option<String>,
    done_emitted: bool,
    /// Preserves Anthropic `message_start` uncached input token counts so a later `message_delta`
    /// carrying `cache_read_input_tokens` without repeating `input_tokens` never clobbers `input`.
    anthropic_base_input: Option<u64>,
    anthropic_cache_create: u64,
    anthropic_cache_read: Option<u64>,
}

#[derive(Debug)]
enum ProviderFraming {
    Sse(SseEventDecoder),
    Ndjson(Utf8LineDecoder),
}

impl ProviderStreamDecoder {
    pub fn new(provider: AiProviderKind, limits: StreamLimits) -> Self {
        let framing = match provider {
            AiProviderKind::Ollama => ProviderFraming::Ndjson(Utf8LineDecoder::new(limits.line)),
            AiProviderKind::OpenAi
            | AiProviderKind::Anthropic
            | AiProviderKind::Gemini
            | AiProviderKind::OpenAiCompatible => {
                ProviderFraming::Sse(SseEventDecoder::new(limits))
            }
        };
        Self {
            provider,
            framing,
            last_finish_reason: None,
            done_emitted: false,
            anthropic_base_input: None,
            anthropic_cache_create: 0,
            anthropic_cache_read: None,
        }
    }

    /// Feeds raw network bytes and produces zero or more normalized [`StreamEvent`] items.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<StreamEvent>, AiError> {
        let mut events = Vec::new();
        match &mut self.framing {
            ProviderFraming::Sse(sse) => {
                let frames = sse.push_bytes(chunk)?;
                for frame in &frames {
                    self.decode_sse_frame(frame, &mut events)?;
                }
            }
            ProviderFraming::Ndjson(lines) => {
                let completed = lines.push_bytes(chunk)?;
                for line in completed {
                    self.decode_ollama_line(&line, &mut events)?;
                }
            }
        }
        Ok(events)
    }

    /// Flushes remaining buffered bytes at EOF and ensures a terminal [`StreamEvent::Done`]
    /// is emitted if the provider closed cleanly without an explicit terminator frame.
    pub fn finish(&mut self) -> Result<Vec<StreamEvent>, AiError> {
        let mut events = Vec::new();
        match &mut self.framing {
            ProviderFraming::Sse(sse) => {
                let frames = sse.finish()?;
                for frame in &frames {
                    self.decode_sse_frame(frame, &mut events)?;
                }
            }
            ProviderFraming::Ndjson(lines) => {
                if let Some(last) = lines.finish() {
                    self.decode_ollama_line(&last, &mut events)?;
                }
            }
        }
        if !self.done_emitted {
            self.done_emitted = true;
            events.push(StreamEvent::Done {
                finish_reason: self.last_finish_reason.take(),
            });
        }
        Ok(events)
    }

    fn decode_sse_frame(
        &mut self,
        frame: &SseFrame,
        out: &mut Vec<StreamEvent>,
    ) -> Result<(), AiError> {
        let data = frame.data.trim();
        if data.is_empty() {
            return Ok(());
        }
        if data == "[DONE]" {
            if !self.done_emitted {
                self.done_emitted = true;
                out.push(StreamEvent::Done {
                    finish_reason: self.last_finish_reason.take(),
                });
            }
            return Ok(());
        }

        let json: Value = serde_json::from_str(data).map_err(|e| {
            AiError::InvalidResponse(format!(
                "malformed {} SSE JSON chunk: {e}",
                self.provider.slug()
            ))
        })?;

        match self.provider {
            AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
                self.decode_openai_chunk(&json, out);
            }
            AiProviderKind::Anthropic => {
                self.decode_anthropic_chunk(frame.event.as_deref(), &json, out);
            }
            AiProviderKind::Gemini => {
                self.decode_gemini_chunk(&json, out);
            }
            AiProviderKind::Ollama => {
                self.decode_ollama_json(&json, out);
            }
        }
        Ok(())
    }

    fn decode_openai_chunk(&mut self, json: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(err_val) = json.get("error").filter(|v| !v.is_null()) {
            let detail = extract_json_error_detail(err_val);
            out.push(StreamEvent::Error(AiError::InvalidResponse(detail)));
            return;
        }

        if let Some(usage) = parse_openai_usage(json.get("usage")) {
            out.push(StreamEvent::Usage(usage));
        }

        let Some(choice) = json.pointer("/choices/0") else {
            return;
        };

        if let Some(delta) = choice.get("delta") {
            // Structured reasoning channels (`reasoning_content` / `reasoning`) stay strictly
            // separated from visible content.
            for key in ["reasoning_content", "reasoning"] {
                if let Some(r) = delta.get(key).and_then(Value::as_str)
                    && !r.is_empty()
                {
                    out.push(StreamEvent::Delta(StreamDelta::Reasoning(r.to_string())));
                }
            }

            if let Some(content) = delta.get("content") {
                if let Some(text) = content.as_str() {
                    if !text.is_empty() {
                        out.push(StreamEvent::Delta(StreamDelta::Text(text.to_string())));
                    }
                } else if let Some(parts) = content.as_array() {
                    for part in parts {
                        let ty = part.get("type").and_then(Value::as_str);
                        if matches!(ty, Some("thinking" | "reasoning")) {
                            if let Some(t) = part
                                .get("thinking")
                                .or_else(|| part.get("text"))
                                .and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                out.push(StreamEvent::Delta(StreamDelta::Reasoning(t.to_string())));
                            }
                        } else if let Some(t) = part
                            .as_str()
                            .or_else(|| part.get("text").and_then(Value::as_str))
                            && !t.is_empty()
                        {
                            out.push(StreamEvent::Delta(StreamDelta::Text(t.to_string())));
                        }
                    }
                }
            }
        } else if let Some(text) = choice.get("text").and_then(Value::as_str)
            && !text.is_empty()
        {
            out.push(StreamEvent::Delta(StreamDelta::Text(text.to_string())));
        }

        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str)
            && !reason.is_empty()
        {
            self.last_finish_reason = Some(reason.to_string());
        }
    }

    fn decode_anthropic_chunk(
        &mut self,
        sse_event: Option<&str>,
        json: &Value,
        out: &mut Vec<StreamEvent>,
    ) {
        let event_kind = json
            .get("type")
            .and_then(Value::as_str)
            .or(sse_event)
            .unwrap_or("");

        match event_kind {
            "message_start" => {
                if let Some(u) = json.pointer("/message/usage") {
                    if let Some(i) = u.get("input_tokens").and_then(Value::as_u64) {
                        self.anthropic_base_input = Some(i);
                    }
                    if let Some(cc) = u.get("cache_creation_input_tokens").and_then(Value::as_u64) {
                        self.anthropic_cache_create = cc;
                    }
                    if let Some(cr) = u.get("cache_read_input_tokens").and_then(Value::as_u64) {
                        self.anthropic_cache_read = Some(cr);
                    }
                    if let Some(usage) = parse_anthropic_usage(Some(u)) {
                        out.push(StreamEvent::Usage(usage));
                    }
                }
            }
            "content_block_start" => {
                if let Some(block) = json.get("content_block") {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                out.push(StreamEvent::Delta(StreamDelta::Text(text.to_string())));
                            }
                        }
                        Some("thinking") => {
                            if let Some(thinking) = block.get("thinking").and_then(Value::as_str)
                                && !thinking.is_empty()
                            {
                                out.push(StreamEvent::Delta(StreamDelta::Reasoning(
                                    thinking.to_string(),
                                )));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_delta" => {
                if let Some(delta) = json.get("delta") {
                    match delta.get("type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str)
                                && !text.is_empty()
                            {
                                out.push(StreamEvent::Delta(StreamDelta::Text(text.to_string())));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(thinking) = delta.get("thinking").and_then(Value::as_str)
                                && !thinking.is_empty()
                            {
                                out.push(StreamEvent::Delta(StreamDelta::Reasoning(
                                    thinking.to_string(),
                                )));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(stop_reason) =
                    json.pointer("/delta/stop_reason").and_then(Value::as_str)
                    && !stop_reason.is_empty()
                {
                    self.last_finish_reason = Some(stop_reason.to_string());
                }
                if let Some(usage) = self.parse_anthropic_delta_usage(json.get("usage")) {
                    out.push(StreamEvent::Usage(usage));
                }
            }
            "message_stop" => {
                if !self.done_emitted {
                    self.done_emitted = true;
                    out.push(StreamEvent::Done {
                        finish_reason: self.last_finish_reason.take(),
                    });
                }
            }
            "error" => {
                let err_type = json
                    .pointer("/error/type")
                    .and_then(Value::as_str)
                    .unwrap_or("stream_error");
                let err_msg = json
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Anthropic stream error");
                out.push(StreamEvent::Error(AiError::InvalidResponse(format!(
                    "{err_type}: {err_msg}"
                ))));
            }
            // `content_block_stop`, `ping`, and future Anthropic lifecycle events are no-ops.
            _ => {}
        }
    }

    fn decode_gemini_chunk(&mut self, json: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(err_val) = json.get("error").filter(|v| !v.is_null()) {
            let detail = extract_json_error_detail(err_val);
            out.push(StreamEvent::Error(AiError::InvalidResponse(detail)));
            return;
        }

        if let Some(parts) = json
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                let is_thought = part.get("thought").and_then(Value::as_bool) == Some(true);
                if let Some(text) = part.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    if is_thought {
                        out.push(StreamEvent::Delta(StreamDelta::Reasoning(text.to_string())));
                    } else {
                        out.push(StreamEvent::Delta(StreamDelta::Text(text.to_string())));
                    }
                }
            }
        }

        if let Some(reason) = json
            .pointer("/candidates/0/finishReason")
            .or_else(|| json.pointer("/promptFeedback/blockReason"))
            .and_then(Value::as_str)
            && !reason.is_empty()
        {
            self.last_finish_reason = Some(reason.to_string());
        }

        if let Some(usage) = parse_gemini_usage(json.get("usageMetadata")) {
            out.push(StreamEvent::Usage(usage));
        }
    }

    fn parse_anthropic_delta_usage(&mut self, val: Option<&Value>) -> Option<StreamUsage> {
        let u = val?.as_object()?;
        let delta_input = u.get("input_tokens").and_then(Value::as_u64);
        let delta_cache_read = u.get("cache_read_input_tokens").and_then(Value::as_u64);
        let delta_cache_create = u.get("cache_creation_input_tokens").and_then(Value::as_u64);
        let output = u.get("output_tokens").and_then(Value::as_u64);

        if let Some(i) = delta_input {
            self.anthropic_base_input = Some(i);
        }
        if let Some(cc) = delta_cache_create {
            self.anthropic_cache_create = cc;
        }
        if let Some(cr) = delta_cache_read {
            self.anthropic_cache_read = Some(cr);
        }

        let has_any_input_update =
            delta_input.is_some() || delta_cache_read.is_some() || delta_cache_create.is_some();
        let total_input = if has_any_input_update {
            let base = self.anthropic_base_input.unwrap_or(0);
            let cr = self.anthropic_cache_read.unwrap_or(0);
            let sum = base
                .saturating_add(cr)
                .saturating_add(self.anthropic_cache_create);
            Some(sum)
        } else {
            None
        };
        let total = match (total_input, output) {
            (Some(i), Some(o)) => Some(i.saturating_add(o)),
            _ => None,
        };
        let usage = StreamUsage {
            input: total_input,
            output,
            reasoning: None,
            cached_input: delta_cache_read,
            total,
        };
        (!usage.is_empty()).then_some(usage)
    }

    fn decode_ollama_line(
        &mut self,
        line: &str,
        out: &mut Vec<StreamEvent>,
    ) -> Result<(), AiError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let json: Value = serde_json::from_str(trimmed)
            .map_err(|e| AiError::InvalidResponse(format!("malformed ollama NDJSON line: {e}")))?;
        self.decode_ollama_json(&json, out);
        Ok(())
    }

    fn decode_ollama_json(&mut self, json: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(err_val) = json.get("error").filter(|v| !v.is_null()) {
            let detail = extract_json_error_detail(err_val);
            if !detail.is_empty() {
                out.push(StreamEvent::Error(AiError::InvalidResponse(detail)));
                return;
            }
        }

        if let Some(thinking) = json.pointer("/message/thinking").and_then(Value::as_str)
            && !thinking.is_empty()
        {
            out.push(StreamEvent::Delta(StreamDelta::Reasoning(
                thinking.to_string(),
            )));
        }

        if let Some(content) = json
            .pointer("/message/content")
            .and_then(Value::as_str)
            .or_else(|| json.get("response").and_then(Value::as_str))
            && !content.is_empty()
        {
            out.push(StreamEvent::Delta(StreamDelta::Text(content.to_string())));
        }

        if let Some(reason) = json.get("done_reason").and_then(Value::as_str)
            && !reason.is_empty()
        {
            self.last_finish_reason = Some(reason.to_string());
        }

        if let Some(usage) = parse_ollama_usage(json) {
            out.push(StreamEvent::Usage(usage));
        }

        if json.get("done").and_then(Value::as_bool) == Some(true) && !self.done_emitted {
            self.done_emitted = true;
            out.push(StreamEvent::Done {
                finish_reason: self.last_finish_reason.take(),
            });
        }
    }
}

/// Parses a non-SSE `application/json` response body into normalized [`StreamEvent`] items
/// (fallback for OpenAI-compatible proxies or providers that ignore `"stream": true`).
///
/// Strictly separates structured reasoning fields (`reasoning_content`, `reasoning`, Anthropic
/// `thinking` blocks, Gemini `thought: true`) from visible text!
pub fn parse_non_sse_json_fallback(
    provider: AiProviderKind,
    raw_body: &str,
) -> Result<Vec<StreamEvent>, AiError> {
    let json: Value = serde_json::from_str(raw_body).map_err(|e| {
        AiError::InvalidResponse(format!(
            "malformed {} JSON fallback response: {e}",
            provider.slug()
        ))
    })?;

    if let Some(err_val) = json.get("error").filter(|v| !v.is_null()) {
        return Err(AiError::InvalidResponse(extract_json_error_detail(err_val)));
    }

    let mut events = Vec::new();
    let mut finish_reason: Option<String> = None;

    match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            if let Some(msg) = json.pointer("/choices/0/message") {
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(r) = msg.get(key).and_then(Value::as_str)
                        && !r.is_empty()
                    {
                        events.push(StreamEvent::Delta(StreamDelta::Reasoning(r.to_string())));
                    }
                }
                if let Some(content) = msg.get("content") {
                    if let Some(s) = content.as_str() {
                        if !s.is_empty() {
                            events.push(StreamEvent::Delta(StreamDelta::Text(s.to_string())));
                        }
                    } else if let Some(parts) = content.as_array() {
                        for part in parts {
                            let ty = part.get("type").and_then(Value::as_str);
                            if matches!(ty, Some("thinking" | "reasoning")) {
                                if let Some(t) = part
                                    .get("thinking")
                                    .or_else(|| part.get("text"))
                                    .and_then(Value::as_str)
                                    && !t.is_empty()
                                {
                                    events.push(StreamEvent::Delta(StreamDelta::Reasoning(
                                        t.to_string(),
                                    )));
                                }
                            } else if let Some(t) = part
                                .as_str()
                                .or_else(|| part.get("text").and_then(Value::as_str))
                                && !t.is_empty()
                            {
                                events.push(StreamEvent::Delta(StreamDelta::Text(t.to_string())));
                            }
                        }
                    }
                }
            } else if let Some(t) = json
                .pointer("/choices/0/text")
                .or_else(|| json.pointer("/message/content"))
                .and_then(Value::as_str)
                && !t.is_empty()
            {
                events.push(StreamEvent::Delta(StreamDelta::Text(t.to_string())));
            }
            if let Some(r) = json
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
            {
                finish_reason = Some(r.to_string());
            }
            if let Some(usage) = parse_openai_usage(json.get("usage")) {
                events.push(StreamEvent::Usage(usage));
            }
        }
        AiProviderKind::Anthropic => {
            if let Some(blocks) = json.get("content").and_then(Value::as_array) {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("thinking") => {
                            if let Some(t) = block.get("thinking").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                events.push(StreamEvent::Delta(StreamDelta::Reasoning(
                                    t.to_string(),
                                )));
                            }
                        }
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(Value::as_str)
                                && !t.is_empty()
                            {
                                events.push(StreamEvent::Delta(StreamDelta::Text(t.to_string())));
                            }
                        }
                        _ => {}
                    }
                }
            }
            finish_reason = json
                .get("stop_reason")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if let Some(usage) = parse_anthropic_usage(json.get("usage")) {
                events.push(StreamEvent::Usage(usage));
            }
        }
        AiProviderKind::Gemini => {
            if let Some(parts) = json
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part.get("thought").and_then(Value::as_bool) == Some(true);
                    if let Some(t) = part.get("text").and_then(Value::as_str)
                        && !t.is_empty()
                    {
                        if is_thought {
                            events.push(StreamEvent::Delta(StreamDelta::Reasoning(t.to_string())));
                        } else {
                            events.push(StreamEvent::Delta(StreamDelta::Text(t.to_string())));
                        }
                    }
                }
            }
            finish_reason = json
                .pointer("/candidates/0/finishReason")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if let Some(usage) = parse_gemini_usage(json.get("usageMetadata")) {
                events.push(StreamEvent::Usage(usage));
            }
        }
        AiProviderKind::Ollama => {
            let mut dec =
                ProviderStreamDecoder::new(AiProviderKind::Ollama, StreamLimits::default());
            dec.decode_ollama_json(&json, &mut events);
            return Ok(events);
        }
    }

    events.push(StreamEvent::Done { finish_reason });
    Ok(events)
}

fn extract_json_error_detail(err_val: &Value) -> String {
    if let Some(s) = err_val.as_str().map(str::trim) {
        return s.chars().take(240).collect();
    }
    extract_error_detail(&err_val.to_string())
}

/// Extracts normalized token usage from any non-streaming provider JSON payload.
pub(crate) fn extract_response_usage(
    provider: AiProviderKind,
    json: &Value,
) -> Option<StreamUsage> {
    match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            parse_openai_usage(json.get("usage"))
        }
        AiProviderKind::Anthropic => parse_anthropic_usage(json.get("usage")),
        AiProviderKind::Gemini => parse_gemini_usage(json.get("usageMetadata")),
        AiProviderKind::Ollama => parse_ollama_usage(json),
    }
}

fn parse_openai_usage(val: Option<&Value>) -> Option<StreamUsage> {
    let u = val?.as_object()?;
    let usage = StreamUsage {
        input: u.get("prompt_tokens").and_then(Value::as_u64),
        output: u.get("completion_tokens").and_then(Value::as_u64),
        reasoning: u
            .get("completion_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_u64),
        cached_input: u
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64),
        total: u.get("total_tokens").and_then(Value::as_u64),
    };
    (!usage.is_empty()).then_some(usage)
}

fn parse_anthropic_usage(val: Option<&Value>) -> Option<StreamUsage> {
    let u = val?.as_object()?;
    let base_input = u.get("input_tokens").and_then(Value::as_u64);
    let cache_read = u.get("cache_read_input_tokens").and_then(Value::as_u64);
    let cache_create = u
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    // Normalize Anthropic's disjoint `input_tokens` + `cache_read_input_tokens` so `cached_input <= input`
    // holds uniformly across all 5 providers.
    let total_input = match (base_input, cache_read) {
        (Some(i), Some(c)) => Some(i.saturating_add(c).saturating_add(cache_create)),
        (Some(i), None) => Some(i.saturating_add(cache_create)),
        (None, Some(c)) => Some(c.saturating_add(cache_create)),
        (None, None) => (cache_create > 0).then_some(cache_create),
    };
    let output = u.get("output_tokens").and_then(Value::as_u64);
    let total = match (total_input, output) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        _ => None,
    };
    let usage = StreamUsage {
        input: total_input,
        output,
        reasoning: None,
        cached_input: cache_read,
        total,
    };
    (!usage.is_empty()).then_some(usage)
}

fn parse_gemini_usage(val: Option<&Value>) -> Option<StreamUsage> {
    let meta = val?.as_object()?;
    let usage = StreamUsage {
        input: meta.get("promptTokenCount").and_then(Value::as_u64),
        output: meta.get("candidatesTokenCount").and_then(Value::as_u64),
        reasoning: meta.get("thoughtsTokenCount").and_then(Value::as_u64),
        cached_input: meta.get("cachedContentTokenCount").and_then(Value::as_u64),
        total: meta.get("totalTokenCount").and_then(Value::as_u64),
    };
    (!usage.is_empty()).then_some(usage)
}

fn parse_ollama_usage(json: &Value) -> Option<StreamUsage> {
    let input = json.get("prompt_eval_count").and_then(Value::as_u64);
    let output = json.get("eval_count").and_then(Value::as_u64);
    if input.is_none() && output.is_none() {
        return None;
    }
    let total = match (input, output) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        _ => None,
    };
    Some(StreamUsage {
        input,
        output,
        reasoning: None,
        cached_input: None,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_in_slices(
        provider: AiProviderKind,
        wire: &[u8],
        chunk_size: usize,
    ) -> Result<Vec<StreamEvent>, AiError> {
        let mut dec = ProviderStreamDecoder::new(provider, StreamLimits::default());
        let mut events = Vec::new();
        for piece in wire.chunks(chunk_size) {
            events.extend(dec.push_bytes(piece)?);
        }
        events.extend(dec.finish()?);
        Ok(events)
    }

    #[test]
    fn decodes_openai_sse_with_split_utf8_crlf_reasoning_usage_and_done() {
        let wire = concat!(
            ": keep-alive comment\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"分析日志\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"echo 你好🚀\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":18,\"total_tokens\":60,\"completion_tokens_details\":{\"reasoning_tokens\":7}}}\r\n\r\n",
            "data: [DONE]\r\n\r\n"
        );

        // 1-byte chunks split EVERY multi-byte UTF-8 character (`分`, `你`, `🚀`) AND `\r\n`!
        let events = decode_in_slices(AiProviderKind::OpenAi, wire.as_bytes(), 1)
            .expect("decode 1-byte openai chunks");

        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "分析日志".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text(
            "echo 你好🚀".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: Some(42),
            output: Some(18),
            reasoning: Some(7),
            cached_input: None,
            total: Some(60),
        })));
        assert!(events.contains(&StreamEvent::Done {
            finish_reason: Some("stop".to_string())
        }));
    }

    #[test]
    fn decodes_anthropic_sse_lifecycle_thinking_text_usage_and_error() {
        let wire = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":120}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Inspecting port 8080\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"lsof -i :8080\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":25}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let events = decode_in_slices(AiProviderKind::Anthropic, wire.as_bytes(), 7)
            .expect("decode anthropic sse");

        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "Inspecting port 8080".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text(
            "lsof -i :8080".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: Some(120),
            output: None,
            reasoning: None,
            cached_input: None,
            total: None,
        })));
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: None,
            output: Some(25),
            reasoning: None,
            cached_input: None,
            total: None,
        })));
        assert!(events.contains(&StreamEvent::Done {
            finish_reason: Some("end_turn".to_string())
        }));

        // In-stream Anthropic error event
        let err_wire = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n"
        );
        let err_events = decode_in_slices(AiProviderKind::Anthropic, err_wire.as_bytes(), 11)
            .expect("decode anthropic error");
        assert!(err_events.iter().any(|e| matches!(
            e,
            StreamEvent::Error(AiError::InvalidResponse(msg)) if msg.contains("Overloaded")
        )));
    }

    #[test]
    fn decodes_gemini_sse_thought_parts_text_and_usage_metadata() {
        let wire = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"Checking OS\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"df -h\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":30,\"candidatesTokenCount\":12,\"thoughtsTokenCount\":9,\"totalTokenCount\":51}}\n\n"
        );

        let events = decode_in_slices(AiProviderKind::Gemini, wire.as_bytes(), 5)
            .expect("decode gemini sse");
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "Checking OS".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text("df -h".to_string()))));
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: Some(30),
            output: Some(12),
            reasoning: Some(9),
            cached_input: None,
            total: Some(51),
        })));
        assert!(events.contains(&StreamEvent::Done {
            finish_reason: Some("STOP".to_string())
        }));
    }

    #[test]
    fn decodes_openai_compatible_reasoning_and_non_sse_json_fallback() {
        let wire = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning\":\"step A\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"<think>inline</think>git status\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let events = decode_in_slices(AiProviderKind::OpenAiCompatible, wire.as_bytes(), 3)
            .expect("decode openai-compat");
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "step A".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text(
            "<think>inline</think>git status".to_string()
        ))));

        // Non-SSE JSON fallback keeps reasoning_content separated from visible text!
        let fallback_json = r#"{"choices":[{"message":{"content":"git status","reasoning_content":"do not run rm"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#;
        let fb = parse_non_sse_json_fallback(AiProviderKind::OpenAiCompatible, fallback_json)
            .expect("non-sse fallback");
        assert!(fb.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "do not run rm".to_string()
        ))));
        assert!(fb.contains(&StreamEvent::Delta(StreamDelta::Text(
            "git status".to_string()
        ))));
        assert!(fb.contains(&StreamEvent::Done {
            finish_reason: Some("stop".to_string())
        }));
    }

    #[test]
    fn decodes_ollama_ndjson_thinking_content_done_and_token_counts() {
        let wire = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"考虑磁盘占用\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"du -sh *\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":55,\"eval_count\":14}\n"
        );

        // 2-byte chunks split CJK characters across NDJSON boundaries
        let events = decode_in_slices(AiProviderKind::Ollama, wire.as_bytes(), 2)
            .expect("decode ollama ndjson");
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
            "考虑磁盘占用".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text(
            "du -sh *".to_string()
        ))));
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: Some(55),
            output: Some(14),
            reasoning: None,
            cached_input: None,
            total: Some(69),
        })));
        assert!(events.contains(&StreamEvent::Done {
            finish_reason: Some("stop".to_string())
        }));
    }

    #[test]
    fn rejects_oversized_line_and_oversized_sse_event_payloads() {
        let limits = StreamLimits {
            line: 128,
            event: 256,
            response: 1024,
        };
        let mut line_dec = ProviderStreamDecoder::new(AiProviderKind::OpenAi, limits);
        let huge_line = format!("data: {}\n\n", "x".repeat(200));
        let err = line_dec
            .push_bytes(huge_line.as_bytes())
            .expect_err("oversized line must fail");
        assert!(matches!(err, AiError::StreamLimitExceeded(_)));

        let mut evt_dec = ProviderStreamDecoder::new(AiProviderKind::OpenAi, limits);
        let multi_line_evt = format!(
            "data: {}\ndata: {}\ndata: {}\n\n",
            "a".repeat(100),
            "b".repeat(100),
            "c".repeat(100)
        );
        let err = evt_dec
            .push_bytes(multi_line_evt.as_bytes())
            .expect_err("oversized SSE event must fail");
        assert!(matches!(err, AiError::StreamLimitExceeded(_)));
    }
}
