//! End-to-End Integration Tests:
//! 1. Multi-Plan Heterogeneous Concurrent Streaming (Claude->OpenAiChat + Codex->OpenAiResponses)
//! 2. Zero-Content SQLite Ledger Verification (exact token/TTFT counts, ZERO prompt/secret bytes)
//! 3. Doctor persisted `secret_handle` -> `upsert_plan` -> `resolve_plan_secret` roundtrip
//! 4. L2 On-Demand Gateway Auto-Exit respecting `InFlightStreamGuard`

use crate::agy_proxy::serve_proxy_on_listener;
use crate::config::AppPaths;
use crate::doctor_harness::analyze_and_probe_third_party_doc;
use crate::gateway::router::{in_flight_stream_count, InFlightStreamGuard};
use crate::plan_types::{PlanKind, ProtocolDialect, QuotaTrackerSpec};
use crate::plans::{bind_client_plan, resolve_plan_secret, upsert_plan, UpsertPlanInput};
use crate::usage_ledger::{ledger_db_path, query_recent_events, query_usage_summary};
use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_sse_server(
    expected_auth_header: &'static str,
    response_sse: &'static str,
) -> (u16, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);

    let handle = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let (mut buf, mut tmp, mut expected_total) = (Vec::new(), [0u8; 4096], None);
        loop {
            let n = sock.read(&mut tmp).await.unwrap();
            if n == 0 { break; }
            buf.extend_from_slice(&tmp[..n]);
            if expected_total.is_none() {
                if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]).to_ascii_lowercase();
                    let cl = hdr_str.lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    expected_total = Some(hdr_end + 4 + cl);
                }
            }
            if expected_total.is_some_and(|tot| buf.len() >= tot) { break; }
        }
        let req_text = String::from_utf8_lossy(&buf).to_string();
        assert!(req_text.to_ascii_lowercase().contains(&expected_auth_header.to_ascii_lowercase()));
        cap_clone.lock().unwrap().push(req_text);
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{response_sse}");
        sock.write_all(resp.as_bytes()).await.unwrap();
        let _ = sock.shutdown().await;
    });

    (port, captured, handle)
}

