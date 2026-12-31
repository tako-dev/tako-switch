use crate::gateway::dialect::{is_passthrough_dialect, parse_args, s_opt, u_ptr, val_text};
use crate::plan_types::ProtocolDialect;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
struct CanonToolCall {
    id: String,
    name: String,
    args_val: Value,
    args_str: String,
}

impl CanonToolCall {
    fn from_value(id: String, name: String, args_val: Value) -> Self {
        let args_str = serde_json::to_string(&args_val).unwrap_or_else(|_| "{}".into());
        Self { id, name, args_val, args_str }
    }
    fn from_raw(id: String, name: String, raw: Option<&Value>) -> Self {
        let args_val = parse_args(raw);
        let args_str = raw.and_then(Value::as_str).map(str::to_string)
            .unwrap_or_else(|| serde_json::to_string(&args_val).unwrap_or_else(|_| "{}".into()));
        Self { id, name, args_val, args_str }
    }
}

/// Converts a non-streaming response body between standard dialects (text + tool calls).
pub fn convert_non_stream_response(
    from_upstream: ProtocolDialect, to_downstream: ProtocolDialect, body: &[u8],
) -> Result<Vec<u8>, String> {
    if is_passthrough_dialect(from_upstream, to_downstream) { return Ok(body.to_vec()); }
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("解析上游响应 JSON 失败: {e}"))?;
    if v.get("error").is_some() { return Ok(body.to_vec()); }
    let id = s_opt(&v, "id").unwrap_or_else(|| "msg_gateway".into());
    let model = s_opt(&v, "model").or_else(|| s_opt(&v, "modelVersion")).unwrap_or_default();
    let (mut texts, mut tool_calls): (Vec<String>, Vec<CanonToolCall>) = (Vec::new(), Vec::new());
    let (in_tok, out_tok) = match from_upstream {
        ProtocolDialect::OpenAiChat => {
            if let Some(msg) = v.pointer("/choices/0/message") {
                if let Some(t) = msg.get("content").filter(|c| !c.is_null()).map(val_text).filter(|s| !s.is_empty()) { texts.push(t); }
                for (i, tc) in msg.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    let f = tc.get("function").unwrap_or(&Value::Null);
                    let name = s_opt(f, "name").unwrap_or_default();
                    let cid = s_opt(tc, "id").filter(|s| !s.is_empty()).unwrap_or_else(|| format!("call_{i}_{name}"));
                    tool_calls.push(CanonToolCall::from_raw(cid, name, f.get("arguments")));
                }
            }
            (u_ptr(&v, "/usage/prompt_tokens"), u_ptr(&v, "/usage/completion_tokens"))
        }
        ProtocolDialect::OpenAiResponses => {
            for (i, item) in v.get("output").and_then(Value::as_array).into_iter().flatten().enumerate() {
                match item.get("type").and_then(Value::as_str).unwrap_or_default() {
                    "function_call" => {
                        let name = s_opt(item, "name").unwrap_or_default();
                        let cid = s_opt(item, "call_id").or_else(|| s_opt(item, "id"))
                            .filter(|s| !s.is_empty()).unwrap_or_else(|| format!("call_{i}_{name}"));
                        tool_calls.push(CanonToolCall::from_raw(cid, name, item.get("arguments")));
                    }
                    "message" => if let Some(t) = item.get("content").map(val_text).filter(|s| !s.is_empty()) { texts.push(t); },
                    _ => {}
                }
            }
            if texts.is_empty() {
                if let Some(t) = s_opt(&v, "output_text").filter(|s| !s.is_empty()) { texts.push(t); }
            }
            (u_ptr(&v, "/usage/input_tokens"), u_ptr(&v, "/usage/output_tokens"))
        }
        ProtocolDialect::AnthropicMessages => {
            for (i, b) in v.get("content").and_then(Value::as_array).into_iter().flatten().enumerate() {
                match b.get("type").and_then(Value::as_str).unwrap_or("text") {
                    "tool_use" => {
                        let name = s_opt(b, "name").unwrap_or_default();
                        let cid = s_opt(b, "id").filter(|s| !s.is_empty()).unwrap_or_else(|| format!("toolu_{i}_{name}"));
                        tool_calls.push(CanonToolCall::from_value(cid, name, b.get("input").cloned().unwrap_or_else(|| json!({}))));
                    }
                    "text" => if let Some(t) = s_opt(b, "text").filter(|s| !s.is_empty()) { texts.push(t); },
                    _ => {}
                }
            }
            (u_ptr(&v, "/usage/input_tokens"), u_ptr(&v, "/usage/output_tokens"))
        }
        ProtocolDialect::GeminiNative => {
            for (i, part) in v.pointer("/candidates/0/content/parts").and_then(Value::as_array).into_iter().flatten().enumerate() {
                if let Some(t) = s_opt(part, "text").filter(|s| !s.is_empty()) { texts.push(t); }
                if let Some(fc) = part.get("functionCall") {
                    let name = s_opt(fc, "name").unwrap_or_default();
                    tool_calls.push(CanonToolCall::from_value(format!("call_{i}_{name}"), name, fc.get("args").cloned().unwrap_or_else(|| json!({}))));
                }
            }
            (u_ptr(&v, "/usageMetadata/promptTokenCount"), u_ptr(&v, "/usageMetadata/candidatesTokenCount"))
        }
    };

    let (text, has_tools) = (texts.join(""), !tool_calls.is_empty());
    let out = match to_downstream {
        ProtocolDialect::OpenAiChat => {
            let mut msg = json!({"role": "assistant", "content": if text.is_empty() && has_tools { Value::Null } else { json!(text) }});
            if has_tools {
                msg["tool_calls"] = Value::Array(tool_calls.iter().map(|tc| json!({"id": tc.id, "type": "function", "function": {"name": tc.name, "arguments": tc.args_str}})).collect());
            }
            json!({"id": id, "object": "chat.completion", "model": model, "choices": [{"index": 0, "message": msg, "finish_reason": if has_tools { "tool_calls" } else { "stop" }}], "usage": {"prompt_tokens": in_tok, "completion_tokens": out_tok, "total_tokens": in_tok + out_tok}})
        }
        ProtocolDialect::OpenAiResponses => {
            let mut output = Vec::new();
            if !text.is_empty() || !has_tools { output.push(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]})); }
            for tc in &tool_calls { output.push(json!({"type": "function_call", "id": tc.id, "call_id": tc.id, "name": tc.name, "arguments": tc.args_str})); }
            json!({"id": id, "object": "response", "status": "completed", "model": model, "output_text": text, "output": output, "usage": {"input_tokens": in_tok, "output_tokens": out_tok, "total_tokens": in_tok + out_tok}})
        }
        ProtocolDialect::AnthropicMessages => {
            let mut content = Vec::new();
            if !text.is_empty() || !has_tools { content.push(json!({"type": "text", "text": text})); }
            for tc in &tool_calls { content.push(json!({"type": "tool_use", "id": tc.id, "name": tc.name, "input": tc.args_val})); }
            json!({"id": id, "type": "message", "role": "assistant", "model": model, "content": content, "stop_reason": if has_tools { "tool_use" } else { "end_turn" }, "usage": {"input_tokens": in_tok, "output_tokens": out_tok}})
        }
        ProtocolDialect::GeminiNative => {
            let mut parts = Vec::new();
            if !text.is_empty() || !has_tools { parts.push(json!({"text": text})); }
            for tc in &tool_calls { parts.push(json!({"functionCall": {"name": tc.name, "args": tc.args_val}})); }
            json!({"candidates": [{"index": 0, "finishReason": "STOP", "content": {"role": "model", "parts": parts}}], "usageMetadata": {"promptTokenCount": in_tok, "candidatesTokenCount": out_tok, "totalTokenCount": in_tok + out_tok}})
        }
    };
    serde_json::to_vec(&out).map_err(|e| format!("序列化转换后响应失败: {e}"))
}

