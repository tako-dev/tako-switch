use crate::plan_types::ProtocolDialect;
use serde_json::{json, Map, Value};

pub use super::dialect_tools::{convert_non_stream_response, DialectSseAdapter};

/// Returns `true` when source and target dialects match (100% zero-rewrite streaming passthrough).
pub fn is_passthrough_dialect(from: ProtocolDialect, to: ProtocolDialect) -> bool {
    from == to
}

/// Returns `true` only for inference endpoints whose JSON request/response payloads should
/// undergo cross-dialect translation (never `GET /v1/models` or `HEAD`).
pub fn is_inference_endpoint(path_and_query: &str) -> bool {
    let path = path_and_query.split('?').next().unwrap_or(path_and_query);
    matches!(
        path,
        "/chat/completions"
            | "/v1/chat/completions"
            | "/responses"
            | "/v1/responses"
            | "/messages"
            | "/v1/messages"
    ) || path.ends_with(":generateContent")
        || path.ends_with(":streamGenerateContent")
}

/// Returns the canonical upstream endpoint path+query for a given protocol dialect.
pub fn target_endpoint_path(target_dialect: ProtocolDialect, target_model: &str, is_stream: bool) -> String {
    match target_dialect {
        ProtocolDialect::OpenAiChat => "/v1/chat/completions".to_string(),
        ProtocolDialect::OpenAiResponses => "/v1/responses".to_string(),
        ProtocolDialect::AnthropicMessages => "/v1/messages".to_string(),
        ProtocolDialect::GeminiNative => if is_stream {
            format!("/v1beta/models/{target_model}:streamGenerateContent?alt=sse")
        } else {
            format!("/v1beta/models/{target_model}:generateContent")
        },
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedRequest {
    pub body: Vec<u8>,
    pub model: String,
    pub is_stream: bool,
    pub new_path_and_query: String,
}

#[derive(Debug, Clone)]
enum Part {
    Text(String),
    ToolUse { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, name: String, content: String },
}

#[derive(Debug, Clone, Default)]
struct CanonReq {
    model: String,
    system: Vec<String>,
    messages: Vec<(String, Vec<Part>)>,
    tools: Vec<(String, String, Value)>,
    max_tokens: Option<u64>,
    temperature: Option<f64>,
    stream: bool,
}

pub(super) fn s_opt(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}
pub(super) fn u_ptr(v: &Value, p: &str) -> u64 {
    v.pointer(p).and_then(Value::as_u64).unwrap_or(0)
}
pub(super) fn val_text(v: &Value) -> String {
    if let Some(s) = v.as_str() { return s.to_string(); }
    if let Some(a) = v.as_array() {
        return a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
    }
    v.to_string()
}
pub(super) fn parse_args(v: Option<&Value>) -> Value {
    v.and_then(Value::as_str).and_then(|s| serde_json::from_str(s).ok())
        .or_else(|| v.filter(|x| x.is_object()).cloned()).unwrap_or_else(|| json!({}))
}
fn empty_schema() -> Value { json!({"type": "object", "properties": {}}) }
fn push_tool(tools: &mut Vec<(String, String, Value)>, obj: &Value, schema_key: &str) {
    if let Some(name) = s_opt(obj, "name") {
        tools.push((name, s_opt(obj, "description").unwrap_or_default(), obj.get(schema_key).cloned().unwrap_or_else(empty_schema)));
    }
}

fn parse_req(from: ProtocolDialect, v: &Value, hint_model: Option<&str>, hint_stream: bool) -> CanonReq {
    let mut r = CanonReq {
        model: v.get("model").and_then(Value::as_str).or(hint_model).unwrap_or_default().to_string(),
        temperature: v.get("temperature").and_then(Value::as_f64),
        stream: v.get("stream").and_then(Value::as_bool).unwrap_or(hint_stream),
        ..CanonReq::default()
    };
    match from {
        ProtocolDialect::OpenAiChat => {
            r.max_tokens = v.get("max_tokens").or_else(|| v.get("max_completion_tokens")).and_then(Value::as_u64);
            for m in v.get("messages").and_then(Value::as_array).into_iter().flatten() {
                let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
                if role == "system" || role == "developer" {
                    if let Some(t) = m.get("content").map(val_text).filter(|s| !s.is_empty()) { r.system.push(t); }
                } else if role == "tool" {
                    r.messages.push(("user".into(), vec![Part::ToolResult {
                        tool_use_id: s_opt(m, "tool_call_id").unwrap_or_default(),
                        name: s_opt(m, "name").unwrap_or_default(),
                        content: m.get("content").map(val_text).unwrap_or_default(),
                    }]));
                } else {
                    let mut parts = Vec::new();
                    if let Some(t) = m.get("content").filter(|c| !c.is_null()).map(val_text).filter(|s| !s.is_empty()) {
                        parts.push(Part::Text(t));
                    }
                    for tc in m.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
                        let f = tc.get("function").unwrap_or(&Value::Null);
                        parts.push(Part::ToolUse { id: s_opt(tc, "id").unwrap_or_default(), name: s_opt(f, "name").unwrap_or_default(), input: parse_args(f.get("arguments")) });
                    }
                    r.messages.push((role.to_string(), parts));
                }
            }
            for t in v.get("tools").and_then(Value::as_array).into_iter().flatten() { push_tool(&mut r.tools, t.get("function").unwrap_or(t), "parameters"); }
        }
        ProtocolDialect::OpenAiResponses => {
            r.max_tokens = v.get("max_output_tokens").and_then(Value::as_u64);
            if let Some(inst) = s_opt(v, "instructions").filter(|s| !s.is_empty()) { r.system.push(inst); }
            if let Some(s) = s_opt(v, "input") { r.messages.push(("user".into(), vec![Part::Text(s)])); }
            else if let Some(arr) = v.get("input").and_then(Value::as_array) {
                for it in arr {
                    match it.get("type").and_then(Value::as_str).unwrap_or("message") {
                        "function_call" => r.messages.push(("assistant".into(), vec![Part::ToolUse {
                            id: s_opt(it, "call_id").or_else(|| s_opt(it, "id")).unwrap_or_default(),
                            name: s_opt(it, "name").unwrap_or_default(), input: parse_args(it.get("arguments")),
                        }])),
                        "function_call_output" => r.messages.push(("user".into(), vec![Part::ToolResult {
                            tool_use_id: s_opt(it, "call_id").unwrap_or_default(), name: String::new(),
                            content: it.get("output").map(val_text).unwrap_or_default(),
                        }])),
                        _ => {
                            let role = it.get("role").and_then(Value::as_str).unwrap_or("user");
                            let txt = it.get("content").map(val_text).unwrap_or_default();
                            if role == "system" || role == "developer" { if !txt.is_empty() { r.system.push(txt); } }
                            else { r.messages.push((role.to_string(), vec![Part::Text(txt)])); }
                        }
                    }
                }
            }
            for t in v.get("tools").and_then(Value::as_array).into_iter().flatten() { push_tool(&mut r.tools, t, "parameters"); }
        }
        ProtocolDialect::AnthropicMessages => {
            r.max_tokens = v.get("max_tokens").and_then(Value::as_u64);
            if let Some(t) = v.get("system").map(val_text).filter(|s| !s.is_empty()) { r.system.push(t); }
            for m in v.get("messages").and_then(Value::as_array).into_iter().flatten() {
                let role = s_opt(m, "role").unwrap_or_else(|| "user".into());
                let mut parts = Vec::new();
                if let Some(s) = s_opt(m, "content") { parts.push(Part::Text(s)); }
                else if let Some(blocks) = m.get("content").and_then(Value::as_array) {
                    for b in blocks {
                        match b.get("type").and_then(Value::as_str).unwrap_or("text") {
                            "tool_use" => parts.push(Part::ToolUse { id: s_opt(b, "id").unwrap_or_default(), name: s_opt(b, "name").unwrap_or_default(), input: b.get("input").cloned().unwrap_or_else(|| json!({})) }),
                            "tool_result" => parts.push(Part::ToolResult { tool_use_id: s_opt(b, "tool_use_id").unwrap_or_default(), name: String::new(), content: b.get("content").map(val_text).unwrap_or_default() }),
                            _ => if let Some(t) = s_opt(b, "text") { parts.push(Part::Text(t)); },
                        }
                    }
                }
                r.messages.push((role, parts));
            }
            for t in v.get("tools").and_then(Value::as_array).into_iter().flatten() { push_tool(&mut r.tools, t, "input_schema"); }
        }
        ProtocolDialect::GeminiNative => {
            if let Some(cfg) = v.get("generationConfig") {
                r.max_tokens = cfg.get("maxOutputTokens").and_then(Value::as_u64);
                r.temperature = cfg.get("temperature").and_then(Value::as_f64);
            }
            if let Some(ps) = v.get("systemInstruction").or_else(|| v.get("system_instruction")).and_then(|s| s.get("parts")).and_then(Value::as_array) {
                let t = ps.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
                if !t.is_empty() { r.system.push(t); }
            }
            for c in v.get("contents").and_then(Value::as_array).into_iter().flatten() {
                let role = if c.get("role").and_then(Value::as_str) == Some("model") { "assistant" } else { "user" };
                let mut parts = Vec::new();
                for p in c.get("parts").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(t) = s_opt(p, "text") { parts.push(Part::Text(t)); }
                    else if let Some(fc) = p.get("functionCall") {
                        let name = s_opt(fc, "name").unwrap_or_default();
                        parts.push(Part::ToolUse { id: format!("call_{name}"), name, input: fc.get("args").cloned().unwrap_or_else(|| json!({})) });
                    } else if let Some(fr) = p.get("functionResponse") {
                        let name = s_opt(fr, "name").unwrap_or_default();
                        parts.push(Part::ToolResult { tool_use_id: format!("call_{name}"), name, content: fr.get("response").map(val_text).unwrap_or_default() });
                    }
                }
                r.messages.push((role.to_string(), parts));
            }
            for t in v.get("tools").and_then(Value::as_array).into_iter().flatten() {
                for fd in t.get("functionDeclarations").and_then(Value::as_array).into_iter().flatten() { push_tool(&mut r.tools, fd, "parameters"); }
            }
        }
    }
    r
}