#[tokio::test]
async fn e2e_concurrent_heterogeneous_plans_stream_with_zero_crosstalk_and_zero_content_ledger() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    const SECRET_PROMPT: &str = "SECRET_USER_CODE_SNIPPET_DO_NOT_LOG_998877";
    const CLAUDE_PLAN_KEY: &str = "sk-vendor-claude-secret-1111";
    const CODEX_PLAN_KEY: &str = "sk-vendor-codex-secret-2222";

    let claude_sse = concat!(
        "data: {\"id\":\"chatcmpl_1\",\"model\":\"vendor/claude-sonnet-custom\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Alpha \"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl_1\",\"model\":\"vendor/claude-sonnet-custom\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Beta\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl_1\",\"model\":\"vendor/claude-sonnet-custom\",\"choices\":[],\"usage\":{\"prompt_tokens\":142,\"completion_tokens\":38,\"prompt_tokens_details\":{\"cached_tokens\":12}}}\n\n",
        "data: [DONE]\n\n"
    );
    let codex_sse = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"CodexStreamOK\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_2\",\"model\":\"gpt-custom-pro\",\"status\":\"completed\",\"usage\":{\"input_tokens\":210,\"output_tokens\":64,\"input_tokens_details\":{\"cached_tokens\":20}}}}\n\n"
    );

    let (claude_up_port, claude_reqs, claude_srv) =
        spawn_mock_sse_server("authorization: bearer sk-vendor-claude-secret-1111", claude_sse)
            .await;
    let (codex_up_port, codex_reqs, codex_srv) =
        spawn_mock_sse_server("authorization: bearer sk-vendor-codex-secret-2222", codex_sse)
            .await;

    let mut claude_map = BTreeMap::new();
    claude_map.insert(
        "claude-*".to_string(),
        "vendor/claude-sonnet-custom".to_string(),
    );
    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-claude-oai".into()),
            name: "Vendor OpenAI Chat".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiChat,
            base_url: format!("http://127.0.0.1:{claude_up_port}"),
            raw_api_key: Some(CLAUDE_PLAN_KEY.into()),
            model_mappings: claude_map,
            quota_tracker: QuotaTrackerSpec::None,
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();

    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-codex-resp".into()),
            name: "Vendor Responses Pro".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiResponses,
            base_url: format!("http://127.0.0.1:{codex_up_port}"),
            raw_api_key: Some(CODEX_PLAN_KEY.into()),
            quota_tracker: QuotaTrackerSpec::None,
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();

    bind_client_plan(&paths, "claude", false, Some("plan-claude-oai")).unwrap();
    bind_client_plan(&paths, "codex", false, Some("plan-codex-resp")).unwrap();

    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();
    let gw_paths = paths.clone();
    let gw_task = tokio::spawn(async move {
        let _ = serve_proxy_on_listener(gw_listener, gw_paths).await;
    });

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let claude_payload = serde_json::json!({
        "model": "claude-sonnet-4-5",
        "max_tokens": 256,
        "stream": true,
        "messages": [{"role": "user", "content": SECRET_PROMPT}]
    });
    let codex_payload = serde_json::json!({
        "model": "gpt-custom-pro",
        "stream": true,
        "input": SECRET_PROMPT
    });

    let (claude_res, codex_res) = tokio::join!(
        async {
            let r = http
                .post(format!("http://127.0.0.1:{gw_port}/claude/v1/messages"))
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", "local-placeholder-should-not-leak")
                .json(&claude_payload)
                .send()
                .await
                .unwrap();
            let status = r.status();
            let body = r.text().await.unwrap();
            (status, body)
        },
        async {
            let r = http
                .post(format!("http://127.0.0.1:{gw_port}/codex-managed/v1/responses"))
                .header("authorization", "Bearer local-placeholder-codex")
                .json(&codex_payload)
                .send()
                .await
                .unwrap();
            let status = r.status();
            let body = r.text().await.unwrap();
            (status, body)
        }
    );

    claude_srv.await.unwrap();
    codex_srv.await.unwrap();
    gw_task.abort();

    // 1. Assert Claude received converted Anthropic SSE with zero cross-talk
    assert_eq!(claude_res.0.as_u16(), 200);
    assert!(
        claude_res.1.contains("event: content_block_delta")
            && claude_res.1.contains("Alpha ")
            && claude_res.1.contains("Beta")
            && claude_res.1.contains("event: message_stop")
            && !claude_res.1.contains("CodexStreamOK"),
        "unexpected Claude SSE body:\n{}",
        claude_res.1
    );
    let claude_up_req = &claude_reqs.lock().unwrap()[0];
    assert!(
        claude_up_req.starts_with("POST /v1/chat/completions ")
            && claude_up_req.contains("\"vendor/claude-sonnet-custom\"")
            && !claude_up_req.contains("local-placeholder-should-not-leak"),
        "unexpected upstream Claude request:\n{claude_up_req}"
    );

    // 2. Assert Codex received its native Responses SSE untouched with zero cross-talk
    assert_eq!(codex_res.0.as_u16(), 200);
    assert!(
        codex_res.1.contains("CodexStreamOK")
            && codex_res.1.contains("response.completed")
            && !codex_res.1.contains("Alpha "),
        "unexpected Codex SSE body:\n{}",
        codex_res.1
    );
    let codex_up_req = &codex_reqs.lock().unwrap()[0];
    assert!(
        codex_up_req.starts_with("POST /v1/responses ")
            && codex_up_req.contains("\"gpt-custom-pro\"")
            && !codex_up_req.contains("local-placeholder-codex"),
        "unexpected upstream Codex request:\n{codex_up_req}"
    );

    // 3. Assert SQLite usage ledger recorded both events with exact token counts & TTFT
    // (enqueue_usage_event writes asynchronously on a dedicated background thread).
    let mut events = Vec::new();
    for _ in 0..80 {
        events = query_recent_events(&paths, 10, 0, None, None).unwrap();
        if events.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    assert_eq!(events.len(), 2, "expected 2 ledger events, got {events:?}");
    let ev_claude = events.iter().find(|e| e.plan_id == "plan-claude-oai").unwrap();
    assert_eq!(ev_claude.client_id, "claude");
    assert_eq!(ev_claude.model, "vendor/claude-sonnet-custom");
    assert_eq!((ev_claude.input_tokens, ev_claude.output_tokens, ev_claude.cache_read_tokens), (142, 38, 12));
    assert!(ev_claude.ttft_ms.is_some());
    assert_eq!(ev_claude.status_code, 200);

    let ev_codex = events.iter().find(|e| e.plan_id == "plan-codex-resp").unwrap();
    assert_eq!(ev_codex.client_id, "codex");
    assert_eq!(ev_codex.model, "gpt-custom-pro");
    assert_eq!((ev_codex.input_tokens, ev_codex.output_tokens, ev_codex.cache_read_tokens), (210, 64, 20));
    assert!(ev_codex.ttft_ms.is_some());
    assert_eq!(ev_codex.status_code, 200);

    let summary = query_usage_summary(&paths, 24, None, None).unwrap();
    assert_eq!(summary.total_requests, 2);
    assert_eq!(summary.input_tokens, 352);
    assert_eq!(summary.output_tokens, 102);
    assert!(!summary.series.is_empty());
    assert!(!summary.series[0].label.is_empty());

    // 4. Assert ZERO occurrences of sensitive prompt or API keys in raw SQLite + WAL files
    let db_path = ledger_db_path(&paths);
    let mut raw_bytes = fs::read(&db_path).unwrap();
    let wal_path = db_path.with_file_name("usage_ledger.sqlite-wal");
    if wal_path.exists() {
        raw_bytes.extend_from_slice(&fs::read(&wal_path).unwrap());
    }
    let haystack = String::from_utf8_lossy(&raw_bytes);
    for forbidden in [SECRET_PROMPT, CLAUDE_PLAN_KEY, CODEX_PLAN_KEY] {
        assert!(
            !haystack.contains(forbidden),
            "LEAK DETECTED in usage_ledger.sqlite(-wal): found `{forbidden}`"
        );
    }
}