#[derive(Debug, Clone)]
enum StreamEv {
    Text(String),
    ToolStart { slot: usize, id: String, name: String },
    ToolArgsDelta { slot: usize, delta: String },
    ToolEnd { slot: usize },
    ToolComplete { slot: usize, id: String, name: String, args_json: String },
    Done,
}

const MAX_ADAPTER_SSE_FRAME_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
struct ActiveToolSlot { out_idx: usize, id: String, name: String, args_buf: String, closed: bool }

/// Stateful SSE event transformer translating upstream SSE frames (text, tool calls, errors,
/// and multi-line `data:` blocks) into the downstream dialect.
pub struct DialectSseAdapter {
    from: ProtocolDialect, to: ProtocolDialect, buf: Vec<u8>,
    started: bool, finished: bool, errored: bool,
    model: String, msg_id: String, input_tokens: u64, output_tokens: u64,
    text_block_open: bool, text_block_idx: usize, next_block_idx: usize,
    next_synthetic_slot: usize, has_tool_calls: bool, tool_slots: BTreeMap<usize, ActiveToolSlot>,
}

fn find_sse_block_boundary(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len().saturating_sub(1) {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' { return Some((i, i + 2)); }
        if i + 3 < buf.len() && &buf[i..i + 4] == b"\r\n\r\n" { return Some((i, i + 4)); }
    }
    None
}