fn emit_req(to: ProtocolDialect, req: &CanonReq) -> Value {
    let mut obj = Map::new();
    match to {
        ProtocolDialect::OpenAiChat => {
            obj.insert("model".into(), json!(req.model));
            let mut msgs = Vec::new();
            if !req.system.is_empty() { msgs.push(json!({"role":"system","content":req.system.join("\n")})); }
            for (role, parts) in &req.messages {
                let (mut texts, mut calls) = (Vec::new(), Vec::new());
                for p in parts {
                    match p {
                        Part::Text(t) => texts.push(t.as_str()),
                        Part::ToolUse { id, name, input } => calls.push(json!({"id":id,"type":"function","function":{"name":name,"arguments":input.to_string()}})),
                        Part::ToolResult { tool_use_id, content, .. } => msgs.push(json!({"role":"tool","tool_call_id":tool_use_id,"content":content})),
                    }
                }
                if !texts.is_empty() || !calls.is_empty() {
                    let mut m = json!({"role": role});
                    if !texts.is_empty() { m["content"] = json!(texts.join("\n")); }
                    if !calls.is_empty() { m["tool_calls"] = Value::Array(calls); }
                    msgs.push(m);
                }
            }
            obj.insert("messages".into(), Value::Array(msgs));
            if !req.tools.is_empty() { obj.insert("tools".into(), Value::Array(req.tools.iter().map(|(n, d, p)| json!({"type":"function","function":{"name":n,"description":d,"parameters":p}})).collect())); }
            if let Some(m) = req.max_tokens { obj.insert("max_tokens".into(), json!(m)); }
            if let Some(t) = req.temperature { obj.insert("temperature".into(), json!(t)); }
            obj.insert("stream".into(), json!(req.stream));
            if req.stream { obj.insert("stream_options".into(), json!({"include_usage": true})); }
        }
        ProtocolDialect::OpenAiResponses => {
            obj.insert("model".into(), json!(req.model));
            if !req.system.is_empty() { obj.insert("instructions".into(), json!(req.system.join("\n"))); }
            let mut input = Vec::new();
            for (role, parts) in &req.messages {
                for p in parts {
                    match p {
                        Part::Text(t) => input.push(json!({"type":"message","role":role,"content":t})),
                        Part::ToolUse { id, name, input: a } => input.push(json!({"type":"function_call","call_id":id,"name":name,"arguments":a.to_string()})),
                        Part::ToolResult { tool_use_id, content, .. } => input.push(json!({"type":"function_call_output","call_id":tool_use_id,"output":content})),
                    }
                }
            }
            obj.insert("input".into(), Value::Array(input));
            if !req.tools.is_empty() { obj.insert("tools".into(), Value::Array(req.tools.iter().map(|(n, d, p)| json!({"type":"function","name":n,"description":d,"parameters":p})).collect())); }
            if let Some(m) = req.max_tokens { obj.insert("max_output_tokens".into(), json!(m)); }
            if let Some(t) = req.temperature { obj.insert("temperature".into(), json!(t)); }
            obj.insert("stream".into(), json!(req.stream));
        }
        ProtocolDialect::AnthropicMessages => {
            obj.insert("model".into(), json!(req.model));
            obj.insert("max_tokens".into(), json!(req.max_tokens.unwrap_or(4096)));
            if !req.system.is_empty() { obj.insert("system".into(), json!(req.system.join("\n"))); }
            obj.insert("messages".into(), Value::Array(req.messages.iter().map(|(role, parts)| json!({
                "role": role,
                "content": parts.iter().map(|p| match p {
                    Part::Text(t) => json!({"type":"text","text":t}),
                    Part::ToolUse { id, name, input } => json!({"type":"tool_use","id":id,"name":name,"input":input}),
                    Part::ToolResult { tool_use_id, content, .. } => json!({"type":"tool_result","tool_use_id":tool_use_id,"content":content}),
                }).collect::<Vec<_>>()
            })).collect()));
            if !req.tools.is_empty() { obj.insert("tools".into(), Value::Array(req.tools.iter().map(|(n, d, p)| json!({"name":n,"description":d,"input_schema":p})).collect())); }
            if let Some(t) = req.temperature { obj.insert("temperature".into(), json!(t)); }
            obj.insert("stream".into(), json!(req.stream));
        }
        ProtocolDialect::GeminiNative => {
            if !req.system.is_empty() { obj.insert("systemInstruction".into(), json!({"parts":[{"text":req.system.join("\n")}]})); }
            obj.insert("contents".into(), Value::Array(req.messages.iter().map(|(role, parts)| json!({
                "role": if role == "assistant" { "model" } else { "user" },
                "parts": parts.iter().map(|p| match p {
                    Part::Text(t) => json!({"text":t}),
                    Part::ToolUse { name, input, .. } => json!({"functionCall":{"name":name,"args":input}}),
                    Part::ToolResult { name, content, .. } => json!({"functionResponse":{"name":name,"response":{"content":content}}}),
                }).collect::<Vec<_>>()
            })).collect()));
            if !req.tools.is_empty() { obj.insert("tools".into(), json!([{"functionDeclarations": req.tools.iter().map(|(n, d, p)| json!({"name":n,"description":d,"parameters":p})).collect::<Vec<_>>()}])); }
            let mut gen = Map::new();
            if let Some(m) = req.max_tokens { gen.insert("maxOutputTokens".into(), json!(m)); }
            if let Some(t) = req.temperature { gen.insert("temperature".into(), json!(t)); }
            if !gen.is_empty() { obj.insert("generationConfig".into(), Value::Object(gen)); }
        }
    }
    Value::Object(obj)
}

