use crate::gateway::router::InFlightStreamGuard;
use crate::plan_types::UsageEventRecord;
use bytes::Bytes;
use futures_util::Stream;
use serde_json::Value;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Strict O(1) per-line tail cap: any SSE line exceeding 16 KB (e.g. base64 images or
/// giant tool arguments) is dropped from the scratch buffer without retaining content.
pub const MAX_SSE_TAP_LINE_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageMetrics {
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub ttft_ms: Option<u64>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct UsageTapContext {
    pub client_id: String,
    pub plan_id: String,
    pub plan_name: String,
    pub fallback_model: String,
}

/// Zero-content token usage accumulator supporting OpenAI Chat, OpenAI Responses,
/// Anthropic Messages, and Gemini Native across both SSE streams and JSON bodies.
pub struct ZeroContentUsageAccumulator {
    started_at: Instant,
    metrics: UsageMetrics,
    line_buf: Vec<u8>,
    line_overflowed: bool,
}

impl Default for ZeroContentUsageAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl ZeroContentUsageAccumulator {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            metrics: UsageMetrics::default(),
            line_buf: Vec::new(),
            line_overflowed: false,
        }
    }

    /// Observes a raw response chunk without retaining any prompt or completion payload.
    pub fn observe_chunk(&mut self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        if self.metrics.ttft_ms.is_none() {
            self.metrics.ttft_ms = Some(self.started_at.elapsed().as_millis() as u64);
        }

        let mut start = 0usize;
        for (idx, &byte) in chunk.iter().enumerate() {
            if byte == b'\n' {
                self.append_bounded(&chunk[start..idx]);
                if !self.line_overflowed && !self.line_buf.is_empty() {
                    let line = std::mem::take(&mut self.line_buf);
                    self.inspect_sse_line(&line);
                    self.line_buf = line;
                }
                self.line_buf.clear();
                self.line_overflowed = false;
                start = idx + 1;
            }
        }
        if start < chunk.len() {
            self.append_bounded(&chunk[start..]);
        }
    }

    /// Extracts usage metrics from a complete non-streaming JSON response body.
    pub fn observe_complete_json(&mut self, body: &[u8]) {
        if body.is_empty() {
            return;
        }
        if self.metrics.ttft_ms.is_none() {
            self.metrics.ttft_ms = Some(self.started_at.elapsed().as_millis() as u64);
        }
        if !has_usage_marker(body) {
            return;
        }
        if let Ok(val) = serde_json::from_slice::<Value>(body) {
            extract_usage_from_value(&mut self.metrics, &val);
        }
    }

    /// Returns a snapshot of accumulated metrics without finalizing.
    pub fn snapshot_metrics(&self) -> UsageMetrics {
        let mut m = self.metrics.clone();
        m.duration_ms = self.started_at.elapsed().as_millis() as u64;
        m
    }

    /// Finalizes the accumulator into a zero-content `UsageEventRecord`.
    pub fn finalize(mut self, meta: UsageTapContext, status_code: u16) -> UsageEventRecord {
        if !self.line_overflowed && !self.line_buf.is_empty() {
            let tail = std::mem::take(&mut self.line_buf);
            self.inspect_sse_line(&tail);
        }
        self.line_buf.clear();
        let duration_ms = self.started_at.elapsed().as_millis() as u64;
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let model = self
            .metrics
            .model
            .filter(|m| !m.is_empty())
            .unwrap_or(meta.fallback_model);

        UsageEventRecord {
            ts_ms,
            client_id: meta.client_id,
            plan_id: meta.plan_id,
            plan_name: meta.plan_name,
            model,
            input_tokens: self.metrics.input_tokens,
            output_tokens: self.metrics.output_tokens,
            cache_read_tokens: self.metrics.cache_read_tokens,
            cache_write_tokens: self.metrics.cache_write_tokens,
            ttft_ms: self.metrics.ttft_ms,
            duration_ms,
            status_code,
        }
    }

    fn append_bounded(&mut self, seg: &[u8]) {
        if self.line_overflowed || seg.is_empty() {
            return;
        }
        if self.line_buf.len().saturating_add(seg.len()) > MAX_SSE_TAP_LINE_BYTES {
            self.line_buf.clear();
            self.line_buf.shrink_to(0);
            self.line_overflowed = true;
        } else {
            self.line_buf.extend_from_slice(seg);
        }
    }

    fn inspect_sse_line(&mut self, raw_line: &[u8]) {
        let trimmed = trim_ascii_ws(raw_line);
        let Some(after_prefix) = trimmed.strip_prefix(b"data:") else {
            return;
        };
        let payload = trim_ascii_ws(after_prefix);
        if payload.is_empty() || payload == b"[DONE]" {
            return;
        }
        // Fast byte pre-filter: skip JSON parsing on 99% of content delta frames.
        if !has_usage_marker(payload) {
            return;
        }
        if let Ok(val) = serde_json::from_slice::<Value>(payload) {
            extract_usage_from_value(&mut self.metrics, &val);
        }
    }
}