impl DialectSseAdapter {
    pub fn new(from: ProtocolDialect, to: ProtocolDialect, model_hint: impl Into<String>) -> Self {
        Self {
            from, to, buf: Vec::new(), started: false, finished: false, errored: false,
            model: model_hint.into(), msg_id: "msg_gateway".into(), input_tokens: 0, output_tokens: 0,
            text_block_open: false, text_block_idx: 0, next_block_idx: 0, next_synthetic_slot: 1000,
            has_tool_calls: false, tool_slots: BTreeMap::new(),
        }
    }

    pub fn feed_chunk(&mut self, chunk: &[u8]) -> Vec<u8> {
        if is_passthrough_dialect(self.from, self.to) { return chunk.to_vec(); }
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some((end, next)) = find_sse_block_boundary(&self.buf) {
            let block: Vec<u8> = self.buf[..end].to_vec();
            self.buf.drain(..next);
            self.process_event_block(&block, &mut out);
        }
        if self.buf.len() > MAX_ADAPTER_SSE_FRAME_BYTES {
            self.buf.clear();
            self.buf.shrink_to(0);
        }
        out
    }

    pub fn finish(&mut self) -> Vec<u8> {
        if is_passthrough_dialect(self.from, self.to) { return std::mem::take(&mut self.buf); }
        let mut out = Vec::new();
        if !self.buf.is_empty() {
            let tail = std::mem::take(&mut self.buf);
            self.process_event_block(&tail, &mut out);
        }
        if !(self.errored && !self.started) { self.emit_finish(&mut out); }
        out
    }