#[tokio::test]
async fn doctor_persisted_secret_handle_roundtrips_into_upsert_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());
    let raw_key = "sk-doctor-persisted-key-77889900";
    let doc = format!(
        "curl https://api.vendor-demo.example/v1/chat/completions -H \"Authorization: Bearer {raw_key}\""
    );
    let draft = analyze_and_probe_third_party_doc(&paths, &doc, None, false, false)
        .await
        .unwrap();
    let handle = draft.secret_handle.clone().expect("ephemeral/persisted secret handle");
    assert!(handle.starts_with("eph_sec_") || handle.starts_with("sec_"));
    assert!(!serde_json::to_string(&draft).unwrap().contains(raw_key));

    let plan = upsert_plan(
        &paths,
        UpsertPlanInput {
            name: draft.name,
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: draft.protocol,
            base_url: draft.base_url,
            existing_secret_handle: Some(handle),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(plan.secret_handle.starts_with("sec_"));
    assert_eq!(resolve_plan_secret(&paths, &plan).as_deref(), Some(raw_key));
}

#[test]
fn l2_gateway_auto_exit_respects_in_flight_streams() {
    let before = in_flight_stream_count();
    let g = InFlightStreamGuard::acquire();
    assert_eq!(in_flight_stream_count(), before + 1);
    drop(g);
    assert_eq!(in_flight_stream_count(), before);
}

async fn spawn_mock_json_server(
    expected_auth_header: &'static str,
    response_json: &'static str,
) -> (u16, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);

    let handle = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(
            req_text.to_ascii_lowercase().contains(&expected_auth_header.to_ascii_lowercase()),
            "missing expected auth header `{expected_auth_header}` in:\n{req_text}"
        );
        cap_clone.lock().unwrap().push(req_text);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_json.len(),
            response_json
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
        let _ = sock.shutdown().await;
    });
    (port, captured, handle)
}

#[tokio::test]
async fn e2e_streaming_tool_call_conversion_anthropic_over_openai_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let tool_sse = concat!(
        "data: {\"id\":\"chatcmpl_tc\",\"model\":\"vendor-tool-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Checking...\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl_tc\",\"model\":\"vendor-tool-model\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc123\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl_tc\",\"model\":\"vendor-tool-model\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Tokyo\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"id\":\"chatcmpl_tc\",\"choices\":[],\"usage\":{\"prompt_tokens\":55,\"completion_tokens\":21}}\n\n",
        "data: [DONE]\n\n"
    );
    let (up_port, _reqs, srv) =
        spawn_mock_sse_server("authorization: bearer sk-tool-plan-key", tool_sse).await;

    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-oai-tools".into()),
            name: "OpenAI Tools Plan".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiChat,
            base_url: format!("http://127.0.0.1:{up_port}"),
            raw_api_key: Some("sk-tool-plan-key".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    bind_client_plan(&paths, "claude", false, Some("plan-oai-tools")).unwrap();

    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();
    let gw_paths = paths.clone();
    let gw_task = tokio::spawn(async move {
        let _ = serve_proxy_on_listener(gw_listener, gw_paths).await;
    });

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = http
        .post(format!("http://127.0.0.1:{gw_port}/claude/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-5[1m]",
            "max_tokens": 256,
            "stream": true,
            "messages": [{"role": "user", "content": "Weather in Tokyo?"}],
            "tools": [{"name": "get_weather", "description": "weather", "input_schema": {"type": "object"}}]
        }))
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap();

    srv.await.unwrap();
    gw_task.abort();

    assert_eq!(status, 200);
    assert!(
        body.contains("event: content_block_start")
            && body.contains("\"type\":\"tool_use\"")
            && body.contains("\"id\":\"call_abc123\"")
            && body.contains("\"name\":\"get_weather\"")
            && body.contains("\"type\":\"input_json_delta\"")
            && body.contains("Tokyo")
            && body.contains("\"stop_reason\":\"tool_use\"")
            && body.contains("event: message_stop"),
        "unexpected Anthropic streaming tool-call SSE:\n{body}"
    );
}