fn trim_ascii_ws(mut s: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = s.split_first() {
        if b.is_ascii_whitespace() { s = rest; } else { break; }
    }
    while let Some((&b, rest)) = s.split_last() {
        if b.is_ascii_whitespace() { s = rest; } else { break; }
    }
    s
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

fn has_usage_marker(payload: &[u8]) -> bool {
    contains_bytes(payload, b"\"usage\"") || contains_bytes(payload, b"\"usageMetadata\"")
}

fn merge_usage_object(metrics: &mut UsageMetrics, usage: &Value) {
    if let Some(v) = usage
        .get("prompt_tokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64)
    {
        metrics.input_tokens = metrics.input_tokens.max(v);
    }
    if let Some(v) = usage
        .get("completion_tokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64)
    {
        metrics.output_tokens = metrics.output_tokens.max(v);
    }
    if let Some(v) = usage
        .pointer("/prompt_tokens_details/cached_tokens")
        .or_else(|| usage.pointer("/input_tokens_details/cached_tokens"))
        .or_else(|| usage.get("prompt_cache_hit_tokens"))
        .or_else(|| usage.get("cache_read_input_tokens"))
        .and_then(Value::as_u64)
    {
        metrics.cache_read_tokens = metrics.cache_read_tokens.max(v);
    }
    if let Some(v) = usage
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
    {
        metrics.cache_write_tokens = metrics.cache_write_tokens.max(v);
    }
}

fn extract_usage_from_value(metrics: &mut UsageMetrics, v: &Value) {
    if metrics.model.is_none() {
        if let Some(m) = v
            .get("model")
            .or_else(|| v.pointer("/message/model"))
            .or_else(|| v.pointer("/response/model"))
            .or_else(|| v.get("modelVersion"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            metrics.model = Some(m.to_string());
        }
    }

    if let Some(gm) = v.get("usageMetadata") {
        if let Some(p) = gm.get("promptTokenCount").and_then(Value::as_u64) {
            metrics.input_tokens = metrics.input_tokens.max(p);
        }
        if let Some(c) = gm.get("candidatesTokenCount").and_then(Value::as_u64) {
            metrics.output_tokens = metrics.output_tokens.max(c);
        }
        if let Some(cached) = gm.get("cachedContentTokenCount").and_then(Value::as_u64) {
            metrics.cache_read_tokens = metrics.cache_read_tokens.max(cached);
        }
    }
    if let Some(u) = v.pointer("/response/usage") {
        merge_usage_object(metrics, u);
    }
    if let Some(u) = v.pointer("/message/usage") {
        merge_usage_object(metrics, u);
    }
    if let Some(u) = v.get("usage") {
        merge_usage_object(metrics, u);
    }
}

/// Zero-copy streaming tap wrapper: yields upstream `Bytes` untouched while accounting
/// token usage and guaranteeing finalization on EOF, stream error, or mid-stream `Drop`.
pub struct SseUsageTapStream<S, F>
where
    F: FnOnce(UsageEventRecord),
{
    inner: Pin<Box<S>>,
    acc: Option<ZeroContentUsageAccumulator>,
    meta: Option<UsageTapContext>,
    status_code: u16,
    on_finish: Option<F>,
    _guard: Option<InFlightStreamGuard>,
}

impl<S, F> Unpin for SseUsageTapStream<S, F> where F: FnOnce(UsageEventRecord) {}

impl<S, F> SseUsageTapStream<S, F>
where
    F: FnOnce(UsageEventRecord),
{
    pub fn new(inner: S, meta: UsageTapContext, status_code: u16, on_finish: F) -> Self {
        Self {
            inner: Box::pin(inner),
            acc: Some(ZeroContentUsageAccumulator::new()),
            meta: Some(meta),
            status_code,
            on_finish: Some(on_finish),
            _guard: None,
        }
    }

    pub fn with_guard(mut self, guard: InFlightStreamGuard) -> Self {
        self._guard = Some(guard);
        self
    }

    fn emit_once(&mut self) {
        if let (Some(cb), Some(acc), Some(meta)) =
            (self.on_finish.take(), self.acc.take(), self.meta.take())
        {
            cb(acc.finalize(meta, self.status_code));
        }
    }
}

impl<S, E, F> Stream for SseUsageTapStream<S, F>
where
    S: Stream<Item = Result<Bytes, E>>,
    F: FnOnce(UsageEventRecord),
{
    type Item = Result<Bytes, E>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                if let Some(acc) = this.acc.as_mut() {
                    acc.observe_chunk(&bytes);
                }
                Poll::Ready(Some(Ok(bytes)))
            }
            Poll::Ready(Some(Err(err))) => {
                this.emit_once();
                Poll::Ready(Some(Err(err)))
            }
            Poll::Ready(None) => {
                this.emit_once();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<S, F> Drop for SseUsageTapStream<S, F>
where
    F: FnOnce(UsageEventRecord),
{
    fn drop(&mut self) {
        self.emit_once();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use std::sync::{Arc, Mutex};

    fn ctx() -> UsageTapContext {
        UsageTapContext {
            client_id: "test-client".into(),
            plan_id: "plan-1".into(),
            plan_name: "Plan One".into(),
            fallback_model: "fallback-model".into(),
        }
    }

    #[test]
    fn parses_openai_chat_responses_and_complete_json_usage() {
        let mut acc = ZeroContentUsageAccumulator::new();
        acc.observe_chunk(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n");
        acc.observe_chunk(b"data: {\"model\":\"m-chat\",\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":45,\"prompt_tokens_details\":{\"cached_tokens\":30}}}\n\n");
        let rec = acc.finalize(ctx(), 200);
        assert_eq!((rec.model.as_str(), rec.input_tokens, rec.output_tokens, rec.cache_read_tokens), ("m-chat", 120, 45, 30));
        assert!(rec.ttft_ms.is_some());

        let mut acc2 = ZeroContentUsageAccumulator::new();
        acc2.observe_chunk(b"event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"model\":\"m-resp\",\"usage\":{\"input_tokens\":88,\"output_tokens\":22,\"input_tokens_details\":{\"cached_tokens\":11}}}}\n\n");
        let rec2 = acc2.finalize(ctx(), 200);
        assert_eq!((rec2.model.as_str(), rec2.input_tokens, rec2.output_tokens, rec2.cache_read_tokens), ("m-resp", 88, 22, 11));

        let mut acc3 = ZeroContentUsageAccumulator::new();
        acc3.observe_complete_json(br#"{"model":"m-json","usage":{"prompt_tokens":10,"completion_tokens":5,"prompt_cache_hit_tokens":4}}"#);
        let rec3 = acc3.finalize(ctx(), 200);
        assert_eq!((rec3.model.as_str(), rec3.input_tokens, rec3.output_tokens, rec3.cache_read_tokens), ("m-json", 10, 5, 4));
    }

    #[test]
    fn merges_anthropic_split_start_and_delta_across_chunk_boundaries() {
        let mut acc = ZeroContentUsageAccumulator::new();
        let payload = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"m-anth\",\"usage\":{\"input_tokens\":200,\"output_tokens\":1,\"cache_read_input_tokens\":50,\"cache_creation_input_tokens\":25}}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":77}}\n\n"
        );
        for chunk in payload.as_bytes().chunks(13) {
            acc.observe_chunk(chunk);
        }
        let rec = acc.finalize(ctx(), 200);
        assert_eq!((rec.model.as_str(), rec.input_tokens, rec.output_tokens, rec.cache_read_tokens, rec.cache_write_tokens), ("m-anth", 200, 77, 50, 25));
    }

    #[test]
    fn parses_gemini_sse_and_caps_huge_content_chunks_safely() {
        let mut acc = ZeroContentUsageAccumulator::new();
        let mut huge = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"".to_vec();
        huge.extend(std::iter::repeat_n(b'A', 36 * 1024));
        huge.extend_from_slice(b"\"}]}}]}\n\n");
        acc.observe_chunk(&huge);
        assert!(acc.line_buf.len() <= MAX_SSE_TAP_LINE_BYTES);

        acc.observe_chunk(b"data: {\"modelVersion\":\"m-gem\",\"usageMetadata\":{\"promptTokenCount\":310,\"candidatesTokenCount\":95,\"cachedContentTokenCount\":40}}\n\n");
        let rec = acc.finalize(ctx(), 200);
        assert_eq!((rec.model.as_str(), rec.input_tokens, rec.output_tokens, rec.cache_read_tokens), ("m-gem", 310, 95, 40));
    }

    #[tokio::test]
    async fn tap_stream_finalizes_on_mid_stream_drop() {
        let recorded: Arc<Mutex<Option<UsageEventRecord>>> = Arc::new(Mutex::new(None));
        let rec_clone = Arc::clone(&recorded);
        let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
            Ok(Bytes::from_static(
                b"data: {\"model\":\"m-drop\",\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
            )),
            Ok(Bytes::from_static(b"data: {\"choices\":[{\"delta\":{\"content\":\"more\"}}]}\n\n")),
        ];
        let mut stream = SseUsageTapStream::new(futures_util::stream::iter(chunks), ctx(), 200, move |r| {
            *rec_clone.lock().unwrap() = Some(r);
        });
        let first = stream.next().await.unwrap().unwrap();
        assert!(first.starts_with(b"data: "));
        drop(stream);
        let out = recorded.lock().unwrap().clone().expect("must finalize on Drop");
        assert_eq!((out.model.as_str(), out.input_tokens, out.output_tokens), ("m-drop", 12, 4));
    }
}