    fn process_event_block(&mut self, block: &[u8], out: &mut Vec<u8>) {
        let Ok(text) = std::str::from_utf8(block) else { return };
        let (mut event_name, mut data_lines) = (None, Vec::new());
        for raw_line in text.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with(':') { continue; }
            if let Some(ev) = line.strip_prefix("event:") { event_name = Some(ev.trim()); }
            else if let Some(d) = line.strip_prefix("data:") { data_lines.push(d.strip_prefix(' ').unwrap_or(d)); }
        }
        if data_lines.is_empty() { return; }
        let joined = data_lines.join("\n");
        let payload = joined.trim();
        if payload.is_empty() { return; }
        if payload == "[DONE]" { self.emit_finish(out); return; }
        let Ok(v) = serde_json::from_str::<Value>(payload) else { return };
        if event_name == Some("error") || v.get("error").is_some() || v.get("type").and_then(Value::as_str) == Some("error") {
            self.emit_error(&v, out);
            return;
        }
        if let Some(m) = v.get("model").or_else(|| v.pointer("/message/model")).or_else(|| v.pointer("/response/model")).or_else(|| v.get("modelVersion")).and_then(Value::as_str).filter(|x| !x.is_empty()) {
            self.model = m.to_string();
        }
        if let Some(id) = v.get("id").or_else(|| v.pointer("/message/id")).or_else(|| v.pointer("/response/id")).and_then(Value::as_str).filter(|x| !x.is_empty()) {
            self.msg_id = id.to_string();
        }
        for ev in self.extract_upstream_events(&v) { self.dispatch_event(ev, out); }
    }

    fn extract_upstream_events(&mut self, v: &Value) -> Vec<StreamEv> {
        let mut evs = Vec::new();
        match self.from {
            ProtocolDialect::OpenAiChat => {
                self.input_tokens = self.input_tokens.max(u_ptr(v, "/usage/prompt_tokens"));
                self.output_tokens = self.output_tokens.max(u_ptr(v, "/usage/completion_tokens"));
                if let Some(c) = v.pointer("/choices/0/delta/content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    evs.push(StreamEv::Text(c.to_string()));
                }
                for tc in v.pointer("/choices/0/delta/tool_calls").and_then(Value::as_array).into_iter().flatten() {
                    let slot = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let name = tc.pointer("/function/name").and_then(Value::as_str).unwrap_or_default();
                    let id = s_opt(tc, "id").unwrap_or_default();
                    if !self.tool_slots.contains_key(&slot) && (!name.is_empty() || !id.is_empty()) {
                        let resolved = if id.is_empty() { format!("call_{slot}_{name}") } else { id };
                        evs.push(StreamEv::ToolStart { slot, id: resolved, name: name.to_string() });
                    }
                    if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        if !self.tool_slots.contains_key(&slot) && !evs.iter().any(|e| matches!(e, StreamEv::ToolStart { slot: s, .. } if *s == slot)) {
                            evs.push(StreamEv::ToolStart { slot, id: format!("call_{slot}"), name: name.to_string() });
                        }
                        evs.push(StreamEv::ToolArgsDelta { slot, delta: args.to_string() });
                    }
                }
                if v.pointer("/choices/0/finish_reason").and_then(Value::as_str) == Some("tool_calls") { self.has_tool_calls = true; }
            }
            ProtocolDialect::OpenAiResponses => match v.get("type").and_then(Value::as_str).unwrap_or_default() {
                "response.output_text.delta" => if let Some(d) = v.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) { evs.push(StreamEv::Text(d.to_string())); },
                "response.output_item.added" if v.pointer("/item/type").and_then(Value::as_str) == Some("function_call") => {
                    let slot = v.get("output_index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let name = v.pointer("/item/name").and_then(Value::as_str).unwrap_or_default().to_string();
                    let id = v.pointer("/item/call_id").or_else(|| v.pointer("/item/id")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("call_{slot}_{name}"));
                    evs.push(StreamEv::ToolStart { slot, id, name });
                }
                "response.function_call_arguments.delta" => {
                    let slot = v.get("output_index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if let Some(d) = v.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) { evs.push(StreamEv::ToolArgsDelta { slot, delta: d.to_string() }); }
                }
                "response.output_item.done" if v.pointer("/item/type").and_then(Value::as_str) == Some("function_call") => {
                    let slot = v.get("output_index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if self.tool_slots.contains_key(&slot) { evs.push(StreamEv::ToolEnd { slot }); } else {
                        let name = v.pointer("/item/name").and_then(Value::as_str).unwrap_or_default().to_string();
                        let id = v.pointer("/item/call_id").or_else(|| v.pointer("/item/id")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("call_{slot}_{name}"));
                        let args_json = v.pointer("/item/arguments").and_then(Value::as_str).unwrap_or("{}").to_string();
                        evs.push(StreamEv::ToolComplete { slot, id, name, args_json });
                    }
                }
                "response.completed" => {
                    self.input_tokens = self.input_tokens.max(u_ptr(v, "/response/usage/input_tokens"));
                    self.output_tokens = self.output_tokens.max(u_ptr(v, "/response/usage/output_tokens"));
                    evs.push(StreamEv::Done);
                }
                _ => {}
            },
            ProtocolDialect::AnthropicMessages => {
                self.input_tokens = self.input_tokens.max(u_ptr(v, "/message/usage/input_tokens")).max(u_ptr(v, "/usage/input_tokens"));
                self.output_tokens = self.output_tokens.max(u_ptr(v, "/message/usage/output_tokens")).max(u_ptr(v, "/usage/output_tokens"));
                match v.get("type").and_then(Value::as_str).unwrap_or_default() {
                    "content_block_start" if v.pointer("/content_block/type").and_then(Value::as_str) == Some("tool_use") => {
                        let slot = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        let name = v.pointer("/content_block/name").and_then(Value::as_str).unwrap_or_default().to_string();
                        let id = v.pointer("/content_block/id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("toolu_{slot}_{name}"));
                        evs.push(StreamEv::ToolStart { slot, id, name });
                    }
                    "content_block_delta" => {
                        let slot = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        match v.pointer("/delta/type").and_then(Value::as_str).unwrap_or_default() {
                            "text_delta" => if let Some(t) = v.pointer("/delta/text").and_then(Value::as_str).filter(|s| !s.is_empty()) { evs.push(StreamEv::Text(t.to_string())); },
                            "input_json_delta" => if let Some(pj) = v.pointer("/delta/partial_json").and_then(Value::as_str).filter(|s| !s.is_empty()) { evs.push(StreamEv::ToolArgsDelta { slot, delta: pj.to_string() }); },
                            _ => {}
                        }
                    }
                    "content_block_stop" => {
                        let slot = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if self.tool_slots.contains_key(&slot) { evs.push(StreamEv::ToolEnd { slot }); }
                    }
                    "message_delta" => if v.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("tool_use") { self.has_tool_calls = true; },
                    "message_stop" => evs.push(StreamEv::Done),
                    _ => {}
                }
            }
            ProtocolDialect::GeminiNative => {
                self.input_tokens = self.input_tokens.max(u_ptr(v, "/usageMetadata/promptTokenCount"));
                self.output_tokens = self.output_tokens.max(u_ptr(v, "/usageMetadata/candidatesTokenCount"));
                for part in v.pointer("/candidates/0/content/parts").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(t) = part.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) { evs.push(StreamEv::Text(t.to_string())); }
                    if let Some(fc) = part.get("functionCall") {
                        let slot = self.next_synthetic_slot; self.next_synthetic_slot += 1;
                        let name = s_opt(fc, "name").unwrap_or_default();
                        let args_json = serde_json::to_string(fc.get("args").unwrap_or(&json!({}))).unwrap_or_else(|_| "{}".into());
                        evs.push(StreamEv::ToolComplete { slot, id: format!("call_{slot}_{name}"), name, args_json });
                    }
                }
            }
        }
        evs
    }

    fn ensure_started(&mut self, out: &mut Vec<u8>) {
        if self.started { return; }
        self.started = true;
        if self.to == ProtocolDialect::AnthropicMessages {
            let s = json!({"type":"message_start","message":{"id":self.msg_id,"type":"message","role":"assistant","model":self.model,"content":[],"usage":{"input_tokens":self.input_tokens,"output_tokens":0}}});
            out.extend_from_slice(format!("event: message_start\ndata: {s}\n\n").as_bytes());
        }
    }

    fn close_anthropic_text_if_open(&mut self, out: &mut Vec<u8>) {
        if self.to == ProtocolDialect::AnthropicMessages && self.text_block_open {
            self.text_block_open = false;
            out.extend_from_slice(format!("event: content_block_stop\ndata: {}\n\n", json!({"type":"content_block_stop","index":self.text_block_idx})).as_bytes());
        }
    }

    fn dispatch_event(&mut self, ev: StreamEv, out: &mut Vec<u8>) {
        match ev {
            StreamEv::Text(t) => {
                self.ensure_started(out);
                match self.to {
                    ProtocolDialect::AnthropicMessages => {
                        if !self.text_block_open {
                            self.text_block_idx = self.next_block_idx; self.next_block_idx += 1; self.text_block_open = true;
                            out.extend_from_slice(format!("event: content_block_start\ndata: {}\n\n", json!({"type":"content_block_start","index":self.text_block_idx,"content_block":{"type":"text","text":""}})).as_bytes());
                        }
                        out.extend_from_slice(format!("event: content_block_delta\ndata: {}\n\n", json!({"type":"content_block_delta","index":self.text_block_idx,"delta":{"type":"text_delta","text":t}})).as_bytes());
                    }
                    ProtocolDialect::OpenAiChat => out.extend_from_slice(format!("data: {}\n\n", json!({"id":self.msg_id,"object":"chat.completion.chunk","model":self.model,"choices":[{"index":0,"delta":{"content":t},"finish_reason":null}]})).as_bytes()),
                    ProtocolDialect::OpenAiResponses => out.extend_from_slice(format!("event: response.output_text.delta\ndata: {}\n\n", json!({"type":"response.output_text.delta","delta":t})).as_bytes()),
                    ProtocolDialect::GeminiNative => out.extend_from_slice(format!("data: {}\n\n", json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":t}]}}]})).as_bytes()),
                }
            }
            StreamEv::ToolStart { slot, id, name } => {
                self.ensure_started(out);
                self.close_anthropic_text_if_open(out);
                self.has_tool_calls = true;
                let out_idx = if self.to == ProtocolDialect::AnthropicMessages { let idx = self.next_block_idx; self.next_block_idx += 1; idx } else { self.tool_slots.len() };
                self.tool_slots.insert(slot, ActiveToolSlot { out_idx, id: id.clone(), name: name.clone(), args_buf: String::new(), closed: false });
                match self.to {
                    ProtocolDialect::AnthropicMessages => out.extend_from_slice(format!("event: content_block_start\ndata: {}\n\n", json!({"type":"content_block_start","index":out_idx,"content_block":{"type":"tool_use","id":id,"name":name,"input":{}}})).as_bytes()),
                    ProtocolDialect::OpenAiChat => out.extend_from_slice(format!("data: {}\n\n", json!({"id":self.msg_id,"object":"chat.completion.chunk","model":self.model,"choices":[{"index":0,"delta":{"tool_calls":[{"index":out_idx,"id":id,"type":"function","function":{"name":name,"arguments":""}}]},"finish_reason":null}]})).as_bytes()),
                    ProtocolDialect::OpenAiResponses => out.extend_from_slice(format!("event: response.output_item.added\ndata: {}\n\n", json!({"type":"response.output_item.added","output_index":out_idx,"item":{"type":"function_call","id":id,"call_id":id,"name":name,"arguments":""}})).as_bytes()),
                    ProtocolDialect::GeminiNative => {}
                }
            }
            StreamEv::ToolArgsDelta { slot, delta } => if let Some(st) = self.tool_slots.get_mut(&slot) {
                st.args_buf.push_str(&delta);
                let (out_idx, id) = (st.out_idx, st.id.clone());
                match self.to {
                    ProtocolDialect::AnthropicMessages => out.extend_from_slice(format!("event: content_block_delta\ndata: {}\n\n", json!({"type":"content_block_delta","index":out_idx,"delta":{"type":"input_json_delta","partial_json":delta}})).as_bytes()),
                    ProtocolDialect::OpenAiChat => out.extend_from_slice(format!("data: {}\n\n", json!({"id":self.msg_id,"object":"chat.completion.chunk","model":self.model,"choices":[{"index":0,"delta":{"tool_calls":[{"index":out_idx,"function":{"arguments":delta}}]},"finish_reason":null}]})).as_bytes()),
                    ProtocolDialect::OpenAiResponses => out.extend_from_slice(format!("event: response.function_call_arguments.delta\ndata: {}\n\n", json!({"type":"response.function_call_arguments.delta","output_index":out_idx,"call_id":id,"delta":delta})).as_bytes()),
                    ProtocolDialect::GeminiNative => {}
                }
            },
            StreamEv::ToolEnd { slot } => self.close_tool_slot(slot, out),
            StreamEv::ToolComplete { slot, id, name, args_json } => {
                self.dispatch_event(StreamEv::ToolStart { slot, id, name }, out);
                if !args_json.is_empty() { self.dispatch_event(StreamEv::ToolArgsDelta { slot, delta: args_json }, out); }
                self.close_tool_slot(slot, out);
            }
            StreamEv::Done => self.emit_finish(out),
        }
    }

    fn close_tool_slot(&mut self, slot: usize, out: &mut Vec<u8>) {
        let Some(st) = self.tool_slots.get_mut(&slot) else { return };
        if st.closed { return; }
        st.closed = true;
        match self.to {
            ProtocolDialect::AnthropicMessages => out.extend_from_slice(format!("event: content_block_stop\ndata: {}\n\n", json!({"type":"content_block_stop","index":st.out_idx})).as_bytes()),
            ProtocolDialect::OpenAiResponses => out.extend_from_slice(format!("event: response.output_item.done\ndata: {}\n\n", json!({"type":"response.output_item.done","output_index":st.out_idx,"item":{"type":"function_call","id":st.id,"call_id":st.id,"name":st.name,"arguments":st.args_buf}})).as_bytes()),
            ProtocolDialect::GeminiNative => {
                let args: Value = serde_json::from_str(&st.args_buf).unwrap_or_else(|_| json!({}));
                out.extend_from_slice(format!("data: {}\n\n", json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"functionCall":{"name":st.name,"args":args}}]}}]})).as_bytes());
            }
            ProtocolDialect::OpenAiChat => {}
        }
    }

    fn emit_error(&mut self, v: &Value, out: &mut Vec<u8>) {
        self.errored = true;
        let err_obj = v.get("error").cloned().unwrap_or_else(|| v.clone());
        let frame = match self.to {
            ProtocolDialect::AnthropicMessages | ProtocolDialect::OpenAiResponses => format!("event: error\ndata: {}\n\n", json!({"type":"error","error":err_obj})),
            ProtocolDialect::OpenAiChat | ProtocolDialect::GeminiNative => format!("data: {}\n\n", json!({"error":err_obj})),
        };
        out.extend_from_slice(frame.as_bytes());
    }

    fn emit_finish(&mut self, out: &mut Vec<u8>) {
        if self.finished { return; }
        self.ensure_started(out);
        self.close_anthropic_text_if_open(out);
        let open_slots: Vec<usize> = self.tool_slots.iter().filter(|(_, s)| !s.closed).map(|(&k, _)| k).collect();
        for slot in open_slots { self.close_tool_slot(slot, out); }
        self.finished = true;
        let frame = match self.to {
            ProtocolDialect::AnthropicMessages => format!(
                "event: message_delta\ndata: {}\n\nevent: message_stop\ndata: {}\n\n",
                json!({"type":"message_delta","delta":{"stop_reason": if self.has_tool_calls { "tool_use" } else { "end_turn" }},"usage":{"input_tokens":self.input_tokens,"output_tokens":self.output_tokens}}),
                json!({"type":"message_stop"})
            ),
            ProtocolDialect::OpenAiChat => format!("data: {}\n\ndata: [DONE]\n\n", json!({"id":self.msg_id,"object":"chat.completion.chunk","model":self.model,"choices":[{"index":0,"delta":{},"finish_reason": if self.has_tool_calls { "tool_calls" } else { "stop" }}],"usage":{"prompt_tokens":self.input_tokens,"completion_tokens":self.output_tokens,"total_tokens":self.input_tokens+self.output_tokens}})),
            ProtocolDialect::OpenAiResponses => format!("event: response.completed\ndata: {}\n\n", json!({"type":"response.completed","response":{"id":self.msg_id,"status":"completed","model":self.model,"usage":{"input_tokens":self.input_tokens,"output_tokens":self.output_tokens}}})),
            ProtocolDialect::GeminiNative => format!("data: {}\n\n", json!({"candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[]}}],"usageMetadata":{"promptTokenCount":self.input_tokens,"candidatesTokenCount":self.output_tokens,"totalTokenCount":self.input_tokens+self.output_tokens}})),
        };
        out.extend_from_slice(frame.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_adapter_caps_malformed_unterminated_buffer_at_4mib_and_recovers() {
        let mut sse = DialectSseAdapter::new(
            ProtocolDialect::OpenAiChat,
            ProtocolDialect::AnthropicMessages,
            "m-cap",
        );
        let one_mib = vec![b'x'; 1024 * 1024];
        for _ in 0..5 {
            let out = sse.feed_chunk(&one_mib);
            assert!(out.is_empty());
            assert!(sse.buf.len() <= MAX_ADAPTER_SSE_FRAME_BYTES);
        }
        assert_eq!(sse.buf.len(), 0);
        let valid = b"data: {\"id\":\"c1\",\"model\":\"m-cap\",\"choices\":[{\"delta\":{\"content\":\"recovered\"}}]}\n\n";
        let out = String::from_utf8(sse.feed_chunk(valid)).unwrap();
        assert!(out.contains("\"text\":\"recovered\""));
    }
}