/// Converts a request body when `from != to`; returns `Ok(None)` for same-dialect passthrough.
pub fn convert_request_if_needed(
    from: ProtocolDialect, to: ProtocolDialect, raw_body: &[u8],
    url_model_hint: Option<&str>, url_stream_hint: bool,
) -> Result<Option<ConvertedRequest>, String> {
    if is_passthrough_dialect(from, to) { return Ok(None); }
    let val: Value = serde_json::from_slice(raw_body).map_err(|e| format!("解析请求 JSON 失败: {e}"))?;
    let canon = parse_req(from, &val, url_model_hint, url_stream_hint);
    let body = serde_json::to_vec(&emit_req(to, &canon)).map_err(|e| format!("序列化转换后请求失败: {e}"))?;
    let new_path_and_query = target_endpoint_path(to, &canon.model, canon.stream);
    Ok(Some(ConvertedRequest { body, model: canon.model, is_stream: canon.stream, new_path_and_query }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_dialect_returns_passthrough_none() {
        assert!(is_passthrough_dialect(ProtocolDialect::OpenAiChat, ProtocolDialect::OpenAiChat));
        let res = convert_request_if_needed(ProtocolDialect::AnthropicMessages, ProtocolDialect::AnthropicMessages, br#"{"model":"m1"}"#, None, false).unwrap();
        assert!(res.is_none());
    }

    #[test]
    fn anthropic_to_openai_chat_request_and_sse_tool_calls_roundtrip() {
        let req = json!({"model":"model-alpha","max_tokens":256,"system":"be concise","stream":true,"messages":[{"role":"user","content":[{"type":"text","text":"hi"}]}],"tools":[{"name":"lookup","description":"find","input_schema":{"type":"object"}}]});
        let conv = convert_request_if_needed(ProtocolDialect::AnthropicMessages, ProtocolDialect::OpenAiChat, &serde_json::to_vec(&req).unwrap(), None, false).unwrap().unwrap();
        assert_eq!(conv.new_path_and_query, "/v1/chat/completions");
        let v: Value = serde_json::from_slice(&conv.body).unwrap();
        assert_eq!((v["stream_options"]["include_usage"].as_bool(), v["messages"][0]["role"].as_str(), v["tools"][0]["function"]["name"].as_str()), (Some(true), Some("system"), Some("lookup")));

        let mut sse = DialectSseAdapter::new(ProtocolDialect::OpenAiChat, ProtocolDialect::AnthropicMessages, "model-alpha");
        let mut out = sse.feed_chunk(b"data: {\"id\":\"c1\",\"model\":\"model-alpha\",\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\r\n\r\n");
        out.extend_from_slice(&sse.feed_chunk(b"data: {\"id\":\"c1\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"q\\\":\"}}]}}]}\n\n"));
        out.extend_from_slice(&sse.feed_chunk(b"data: {\"id\":\"c1\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"rust\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n"));
        out.extend_from_slice(&sse.feed_chunk(b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\ndata: [DONE]\n\n"));
        out.extend_from_slice(&sse.finish());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("event: message_start") && text.contains("\"text\":\"Hello\"") && text.contains("\"type\":\"tool_use\"") && text.contains("input_json_delta") && text.contains("\"stop_reason\":\"tool_use\"") && text.contains("event: message_stop"));
    }

    #[test]
    fn gemini_multi_part_tool_calls_and_multiline_sse_error_passthrough() {
        let gem_resp = json!({"candidates":[{"content":{"parts":[{"text":"checking "},{"functionCall":{"name":"read_file","args":{"path":"a.rs"}}}]}}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":3}});
        let anth = convert_non_stream_response(ProtocolDialect::GeminiNative, ProtocolDialect::AnthropicMessages, &serde_json::to_vec(&gem_resp).unwrap()).unwrap();
        let va: Value = serde_json::from_slice(&anth).unwrap();
        assert_eq!(va["stop_reason"].as_str(), Some("tool_use"));
        assert_eq!(va["content"][1]["type"].as_str(), Some("tool_use"));
        assert_eq!(va["content"][1]["name"].as_str(), Some("read_file"));

        let mut sse = DialectSseAdapter::new(ProtocolDialect::OpenAiChat, ProtocolDialect::AnthropicMessages, "m1");
        let chunk = b"event: error\ndata: {\"error\":\ndata: {\"message\":\"rate limited\"}}\n\n";
        let out = String::from_utf8(sse.feed_chunk(chunk)).unwrap();
        assert!(out.contains("event: error") && out.contains("rate limited"));
    }
}