#[tokio::test]
async fn e2e_third_party_models_lists_for_claude_and_codex_managed() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let claude_models_json =
        r#"{"object":"list","data":[{"id":"vendor-claude-pro","object":"model"}]}"#;
    let codex_models_json =
        r#"{"object":"list","data":[{"id":"vendor-gpt-5","object":"model"}]}"#;
    let (cp, _cr, csrv) =
        spawn_mock_json_server("authorization: bearer sk-models-claude", claude_models_json).await;
    let (xp, _xr, xsrv) =
        spawn_mock_json_server("authorization: bearer sk-models-codex", codex_models_json).await;

    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-m-claude".into()),
            name: "Claude Vendor".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiChat,
            base_url: format!("http://127.0.0.1:{cp}"),
            raw_api_key: Some("sk-models-claude".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-m-codex".into()),
            name: "Codex Vendor".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiResponses,
            base_url: format!("http://127.0.0.1:{xp}"),
            raw_api_key: Some("sk-models-codex".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    bind_client_plan(&paths, "claude", false, Some("plan-m-claude")).unwrap();
    bind_client_plan(&paths, "codex", false, Some("plan-m-codex")).unwrap();

    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();
    let gw_paths = paths.clone();
    let gw_task = tokio::spawn(async move {
        let _ = serve_proxy_on_listener(gw_listener, gw_paths).await;
    });

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let r_claude: serde_json::Value = http
        .get(format!("http://127.0.0.1:{gw_port}/claude/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let r_codex: serde_json::Value = http
        .get(format!("http://127.0.0.1:{gw_port}/codex-managed/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    csrv.await.unwrap();
    xsrv.await.unwrap();
    gw_task.abort();

    assert_eq!(
        r_claude["data"][0]["id"].as_str(),
        Some(crate::agy_proxy::encode_claude_wire_model_id("vendor-claude-pro").as_str())
    );
    assert_eq!(r_claude["data"][0]["display_name"].as_str(), Some("vendor-claude-pro"));
    assert_eq!(r_codex["data"][0]["id"].as_str(), Some("vendor-gpt-5"));
    assert!(r_claude.get("choices").is_none());
    assert!(r_codex.get("output").is_none());
}

#[tokio::test]
async fn e2e_cli_claude_cli_routes_independently_from_desktop_claude() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let desktop_sse = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"d1\",\"model\":\"desktop-m\",\"usage\":{\"input_tokens\":5,\"output_tokens\":0}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"DESKTOP_OK\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let cli_sse = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"c1\",\"model\":\"cli-m\",\"usage\":{\"input_tokens\":7,\"output_tokens\":0}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"CLI_OK\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    let (dp, _dr, dsrv) = spawn_mock_sse_server("x-api-key: sk-desktop-only", desktop_sse).await;
    let (cp, _cr, csrv) = spawn_mock_sse_server("x-api-key: sk-cli-only", cli_sse).await;

    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-desktop-claude".into()),
            name: "Desktop Claude".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::AnthropicMessages,
            base_url: format!("http://127.0.0.1:{dp}"),
            raw_api_key: Some("sk-desktop-only".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-cli-claude".into()),
            name: "CLI Claude".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::AnthropicMessages,
            base_url: format!("http://127.0.0.1:{cp}"),
            raw_api_key: Some("sk-cli-only".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    bind_client_plan(&paths, "claude", false, Some("plan-desktop-claude")).unwrap();
    bind_client_plan(&paths, "claude-cli", true, Some("plan-cli-claude")).unwrap();

    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();
    let gw_paths = paths.clone();
    let gw_task = tokio::spawn(async move {
        let _ = serve_proxy_on_listener(gw_listener, gw_paths).await;
    });

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let payload = serde_json::json!({
        "model": "claude-sonnet-4-5",
        "max_tokens": 64,
        "stream": true,
        "messages": [{"role": "user", "content": "hi"}]
    });

    let body_cli = http
        .post(format!("http://127.0.0.1:{gw_port}/cli/claude-cli/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&payload)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let body_desktop = http
        .post(format!("http://127.0.0.1:{gw_port}/claude/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&payload)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();

    csrv.await.unwrap();
    dsrv.await.unwrap();
    gw_task.abort();

    assert!(body_cli.contains("CLI_OK") && !body_cli.contains("DESKTOP_OK"));
    assert!(body_desktop.contains("DESKTOP_OK") && !body_desktop.contains("CLI_OK"));
}

#[tokio::test]
async fn e2e_proxy_health_reports_live_in_flight_streams_and_blocks_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());

    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();
    let gw_paths = paths.clone();
    let gw_task = tokio::spawn(async move {
        let _ = serve_proxy_on_listener(gw_listener, gw_paths).await;
    });

    // Wait briefly for serve_proxy_on_listener to write gateway-endpoint.json
    for _ in 0..30 {
        if crate::agy_proxy::read_gateway_endpoint_port(&paths) == Some(gw_port) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let plist = crate::agy_proxy::gateway_plist_path(&paths);
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        fs::write(&plist, b"<plist/>").unwrap();
    }

    // Hold an active stream guard and verify `/__tako_proxy_health` reports in_flight_streams > 0
    // and `stop_gateway_service_if_unused` refuses to remove the plist/shut down!
    let guard = InFlightStreamGuard::acquire();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let health: serde_json::Value = http
        .get(format!("http://127.0.0.1:{gw_port}/__tako_proxy_health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(health["in_flight_streams"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(health["idle_ms"].as_u64(), Some(0));

    let p_query = paths.clone();
    let activity = tokio::task::spawn_blocking(move || {
        crate::agy_proxy::query_gateway_daemon_activity(&p_query)
    })
    .await
    .unwrap()
    .unwrap();
    assert!(activity.0 >= 1);

    let p_stop = paths.clone();
    tokio::task::spawn_blocking(move || {
        crate::agy_proxy::stop_gateway_service_if_unused(&p_stop)
    })
    .await
    .unwrap()
    .unwrap();
    #[cfg(not(target_os = "windows"))]
    assert!(
        crate::agy_proxy::gateway_plist_path(&paths).exists(),
        "plist must NOT be removed while in_flight_streams > 0"
    );

    drop(guard);
    gw_task.abort();
}

#[test]
fn pure_third_party_plan_enables_desktop_and_cli_without_tako_main_key() {
    use crate::adapters::{get_adapter, AppId, AppMode};
    use crate::cli_tools::{set_cli_tool_mode_for_paths, CliToolId};

    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_test(tmp.path());
    assert!(crate::config::read_main_api_key(&paths).is_none());

    upsert_plan(
        &paths,
        UpsertPlanInput {
            id: Some("plan-pure-3p".into()),
            name: "Pure 3P Vendor".into(),
            kind: PlanKind::ThirdPartyTokenPlan,
            protocol: ProtocolDialect::OpenAiChat,
            base_url: "https://api.vendor-pure.example".into(),
            raw_api_key: Some("sk-pure-3p-secret".into()),
            enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    bind_client_plan(&paths, "claude", false, Some("plan-pure-3p")).unwrap();
    bind_client_plan(&paths, "codex", false, Some("plan-pure-3p")).unwrap();
    bind_client_plan(&paths, "workbuddy", false, Some("plan-pure-3p")).unwrap();
    bind_client_plan(&paths, "antigravity", false, Some("plan-pure-3p")).unwrap();
    bind_client_plan(&paths, "claude-cli", true, Some("plan-pure-3p")).unwrap();

    for app_id in [AppId::Claude, AppId::Codex, AppId::WorkBuddy, AppId::Antigravity] {
        get_adapter(app_id).apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(get_adapter(app_id).read_mode(&paths), AppMode::Tako);
    }

    set_cli_tool_mode_for_paths(&paths, CliToolId::ClaudeCli, AppMode::Tako).unwrap();
    let cli_settings = fs::read_to_string(paths.home.join(".claude").join("settings.json")).unwrap();
    assert!(cli_settings.contains("/cli/claude-cli"));
    assert!(cli_settings.contains("sk-tako-local-plan-router"));
}
