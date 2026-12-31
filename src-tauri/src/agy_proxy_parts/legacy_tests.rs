#![allow(unused_imports)]
use super::*;
use super::catalog_options::*;
use super::codex_catalog::*;
use super::daemon::*;
use super::pricing::*;
use super::proxy_handler::*;
use crate::adapters::{get_adapter, AppId, AppMode};
use crate::config::{
    catalog_cred_tag_for_main_key, catalog_credential_tag,
    effective_agy_api_key, extract_preset_string_list, prune_orphan_catalog_buckets,
    read_any_persisted_catalog_body, read_main_api_key, read_persisted_catalog_bucket,
    read_persisted_client_presets, read_switch_auth, read_switch_state,
    remove_persisted_catalog_bucket, write_atomic, write_persisted_catalog_bucket, AppPaths,
    CatalogCapabilityDef, CatalogCapabilityTagDef, ClientModelFilter, ModelFilterMode, ProxyMode,
    UiMode,
};
use crate::network::{self, EffectiveRoute};
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Body as HttpBody, Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use reqwest::{Client, Method};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream as TokioTcpStream};
use tokio::sync::{Mutex, Notify, RwLock};

    #[test]
    fn parse_pricing_metadata_extracts_reasoning_levels_and_image_flag() {
        let pricing_json = json!({
            "data": [
                {
                    "model_name": "gemini-3.8-flash",
                    "reasoning_levels": ["HIGH", "low", "medium", "low", "unknown"]
                },
                {
                    "model_name": "swe-2",
                    "reasoning_levels": ["max", "medium", "high"],
                    "description": "SWE coding model"
                },
                {
                    "model_name": "gemini-3.1-flash-image"
                },
                {
                    "model_name": "gpt-6.2-sol",
                    "reasoning_levels": null
                }
            ]
        });

        let parsed = parse_pricing_metadata(&pricing_json);
        assert!(parsed.has_flash_image);
        assert_eq!(
            parsed.descriptions.get("swe-2").map(String::as_str),
            Some("SWE coding model")
        );
        assert_eq!(
            parsed.reasoning_levels.get("gemini-3.8-flash"),
            Some(&vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string()
            ])
        );
        assert_eq!(
            parsed.reasoning_levels.get("swe-2"),
            Some(&vec![
                "medium".to_string(),
                "high".to_string(),
                "max".to_string()
            ])
        );
        assert!(!parsed.reasoning_levels.contains_key("gpt-6.2-sol"));
    }

    #[test]
    fn expand_models_catalog_creates_effort_variants_and_routes() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-3.8-flash", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]},
                {"model_name": "gemini-3.1-flash-image"}
            ]
        }));

        let upstream = json!({
            "models": [
                {
                    "name": "models/gemini-3.8-flash",
                    "displayName": "gemini-3.8-flash",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/gemini-3.1-pro-preview",
                    "displayName": "gemini-3.1-pro-preview",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/swe-2",
                    "displayName": "swe-2",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                },
                {
                    "name": "models/claude-opus-4-6",
                    "displayName": "claude-opus-4-6",
                    "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
                }
            ]
        });

        let (expanded, routes) = expand_models_catalog(upstream, &pricing);
        let list = expanded["models"].as_array().unwrap();
        let names: Vec<&str> = list
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        let displays: Vec<&str> = list
            .iter()
            .map(|m| m["displayName"].as_str().unwrap())
            .collect();

        assert!(names.contains(&"models/gemini-3.8-flash-low"));
        assert!(names.contains(&"models/gemini-3.8-flash-medium"));
        assert!(names.contains(&"models/gemini-3.8-flash-high"));
        assert!(names.contains(&"models/gemini-3.1-pro-low"));
        assert!(names.contains(&"models/gemini-3.1-pro-high"));
        assert!(names.contains(&"models/swe-2-medium"));
        assert!(names.contains(&"models/swe-2-high"));
        assert!(names.contains(&"models/swe-2-max"));
        assert!(names.contains(&"models/claude-opus-4-6"));
        assert!(names.contains(&"models/gemini-3.1-flash-image"));

        assert!(displays.contains(&"Gemini 3.8 Flash (Low)"));
        assert!(displays.contains(&"Gemini 3.8 Flash (Medium)"));
        assert!(displays.contains(&"Gemini 3.8 Flash (High)"));
        assert!(displays.contains(&"Gemini 3.1 Pro (Low)"));
        assert!(displays.contains(&"Gemini 3.1 Pro (High)"));
        assert!(displays.contains(&"SWE-2 (Max)"));
        assert!(displays.contains(&"Claude Opus 4.6"));

        assert_eq!(
            routes.get("gemini-3.8-flash-high"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.8-flash".to_string(),
                effort: "high".to_string()
            })
        );
        assert_eq!(
            routes.get("gemini-3.1-pro-low"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
        assert_eq!(
            routes.get("gemini-3.1-pro-preview-low"),
            Some(&SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
    }

    #[test]
    fn future_catalog_drives_desktop_caps_defaults_and_cache() {
        let id = "gpt-9.2-orbit";
        let catalog = json!({"schema_version": 2, "models": [{
            "id": id, "capability": "chat", "endpoints": ["openai", "openai-response", "anthropic"],
            "supported_clients": ["claude", "codex", "workbuddy"],
            "reasoning_levels": ["none", "off", "minimal", "medium", "xhigh", "max"],
            "default_reasoning_level": "minimal"
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        assert_eq!(pricing.reasoning_levels[id], ["off", "none", "minimal", "medium", "xhigh", "max"]);
        let upstream = synthesize_v1_models_from_unified_catalog(&catalog);
        let filter = ClientModelFilter { mode: ModelFilterMode::All, enabled_ids: vec![] };
        let claude = build_claude_models_catalog(&upstream, &pricing);
        let inference = build_claude_inference_models(&claude, &filter);
        assert!(inference.as_array().unwrap().iter().any(|entry| entry["maxEffort"] == "max" && entry["name"] == encode_claude_wire_model_id(id)), "{inference}");
        let codex = build_codex_models_catalog(&upstream, &pricing, None);
        let entry = codex["models"].as_array().unwrap().iter().find(|row| row["slug"] == id).unwrap();
        assert_eq!(entry["default_reasoning_level"], "minimal");
        let levels: Vec<_> = entry["supported_reasoning_levels"].as_array().unwrap().iter()
            .map(|level| level["effort"].as_str().unwrap()).collect();
        assert_eq!(levels, ["none", "minimal", "medium", "xhigh", "max"]);
        assert_eq!(latest_codex_series_ids([id, "gpt-9.10-orbit", "gpt-10-mini"]), ["gpt-9.10-orbit"]);
        let wb = build_workbuddy_model_options(&upstream, &pricing, &HashMap::new(), &filter);
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        write_workbuddy_catalog_cache(&paths, &wb).unwrap();
        let specs = load_workbuddy_model_catalog(&paths, &filter).unwrap();
        let spec = specs.iter().find(|spec| spec.id == id).unwrap();
        assert_eq!(spec.default_reasoning_level.as_deref(), Some("minimal"));
        assert_eq!(spec.effort_levels, ["off", "minimal", "medium", "xhigh", "max"]);
    }

    type AgyMetadataLog = Arc<Mutex<Vec<(String, hyper::HeaderMap)>>>;

    async fn mock_agy_upstream(
        server_catalog: Arc<RwLock<Value>>,
        server_listing: Arc<RwLock<Value>>,
        server_calls: Arc<Mutex<Vec<(String, Value)>>>,
    ) -> (String, tokio::task::JoinHandle<()>, AgyMetadataLog) {
        let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", backend.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let metadata = Arc::clone(&requests);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = backend.accept().await {
                let snapshot = Arc::clone(&server_catalog);
                let listing = Arc::clone(&server_listing);
                let captured = Arc::clone(&server_calls);
                let metadata = Arc::clone(&metadata);
                tokio::spawn(async move {
                    let service = service_fn(move |req: Request<Incoming>| {
                        let snapshot = Arc::clone(&snapshot);
                        let listing = Arc::clone(&listing);
                        let captured = Arc::clone(&captured);
                        let metadata = Arc::clone(&metadata);
                        async move {
                            let is_listing = req.uri().path() == "/v1beta/models";
                            if is_listing || matches!(req.uri().path(), "/api/catalog" | "/api/catalog/me") {
                                metadata.lock().await.push((req.uri().to_string(), req.headers().clone()));
                            }
                            let response = match req.uri().path() {
                                "/api/catalog" | "/api/catalog/me" => snapshot.read().await.clone(),
                                "/v1beta/models" => listing.read().await.clone(),
                                "/api/perf-metrics/summary" | "/api/pricing/aihot-leaderboard" | "/api/pricing" => json!({}),
                                _ => {
                                    let uri = req.uri().to_string();
                                    let data = req.into_body().collect().await.unwrap().to_bytes();
                                    let body: Value = serde_json::from_slice(&data).unwrap();
                                    captured.lock().await.push((uri, body));
                                    json!({"ok":true})
                                }
                            };
                            let status = match (response.is_null(), is_listing) {
                                (false, true) if response == 503 => StatusCode::SERVICE_UNAVAILABLE,
                                (true, true) => StatusCode::FORBIDDEN,
                                (true, false) => StatusCode::SERVICE_UNAVAILABLE,
                                (false, _) => StatusCode::OK,
                            };
                            Ok::<_, Infallible>(Response::builder().status(status).header("content-type", "application/json")
                                .body(full_body(response.to_string())).unwrap())
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        (base, server, requests)
    }

    #[test]
    fn gateway_readiness_requires_a_successful_probe() {
        assert!(wait_for_gateway(|| false, Duration::ZERO).is_err());
        let mut attempts = 0;
        wait_for_gateway(|| { attempts += 1; attempts == 3 }, Duration::ZERO).unwrap();
        assert_eq!(attempts, 3);
    }

    #[test]
    fn gateway_wait_handles_slow_start_and_attributes_root_causes() {
        // 1. Slow startup past the legacy 15-attempt window succeeds cleanly.
        let mut slow_attempts = 0usize;
        let res = wait_for_gateway_ready_or_diagnose(
            40,
            Duration::ZERO,
            || {
                slow_attempts += 1;
                if slow_attempts == 25 {
                    GatewayProbeOutcome::CurrentVersion
                } else {
                    GatewayProbeOutcome::Unreachable {
                        detail: "ConnectionRefused".to_string(),
                    }
                }
            },
            || None,
            || {},
        );
        assert!(res.is_ok());
        assert_eq!(slow_attempts, 25);

        // 2. Port occupied by non-Tako service -> `port_occupied`.
        let occupied = wait_for_gateway_ready_or_diagnose(
            3,
            Duration::ZERO,
            || GatewayProbeOutcome::PortOccupied {
                detail: "non-tako response: HTTP/1.1 404 Not Found".to_string(),
            },
            || None,
            || {},
        )
        .expect_err("occupied port must fail");
        assert_eq!(occupied.reason, "port_occupied");
        assert!(occupied.detail.contains("404"));
        assert!(format_gateway_not_ready_message(&occupied).contains("端口被其他程序占用"));

        // 3. Stale older Tako gateway holding port -> `stale_gateway` with version detail.
        let stale = wait_for_gateway_ready_or_diagnose(
            3,
            Duration::ZERO,
            || GatewayProbeOutcome::StaleTakoGateway {
                version: Some("2.4.27".to_string()),
                protocol_rev: Some(9),
                exe_mtime: Some(1700000000),
                pid: Some(9876),
            },
            || None,
            || {},
        )
        .expect_err("stale gateway must fail with stale_gateway diagnosis");
        assert_eq!(stale.reason, "stale_gateway");
        assert!(stale.detail.contains("stale_ver=2.4.27"));
        assert!(stale.detail.contains("pid=9876"));
        assert!(format_gateway_not_ready_message(&stale).contains("旧版 Tako 网关"));

        // 4. Terminal bind permission error fast-fails without stalling full wait window.
        let mut bind_attempts = 0usize;
        let bind_err = wait_for_gateway_ready_or_diagnose(
            40,
            Duration::ZERO,
            || {
                bind_attempts += 1;
                GatewayProbeOutcome::Unreachable {
                    detail: "ConnectionRefused".to_string(),
                }
            },
            || {
                Some(GatewayFailureDiagnosis {
                    reason: "bind_failed",
                    detail: "bind 127.0.0.1:18419 PermissionDenied (os=Some(10013))".to_string(),
                })
            },
            || {},
        )
        .expect_err("terminal bind error must fail");
        assert_eq!(bind_err.reason, "bind_failed");
        assert_eq!(bind_attempts, 3);
        assert!(bind_err.detail.contains("10013"));

        // 5. Pure unreachable without bind error -> `health_timeout`.
        let timeout_err = wait_for_gateway_ready_or_diagnose(
            4,
            Duration::ZERO,
            || GatewayProbeOutcome::Unreachable {
                detail: "TimedOut: operation timed out".to_string(),
            },
            || None,
            || {},
        )
        .expect_err("unreachable gateway must time out");
        assert_eq!(timeout_err.reason, "health_timeout");
        assert!(timeout_err.detail.contains("TimedOut"));
    }

    #[tokio::test]
    async fn gateway_health_probe_bypasses_system_proxy_and_serves_current_binary() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(listener, paths).await;
        });

        let expected_mtime = std::env::current_exe()
            .ok()
            .and_then(|p| file_mtime_secs(&p));
        let outcome = tokio::task::spawn_blocking(move || {
            let mut last = GatewayProbeOutcome::Unreachable {
                detail: "init".into(),
            };
            for _ in 0..20 {
                last = probe_gateway_health(port, expected_mtime);
                if last == GatewayProbeOutcome::CurrentVersion {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            (last, is_proxy_healthy(port), is_proxy_healthy_current_version(port))
        })
        .await
        .unwrap();
        server.abort();

        assert_eq!(outcome.0, GatewayProbeOutcome::CurrentVersion);
        assert!(outcome.1);
        assert!(outcome.2);
    }

    #[test]
    fn reclaimable_gateway_cmdline_guard_never_matches_mcp_or_gui_processes() {
        assert!(is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch gateway-proxy"
        ));
        assert!(is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch agy-proxy --port 18419"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch mcp-server"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/usr/local/bin/other-server gateway-proxy"
        ));
    }

    #[test]
    fn reclaimable_gateway_cmdline_never_matches_external_magpie_gateway() {
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/usr/local/bin/magpie serve --web=127.0.0.1:18419"
        ));
        assert!(!is_reclaimable_gateway_proxy_cmdline(
            "/opt/homebrew/bin/magpie gateway --port 18419"
        ));
    }

    #[test]
    fn select_gateway_port_avoids_external_occupant_and_never_reclaims_it() {
        let mut inspected = Vec::new();
        let choice = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| {
                inspected.push(port);
                match port {
                    18419 => GatewayPortStatus::OccupiedByOther {
                        detail: "non-tako response: HTTP/1.1 200 OK magpie".into(),
                    },
                    18420 => GatewayPortStatus::OccupiedByOther {
                        detail: "non-http listener on port".into(),
                    },
                    _ => GatewayPortStatus::Free,
                }
            },
            || panic!("ephemeral allocator must not be called when a fallback candidate is free"),
        )
        .unwrap();
        assert_eq!(choice.port, 18421);
        assert!(!choice.already_running);
        assert!(!choice.reclaim_stale);
        assert_eq!(inspected, vec![18419, 18420, 18421]);
    }

    #[test]
    fn select_gateway_port_reuses_current_tako_gateway_and_reclaims_only_preferred_stale() {
        let reused = select_gateway_port_with(
            18519,
            &HashSet::new(),
            |port| {
                if port == 18519 {
                    GatewayPortStatus::CurrentGateway
                } else {
                    GatewayPortStatus::Free
                }
            },
            || None,
        )
        .unwrap();
        assert_eq!(
            reused,
            GatewayPortChoice {
                port: 18519,
                already_running: true,
                reclaim_stale: false
            }
        );

        let stale_preferred = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| {
                if port == 18419 {
                    GatewayPortStatus::StaleGateway
                } else {
                    GatewayPortStatus::Free
                }
            },
            || None,
        )
        .unwrap();
        assert_eq!(
            stale_preferred,
            GatewayPortChoice {
                port: 18419,
                already_running: false,
                reclaim_stale: true
            }
        );

        // A stale tako gateway on a fallback port is skipped (never killed off the preferred port).
        let stale_fallback = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |port| match port {
                18419 => GatewayPortStatus::OccupiedByOther {
                    detail: "external".into(),
                },
                18420 => GatewayPortStatus::StaleGateway,
                _ => GatewayPortStatus::Free,
            },
            || None,
        )
        .unwrap();
        assert_eq!(stale_fallback.port, 18421);
        assert!(!stale_fallback.reclaim_stale);
    }

    #[test]
    fn select_gateway_port_uses_ephemeral_when_fallback_span_full_and_errors_when_none() {
        let ephemeral = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |_| GatewayPortStatus::OccupiedByOther {
                detail: "external".into(),
            },
            || Some(50000),
        )
        .unwrap();
        assert_eq!(ephemeral.port, 50000);

        let err = select_gateway_port_with(
            18419,
            &HashSet::new(),
            |_| GatewayPortStatus::OccupiedByOther {
                detail: "external".into(),
            },
            || None,
        )
        .expect_err("must fail when every candidate and ephemeral allocation fail");
        assert_eq!(err.reason, "port_occupied");
        assert!(err.detail.contains("18419"));
    }

    #[test]
    fn gateway_endpoint_file_round_trip_and_initial_port_resolution() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        assert_eq!(initial_gateway_port(&paths, None), DEFAULT_GATEWAY_PORT);
        write_gateway_endpoint(&paths, 18519, None).unwrap();
        assert_eq!(read_gateway_endpoint_port(&paths), Some(18519));
        assert_eq!(initial_gateway_port(&paths, None), 18519);
        // Explicit state preference overrides a stale endpoint with a different preference.
        assert_eq!(initial_gateway_port(&paths, Some(19000)), 19000);
        // Matching preferred value reuses the persisted fallback port.
        write_gateway_endpoint(&paths, 18525, Some(19000)).unwrap();
        assert_eq!(initial_gateway_port(&paths, Some(19000)), 18525);
        // Invalid (<1024) persisted ports are ignored.
        fs::write(gateway_endpoint_path(&paths), r#"{"port":80}"#).unwrap();
        assert_eq!(read_gateway_endpoint_port(&paths), None);
        assert_eq!(initial_gateway_port(&paths, None), DEFAULT_GATEWAY_PORT);
        // Legacy v2.4.x gateway-endpoint.json without shutdown_token deserializes cleanly.
        fs::write(gateway_endpoint_path(&paths), r#"{"port":18530,"preferred":18419}"#).unwrap();
        let legacy = read_gateway_endpoint(&paths).expect("legacy endpoint must deserialize");
        assert_eq!(legacy.port, 18530);
        assert_eq!(legacy.preferred, Some(18419));
        assert!(legacy.shutdown_token.is_none());
    }

    #[tokio::test]
    async fn proxy_shutdown_endpoint_blocks_csrf_and_requires_valid_token() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let direct = Client::builder().no_proxy().build().unwrap();
        let paths_srv = paths.clone();
        let srv = tokio::spawn(async move {
            serve_proxy_on_listener_with_client(listener, paths_srv, direct).await
        });

        // Wait briefly for server to persist gateway-endpoint.json with 0600 permissions.
        let mut endpoint = None;
        for _ in 0..40 {
            if let Some(ep) = read_gateway_endpoint(&paths) {
                if ep.port == port && ep.shutdown_token.as_deref().is_some_and(|t| t.len() == 64) {
                    endpoint = Some(ep);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let ep = endpoint.expect("server must persist 64-hex shutdown_token in gateway-endpoint.json");
        let token = ep.shutdown_token.clone().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(gateway_endpoint_path(&paths)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let client = Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}{AGY_PROXY_SHUTDOWN_PATH}");

        // 1. Missing token -> 403 and server stays alive.
        let r1 = client.post(&url).send().await.unwrap();
        assert_eq!(r1.status(), StatusCode::FORBIDDEN);
        assert!(!srv.is_finished());

        // 2. Wrong token -> 403 and server stays alive.
        let r2 = client
            .post(&url)
            .header("X-Tako-Shutdown-Token", "0".repeat(64))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::FORBIDDEN);
        assert!(!srv.is_finished());

        // 3. Valid token BUT browser Origin / Referer / Sec-Fetch-Site header -> 403 and server stays alive!
        for (hdr, val) in [
            ("Origin", "https://evil.example"),
            ("Referer", "https://evil.example/attack"),
            ("Sec-Fetch-Site", "cross-site"),
        ] {
            let r = client
                .post(&url)
                .header("X-Tako-Shutdown-Token", &token)
                .header(hdr, val)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "must reject browser header {hdr}");
            assert!(!srv.is_finished());
        }

        // 4. Valid token with NO browser headers -> 200 and server shuts down cleanly!
        let r_ok = client
            .post(&url)
            .header("X-Tako-Shutdown-Token", &token)
            .send()
            .await
            .unwrap();
        assert_eq!(r_ok.status(), StatusCode::OK);
        let joined = tokio::time::timeout(Duration::from_secs(2), srv)
            .await
            .expect("proxy server must terminate after authenticated shutdown")
            .unwrap();
        assert!(joined.is_ok());
    }

    #[test]
    fn dynamic_gateway_urls_track_resolved_port_and_keep_legacy_detection() {
        assert_eq!(local_gateway_url_for_port(18519), "http://127.0.0.1:18519");
        assert_eq!(
            gateway_route_url_for_port(18519, "/claude"),
            "http://127.0.0.1:18519/claude"
        );
        assert_eq!(
            gateway_route_url_for_port(18519, "/codex-managed/v1"),
            "http://127.0.0.1:18519/codex-managed/v1"
        );
        assert_eq!(
            gateway_route_url_for_port(18519, "/workbuddy/v1/chat/completions"),
            "http://127.0.0.1:18519/workbuddy/v1/chat/completions"
        );
        assert!(is_local_tako_gateway_url("http://127.0.0.1:18419/claude"));
        assert!(is_tako_gateway_route_url(
            "http://127.0.0.1:18419/codex-managed/v1",
            "/codex-managed/v1"
        ));
        assert!(!is_local_tako_gateway_url("http://127.0.0.1:18989/v1"));
        assert!(!is_tako_gateway_route_url(
            "http://127.0.0.1:18419/codex/v1",
            "/codex-managed/v1"
        ));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn launch_agent_plist_pins_resolved_port() {
        let plist = render_gateway_launch_agent_plist(
            "/Applications/Tako Switch.app/Contents/MacOS/tako-switch",
            18519,
        );
        assert!(plist.contains("<string>gateway-proxy</string>"));
        assert!(plist.contains("<string>--port</string>"));
        assert!(plist.contains("<string>18519</string>"));
        assert!(!plist.contains("<string>18419</string>"));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn launch_agent_plist_reports_changes_and_restores_previous_state_on_failure() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let plist_path = gateway_plist_path(&paths);
        assert!(!plist_path.exists());

        let (_, _, changed_first) = write_gateway_launch_agent_for_port(&paths, 18419).unwrap();
        assert!(changed_first);
        let previous = fs::read(&plist_path).unwrap();
        let (_, _, changed_same) = write_gateway_launch_agent_for_port(&paths, 18419).unwrap();
        assert!(!changed_same, "unchanged plist must not force a LaunchAgent reload");

        let (_, _, changed_new_port) =
            write_gateway_launch_agent_for_port(&paths, 18420).unwrap();
        assert!(changed_new_port);
        assert!(fs::read_to_string(&plist_path)
            .unwrap()
            .contains("<string>18420</string>"));

        restore_gateway_plist_after_failure(&paths, Some(&previous));
        assert_eq!(fs::read(&plist_path).unwrap(), previous);

        restore_gateway_plist_after_failure(&paths, None);
        assert!(!plist_path.exists());
    }

    #[tokio::test]
    async fn strict_health_identity_rejects_magpie_and_coexists_with_tako_gateway() {
        // Fake magpie-like local gateway on its own loopback port.
        let magpie_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let magpie_port = magpie_listener.local_addr().unwrap().port();
        let magpie_server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = magpie_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await;
                let body = r#"{"ok":true,"service":"magpie","version":"0.1.4345"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });

        // Real Tako gateway on another loopback port.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let tako_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tako_port = tako_listener.local_addr().unwrap().port();
        let tako_server = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(tako_listener, paths).await;
        });

        let expected_mtime = std::env::current_exe().ok().and_then(|p| file_mtime_secs(&p));
        let (magpie_healthy, magpie_status, tako_healthy, tako_status, choice) =
            tokio::task::spawn_blocking(move || {
                let mut tako_status = inspect_gateway_port(tako_port, expected_mtime);
                for _ in 0..40 {
                    if tako_status == GatewayPortStatus::CurrentGateway {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                    tako_status = inspect_gateway_port(tako_port, expected_mtime);
                }
                let magpie_status = inspect_gateway_port(magpie_port, expected_mtime);
                let choice = select_gateway_port_with(
                    magpie_port,
                    &HashSet::new(),
                    |port| {
                        if port == magpie_port {
                            GatewayPortStatus::OccupiedByOther {
                                detail: "magpie".into(),
                            }
                        } else {
                            GatewayPortStatus::Free
                        }
                    },
                    || None,
                )
                .unwrap();
                (
                    is_proxy_healthy(magpie_port),
                    magpie_status,
                    is_proxy_healthy(tako_port),
                    tako_status,
                    choice,
                )
            })
            .await
            .unwrap();

        magpie_server.abort();
        tako_server.abort();

        assert!(
            !magpie_healthy,
            "magpie must never be mistaken for the Tako gateway"
        );
        assert!(matches!(
            magpie_status,
            GatewayPortStatus::OccupiedByOther { .. }
        ));
        assert!(tako_healthy);
        assert_eq!(tako_status, GatewayPortStatus::CurrentGateway);
        assert_eq!(choice.port, magpie_port + 1);
    }

    #[tokio::test]
    async fn antigravity_discovery_recovers_persisted_listing_and_routes_but_not_revoked_access() {
        let catalog = json!({
            "schema_version": 2, "etag": "agy-discovery",
            "models": [{"id": "gemini-ready", "vendor": "Google", "capability": "chat",
                "antigravity_native": true, "supported_clients": ["antigravity"],
                "reasoning_levels": ["low", "high"]}],
            "client_presets": {"desktop": {"antigravity": {"recommended_models": ["gemini-ready"]}}}
        });
        let listing = Arc::new(RwLock::new(json!(503)));
        let (base, server, _) = mock_agy_upstream(
            Arc::new(RwLock::new(catalog)), Arc::clone(&listing), Arc::default(),
        ).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut settings = read_switch_state(&paths);
        settings.base_url = base;
        settings.ui_mode = UiMode::Simple;
        settings.agy_api_key = Some("agy-placeholder".into());
        crate::config::save_switch_state(&paths, &settings).unwrap();
        let gateway = || Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: build_metadata_client(true).unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });
        let headers = hyper::HeaderMap::new();
        let discover = async |proxy| handle_models_list(proxy, "/v1beta/models?pageSize=1000", &headers).await;
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(last_agy_discovery_ms(&paths), None);
        *listing.write().await = json!({"models": [{
            "name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]
        }]});
        let warmup = handle_models_list(gateway(), AGY_MODELS_PATH, &headers).await;
        assert_eq!(warmup.status(), StatusCode::OK);
        let expected = warmup.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(last_agy_discovery_ms(&paths), None);
        for bad in [json!(503), json!({"models": []}), json!({"error":"broken"})] {
            *listing.write().await = bad;
            let restarted = gateway();
            let response = discover(Arc::clone(&restarted)).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), expected);
            let routes = restarted.synthetic_routes.read().await;
            assert_eq!(routes.get("gemini-ready-high").unwrap().effort, "high");
            assert!(routes.scope.is_some());
            assert!(last_agy_discovery_ms(&paths).is_some());
        }
        let last_success = last_agy_discovery_ms(&paths);
        *listing.write().await = json!(503);
        settings.agy_api_key = Some("different-placeholder".into());
        crate::config::save_switch_state(&paths, &settings).unwrap();
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        settings.agy_api_key = Some("agy-placeholder".into());
        settings.ui_mode = UiMode::Developer;
        crate::config::save_switch_state(&paths, &settings).unwrap();
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        settings.ui_mode = UiMode::Simple;
        crate::config::save_switch_state(&paths, &settings).unwrap();
        *listing.write().await = Value::Null;
        assert_eq!(discover(gateway()).await.status(), StatusCode::FORBIDDEN);
        *listing.write().await = json!(503);
        assert_eq!(discover(gateway()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(last_agy_discovery_ms(&paths), last_success);
        server.abort();
    }

    #[tokio::test]
    async fn antigravity_ui_intersects_live_listing_on_cold_cached_open_and_revoked_reads() {
        let ids = ["gemini-ready", "gemini-pending", "orbit-pending"];
        let models = ids.map(|id| json!({
            "id": id, "vendor": "Google", "capability": "chat",
            "antigravity_native": true, "supported_clients": ["antigravity"],
            "reasoning_levels": ["low", "high", "xhigh"]
        }));
        let catalog = json!({
            "schema_version": 2, "etag": "ui-1", "models": models,
            "client_presets": {"desktop": {"antigravity": {
                "recommended_models": ids, "featured_models": ids,
                "extra_allowed_models": ["orbit-pending"], "pinned_models": ["orbit-pending"]
            }}}
        });
        let ready = json!({"name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]});
        let listing = Arc::new(RwLock::new(json!({"models": [ready]})));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let catalog = Arc::new(RwLock::new(catalog));
        let (base, server, requests) = mock_agy_upstream(
            Arc::clone(&catalog), Arc::clone(&listing), Arc::clone(&calls),
        ).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("main-placeholder"), None, Some("manual_key")).unwrap();
        let mut state = read_switch_state(&paths);
        state.base_url = base;
        state.agy_api_key = Some("agy-placeholder".into());
        crate::config::save_switch_state(&paths, &state).unwrap();

        for (phase, refresh, expected_hits) in [
            ("cold", false, 1), ("cached", false, 1), ("opened", true, 2), ("revoked", true, 3),
        ] {
            let mut expected = vec![("gemini-ready", vec!["low", "high"])];
            if phase == "opened" {
                *listing.write().await = json!({"models": [ready,
                    {"name":"models/gemini-pending", "supportedEffortLevels":["high"]},
                    {"name":"models/orbit-pending", "supportedEffortLevels":["medium", "xhigh"]}
                ]});
                expected.extend([("gemini-pending", vec!["high"]), ("orbit-pending", vec!["xhigh"])]);
            } else if phase == "revoked" {
                *listing.write().await = json!({"models": [ready]});
            }
            let picker = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, refresh)
                .await.unwrap();
            let mut actual: Vec<_> = picker.models.iter().map(|model| {
                assert!(model.visible && model.recommended, "{phase}: {}", model.id);
                assert_eq!(model.antigravity_custom_slots, Some(0));
                (model.id.as_str(), model.effort_levels.iter().map(String::as_str).collect::<Vec<_>>())
            }).collect();
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "{phase}");
            let seen = requests.lock().await;
            assert_eq!(seen.len(), 2 * expected_hits, "{phase}");
            assert_eq!(seen.iter().filter(|(uri, headers)| uri == "/api/catalog/me"
                && headers.get("authorization").is_some_and(|value| value == "Bearer agy-placeholder")
            ).count(), expected_hits, "{phase} catalog");
            assert_eq!(seen.iter().filter(|(uri, headers)| uri == "/v1beta/models?client=agy"
                && headers.get("x-goog-api-key").is_some_and(|value| value == "agy-placeholder")
            ).count(), expected_hits, "{phase} listing");
        }
        *listing.write().await = Value::Null;
        for refresh in [true, false] {
            let err = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, refresh)
                .await.err().unwrap();
            assert!(err.contains("403"), "{err}");
        }

        *listing.write().await = json!({"models": []});
        catalog.write().await["models"].as_array_mut().unwrap().push(json!({
            "id": "future-image", "capability": "image", "supported_clients": ["antigravity"]
        }));
        let media = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, true)
            .await.unwrap();
        assert_eq!(media.models.len(), 1);
        assert_eq!(media.models[0].id, "future-image");
        assert!(media.models[0].effort_levels.is_empty());

        *catalog.write().await = Value::Null;
        *listing.write().await = json!({"models": [ready]});
        let legacy = fetch_client_models_for_ui_with_refresh(&paths, AppId::Antigravity, true)
            .await.unwrap();
        assert_eq!(legacy.models.len(), 1);
        assert_eq!(legacy.models[0].id, "gemini-ready");
        assert_eq!(legacy.models[0].effort_levels, ["low", "high"]);
        assert!(calls.lock().await.is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn antigravity_presets_cannot_grant_google_routes() {
        for pending in ["gemini-pending", "orbit-pending"] {
            let ids = ["gemini-ready", pending];
            let models: Vec<_> = ids.iter().map(|id| json!({
                "id": id, "vendor": "Google", "capability": "chat",
                "antigravity_native": true, "supported_clients": ["antigravity"],
                "reasoning_levels": ["low", "high", "xhigh"]
            })).collect();
            let mut presets = json!({"recommended_models": ids, "featured_models": ids});
            if !pending.starts_with("gemini-") {
                presets["extra_allowed_models"] = json!([pending]);
                presets["pinned_models"] = json!([pending]);
            }
            let catalog = json!({
                "schema_version": 2, "etag": "presets-1", "models": models,
                "client_presets": {"desktop": {"antigravity": presets}}
            });
            let ready = json!({"name":"models/gemini-ready", "supportedEffortLevels":["low", "high"]});
            let initial = json!({"models": [ready]});
            let pricing = parse_pricing_metadata(&catalog);
            let picker = build_antigravity_model_options(
                &initial, &pricing, &HashMap::new(), &ClientModelFilter::default_antigravity(),
            );
            let listing = Arc::new(RwLock::new(initial.clone()));
            let calls = Arc::new(Mutex::new(Vec::new()));
            let (base, server, _) = mock_agy_upstream(
                Arc::new(RwLock::new(catalog)), Arc::clone(&listing), Arc::clone(&calls),
            ).await;
            let tmp = tempfile::TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            let mut state = read_switch_state(&paths);
            state.base_url = base;
            crate::config::save_switch_state(&paths, &state).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
            let proxy = tokio::spawn(serve_proxy_on_listener(listener, paths));
            let client = Client::builder().no_proxy().build().unwrap();
            let generate = async |id: &str| {
                client.post(format!("{url}/{id}:generateContent")).json(&json!({}))
                    .send().await.unwrap().status()
            };
            let menu = async || {
                let body = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
                body["models"].as_array().unwrap().iter()
                    .map(|model| model["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
            };
            let slug = format!("{pending}-high");
            let expected = ["models/gemini-ready-low", "models/gemini-ready-high"];
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "cold {pending}");
            assert_eq!(menu().await, expected);
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "warm {pending}");
            assert_eq!(generate("gemini-ready-xhigh").await, StatusCode::BAD_REQUEST);
            assert_eq!(generate("gemini-ready-medium").await, StatusCode::BAD_REQUEST);
            assert!(calls.lock().await.is_empty());
            assert_eq!(picker.models.len(), 1);
            assert_eq!(picker.models[0].id, "gemini-ready");
            assert_eq!(picker.models[0].effort_levels, ["low", "high"]);
            assert!(picker.models[0].recommended);
            assert_eq!(generate("gemini-ready-high").await, StatusCode::OK);

            *listing.write().await = json!({"models": [ready, {
                "name": format!("models/{pending}"), "supportedEffortLevels": ["high"]
            }]});
            let opened = menu().await;
            assert_eq!(opened.len(), 3, "{opened:?}");
            assert!(opened.contains(&format!("models/{slug}")));
            assert_eq!(generate(&slug).await, StatusCode::OK);
            assert_eq!(generate(&format!("{pending}-low")).await, StatusCode::BAD_REQUEST);
            *listing.write().await = initial;
            assert_eq!(menu().await, expected);
            assert_eq!(generate(&slug).await, StatusCode::BAD_REQUEST, "revoked {pending}");
            let captured = calls.lock().await;
            assert_eq!(captured.len(), 2, "{captured:?}");
            for ((uri, body), id) in captured.iter().zip(ids) {
                assert_eq!(uri, &format!("/v1beta/models/{id}:generateContent"));
                assert_eq!(body["generationConfig"]["thinkingConfig"]["thinkingLevel"], "HIGH");
            }
            proxy.abort();
            server.abort();
        }
    }

    #[tokio::test]
    async fn antigravity_future_catalog_hot_reload_through_gateway() {
        let catalog = Arc::new(RwLock::new(json!({
            "schema_version": 2, "etag": "future-1",
            "models": [{
                "id": "gemini-future-test", "vendor": "Google", "capability": "chat",
                "display_name": "Gemini Future Test", "supported_clients": ["antigravity"],
                "reasoning_levels": ["xhigh", "low", "high", "high"]
            }]
        })));
        let listing = Arc::new(RwLock::new(json!({"models": [{
            "name":"models/gemini-future-test",
            "supportedEffortLevels":["low","medium","high","xhigh"]
        }]})));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (base, server, _) = mock_agy_upstream(Arc::clone(&catalog), listing, Arc::clone(&calls)).await;
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = read_switch_state(&paths);
        state.base_url = base.clone();
        crate::config::save_switch_state(&paths, &state).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
        let proxy = tokio::spawn(serve_proxy_on_listener(listener, paths.clone()));
        let client = Client::builder().no_proxy().build().unwrap();
        let cold = client.post(format!("{url}/gemini-future-test-medium:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(cold.status(), StatusCode::BAD_REQUEST);
        assert!(calls.lock().await.is_empty());
        let menu = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
        let variants = menu["models"].as_array().unwrap();
        assert_eq!(variants.len(), 3, "{menu}");
        for (variant, effort) in variants.iter().zip(["low", "high", "xhigh"]) {
            let slug = format!("gemini-future-test-{effort}");
            assert_eq!(variant["name"], format!("models/{slug}"));
            assert_eq!(variant["displayName"], format!("Gemini Future Test ({})", effort_label(effort)));
            let result = client.post(format!("{url}/{slug}:streamGenerateContent?alt=sse"))
                .json(&json!({"generationConfig":{"thinkingConfig":{"thinkingBudget":1024}}}))
                .send().await.unwrap();
            assert_eq!(result.status(), StatusCode::OK);
            let captured = calls.lock().await;
            let (uri, body) = captured.last().unwrap();
            assert_eq!(uri, "/v1beta/models/gemini-future-test:streamGenerateContent?alt=sse");
            let thinking = &body["generationConfig"]["thinkingConfig"];
            assert_eq!(thinking["thinkingLevel"], effort.to_ascii_uppercase());
            assert!(thinking.get("thinkingBudget").is_none());
        }
        for blocked in ["medium", "max", "minimal", "off", "none"] {
            let response = client.post(format!("{url}/gemini-future-test-{blocked}:generateContent"))
                .json(&json!({})).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{blocked}");
        }
        {
            let mut latest = catalog.write().await;
            latest["models"][0]["reasoning_levels"] = json!(["low"]);
            latest["models"].as_array_mut().unwrap().push(json!({
                "id": "gemini-pending", "vendor": "Google", "capability": "chat",
                "reasoning_levels": ["low", "high"], "supported_clients": ["antigravity"]
            }));
        }
        let refresh = shared_catalog_cache().get_or_fetch_unified_catalog(Some(&paths), &base, true, None, true).await;
        assert!(matches!(refresh, UnifiedCatalogOutcome::Hit(_)));
        let stale = client.post(format!("{url}/gemini-future-test-xhigh:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(stale.status(), StatusCode::BAD_REQUEST);
        let unlisted = client.post(format!("{url}/gemini-pending-high:generateContent"))
            .json(&json!({})).send().await.unwrap();
        assert_eq!(unlisted.status(), StatusCode::BAD_REQUEST);
        assert_eq!(calls.lock().await.len(), 3);
        let menu = client.get(&url).send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(menu["models"].as_array().unwrap().len(), 1);
        assert_eq!(menu["models"][0]["name"], "models/gemini-future-test-low");
        proxy.abort();
        server.abort();
    }

    #[test]
    fn future_google_levels_follow_listing_and_do_not_take_custom_slots() {
        let name = "gemini-future-test";
        let catalog = json!({"schema_version":2,"models":[{
            "id":name,"vendor":"Google","supported_clients":["antigravity"],
            "reasoning_levels":["low","medium","high","xhigh"],"display_name":"Future Model"
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        let mut upstream: Vec<Value> = (0..35).map(|index| json!({"name":format!("models/custom-{index}")})).collect();
        upstream.push(json!({"name":name,"supportedEffortLevels":["XHIGH","low","high"]}));
        let listing = json!({"models":upstream});
        let options = build_antigravity_model_options(&listing, &pricing, &HashMap::new(),
            &ClientModelFilter { mode: ModelFilterMode::All, enabled_ids: vec![] });
        let option = options.models.iter().find(|option| option.id == name).unwrap();
        assert_eq!(option.display_name, "Future Model");
        assert_eq!(option.effort_levels, ["low", "high", "xhigh"]);
        assert_eq!(option.antigravity_custom_slots, Some(0));
        assert!(options.models.iter().filter(|model| model.id != name)
            .all(|model| model.antigravity_custom_slots == Some(1)));
        let (menu, routes) = expand_models_catalog(listing.clone(), &pricing);
        assert_eq!(menu["models"].as_array().unwrap().len(), 32 + 3);
        assert!(resolve_synthetic_route("gemini-future-test-medium", &routes, &pricing).is_none());
        for override_value in [json!({"supported_clients":["codex"]}), json!({"reasoning_levels":[]}),
            json!({"reasoning_levels":["off"]}), json!({"client_overrides":{"antigravity":{"visible":false}}})] {
            let mut changed = catalog.clone();
            changed["models"][0].as_object_mut().unwrap().extend(override_value.as_object().unwrap().clone());
            let restricted = parse_pricing_metadata(&changed);
            for cache in [&routes, &SyntheticRoutes::default()] {
                assert!(resolve_synthetic_route("gemini-future-test-low", cache, &restricted).is_none());
            }
            let (updated, _) = expand_models_catalog(listing.clone(), &restricted);
            assert!(!updated.to_string().contains("gemini-future-test-low"));
        }
    }

    #[test]
    fn antigravity_helium_has_four_native_variants_and_routes_even_without_pricing() {
        let levels = ["low", "medium", "high", "xhigh"];
        let catalog = json!({"models": [{
            "id": "gemini-helium", "capability": "chat", "supported_clients": ["antigravity"],
            "reasoning_levels": ["minimal", "low", "medium", "high", "xhigh"]
        }]});
        let pricing = parse_pricing_metadata(&catalog);
        assert_eq!(simple_mode_roster_for_app(AppId::Antigravity, &pricing), ["gemini-helium"]);
        let upstream = json!({"models": [{"name": "models/gemini-helium"}]});
        for metadata in [&pricing, &PricingCache::default()] {
            let (expanded, routes) = expand_models_catalog(upstream.clone(), metadata);
            let variants: Vec<_> = expanded["models"].as_array().unwrap().iter()
                .filter(|model| model["name"].as_str().unwrap().contains("helium"))
                .collect();
            assert_eq!(variants.len(), 4);
            for ((variant, effort), label) in variants.iter().zip(levels).zip(["Low", "Medium", "High", "XHigh"]) {
                let id = format!("gemini-helium-{effort}");
                assert_eq!(variant["name"], format!("models/{id}"));
                assert_eq!(variant["displayName"], format!("Gemini Helium ({label})"));
                assert_eq!(variant["supportedEffortLevels"], json!(levels));
                assert!(agy_native("gemini-helium", metadata));
                let route = resolve_synthetic_route(&id, &SyntheticRoutes::default(), metadata).unwrap();
                assert_eq!(route.base_model, "gemini-helium");
                assert_eq!(route.effort, effort);
                assert_eq!(routes.get(&id), Some(&route));
            }
            assert!(resolve_synthetic_route("gemini-helium-max", &routes, metadata).is_none());
        }
    }

    #[test]
    fn antigravity_helium_intersects_list_and_catalog_for_menu_and_cached_routes() {
        let generic = json!(["minimal", "low", "medium", "high", "xhigh"]);
        for (listed, catalog, expected) in [
            (Value::Null, Value::Null, &[] as &[&str]),
            (json!(["high"]), Value::Null, &["high"]),
            (json!([" HIGH ", "high"]), generic.clone(), &["high"]),
            (Value::Null, json!(["xhigh", "low"]), &["low", "xhigh"]),
            (json!(["high", "low"]), json!(["medium", "high"]), &["high"]),
            (json!(["low"]), json!(["high"]), &[]),
            (json!(["off"]), generic.clone(), &[]),
            (json!(["minimal"]), Value::Null, &[]),
            (generic.clone(), json!(["off"]), &[]),
            (Value::Null, json!(["minimal"]), &[]),
            (Value::Null, json!(["max"]), &[]),
        ] {
            let mut upstream = json!({"models": [{"name": "models/gemini-helium"}]});
            let mut metadata = json!({"models": [{"id": "gemini-helium"}]});
            if !listed.is_null() {
                upstream["models"][0]["supportedEffortLevels"] = listed.clone();
            }
            if !catalog.is_null() {
                metadata["models"][0]["reasoning_levels"] = catalog.clone();
            }
            let pricing = parse_pricing_metadata(&metadata);
            let (expanded, routes) = expand_models_catalog(upstream, &pricing);
            let models = expanded["models"].as_array().unwrap();
            let case = format!("list={listed}, catalog={catalog}");
            assert_eq!(models.len(), expected.len().max(1), "{case}");
            for (index, model) in models.iter().enumerate() {
                let name = expected.get(index).map_or_else(
                    || "models/gemini-helium".to_string(),
                    |level| format!("models/gemini-helium-{level}"),
                );
                assert_eq!(model["name"], name, "{case}");
                if !listed.is_null() || !catalog.is_null() {
                    assert_eq!(model["supportedEffortLevels"], json!(expected), "{case}");
                }
            }
            for effort in AGY_GOOGLE_EFFORTS {
                let id = format!("gemini-helium-{effort}");
                let allowed = expected.contains(effort);
                assert_eq!(routes.get(&id).is_some(), allowed, "{case}: {id}");
                for cache in [&pricing, &PricingCache::default()] {
                    let route = resolve_synthetic_route(&id, &routes, cache);
                    assert_eq!(route.is_some(), allowed, "{case}: {id}");
                }
            }
        }
    }

    #[test]
    fn antigravity_helium_cold_routes_respect_explicit_catalog_limits() {
        for level in ["off", "minimal", "max", "high"] {
            let pricing = parse_pricing_metadata(&json!({"models": [{
                "id": "gemini-helium", "reasoning_levels": [level]
            }]}));
            for effort in AGY_GOOGLE_EFFORTS {
                let id = format!("gemini-helium-{effort}");
                let route = resolve_synthetic_route(&id, &Default::default(), &pricing);
                assert_eq!(route.is_some(), level == *effort, "{level}: {id}");
            }
        }
    }

    #[test]
    fn expand_models_catalog_prettifies_gemini4_and_enforces_32_custom_cap() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-4-argon", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-4-carbon", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-4-hydrogen", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "gemini-4-neon", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "claude-opus-5-5", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "claude-sonnet-5-5", "reasoning_levels": ["low", "medium", "high"]},
                {"model_name": "gemini-3.1-flash-image"}
            ]
        }));

        let mut upstream_models = vec![
            json!({"name": "models/gemini-4-argon", "displayName": "gemini-4-argon"}),
            json!({"name": "models/gemini-4-carbon", "displayName": "gemini-4-carbon"}),
            json!({"name": "models/gemini-4-hydrogen", "displayName": "gemini-4-hydrogen"}),
            json!({"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}),
            json!({"name": "models/gemini-3.1-pro-preview", "displayName": "gemini-3.1-pro-preview"}),
            json!({"name": "models/claude-opus-5-5", "displayName": "claude-opus-5-5"}),
            json!({"name": "models/claude-sonnet-5-5", "displayName": "claude-sonnet-5-5"}),
            json!({"name": "models/claude-opus-4-8", "displayName": "claude-opus-4-8"}),
            json!({"name": "models/claude-haiku-4-5", "displayName": "claude-haiku-4-5"}),
            json!({"name": "models/claude-haiku-4-5-20251001", "displayName": "claude-haiku-4-5-20251001"}),
            json!({"name": "models/kimi-k3", "displayName": "kimi-k3"}),
            json!({"name": "models/k3", "displayName": "k3"}),
            json!({"name": "models/deepseek-v4.1-flash", "displayName": "deepseek-v4.1-flash"}),
            json!({"name": "models/deepseek-v4.1-flash-1017", "displayName": "deepseek-v4.1-flash-1017"}),
            json!({"name": "models/gpt-6.2-sol", "displayName": "gpt-6.2-sol"}),
            json!({"name": "models/hy4flash-free", "displayName": "hy4flash-free"}),
        ];
        for i in 0..38 {
            upstream_models.push(json!({
                "name": format!("models/z-extra-model-{i:02}"),
                "displayName": format!("z-extra-model-{i:02}")
            }));
        }

        let (expanded, routes) = expand_models_catalog(json!({ "models": upstream_models }), &pricing);
        let list = expanded["models"].as_array().unwrap();
        let names: Vec<&str> = list.iter().map(|m| m["name"].as_str().unwrap()).collect();
        let displays: Vec<&str> = list
            .iter()
            .map(|m| m["displayName"].as_str().unwrap())
            .collect();

        assert!(displays.contains(&"Gemini 4 Argon (Low)"));
        assert!(displays.contains(&"Gemini 4 Carbon (High)"));
        assert!(displays.contains(&"Gemini 4 Hydrogen (XHigh)"));
        assert!(displays.contains(&"Gemini 4 Neon (XHigh)"));
        assert!(displays.contains(&"Claude Opus 5.5 (High)"));
        assert!(displays.contains(&"Claude Sonnet 5.5 (Medium)"));
        assert!(displays.contains(&"Claude Opus 4.8"));
        assert!(displays.contains(&"GPT-6.2 Sol"));
        assert!(displays.contains(&"DeepSeek V4.1 Flash"));
        // Dated snapshot ids are independent locked-version models, not aliases.
        assert!(names.contains(&"models/deepseek-v4.1-flash-1017"));

        assert!(!names.contains(&"models/claude-haiku-4-5-20251001"));
        assert!(!names.contains(&"models/k3"));
        assert!(!names.contains(&"models/hy4flash-free"));
        assert!(names.contains(&"models/gemini-3.1-flash-image"));
        assert!(names.contains(&"models/gemini-3.1-pro-low"));

        let custom_count = names
            .iter()
            .filter(|name| !name.starts_with("models/gemini-"))
            .count();
        assert!(
            custom_count <= AGY_MAX_CUSTOM_PLACEHOLDERS,
            "expected <= 32 custom models, got {custom_count}"
        );
        assert_eq!(custom_count, AGY_MAX_CUSTOM_PLACEHOLDERS);

        assert_eq!(
            routes.get("gemini-4-neon-xhigh"),
            Some(&SyntheticRoute {
                base_model: "gemini-4-neon".to_string(),
                effort: "xhigh".to_string()
            })
        );
    }

    #[test]
    fn inject_thinking_effort_sets_level_and_removes_conflicting_budget() {
        let raw = br#"{
            "contents": [{"role":"user","parts":[{"text":"hi"}]}],
            "generationConfig": {
                "maxOutputTokens": 128,
                "thinkingConfig": {
                    "thinkingBudget": 8192,
                    "thinking_budget": 4096,
                    "thinking_level": "LOW"
                }
            }
        }"#;

        let out_bytes = inject_thinking_effort(raw, "high");
        let parsed: Value = serde_json::from_slice(&out_bytes).unwrap();
        let tc = parsed["generationConfig"]["thinkingConfig"]
            .as_object()
            .unwrap();
        assert_eq!(tc.get("thinkingLevel").and_then(Value::as_str), Some("HIGH"));
        assert_eq!(tc.get("includeThoughts").and_then(Value::as_bool), Some(true));
        assert!(!tc.contains_key("thinkingBudget"));
        assert!(!tc.contains_key("thinking_budget"));
        assert!(!tc.contains_key("thinking_level"));
    }

    #[test]
    fn resolve_synthetic_route_handles_restart_fallback() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-3.8-flash", "reasoning_levels": ["low", "medium", "high"]}
            ]
        }));
        let empty_routes = SyntheticRoutes::default();

        assert_eq!(
            resolve_synthetic_route("gemini-3.8-flash-medium", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.8-flash".to_string(),
                effort: "medium".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.1-pro-preview-high", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "high".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.1-pro-low", &empty_routes, &pricing),
            Some(SyntheticRoute {
                base_model: "gemini-3.1-pro-preview".to_string(),
                effort: "low".to_string()
            })
        );
        assert_eq!(
            resolve_synthetic_route("gemini-3.8-flash-max", &empty_routes, &pricing),
            None
        );
        assert_eq!(
            resolve_synthetic_route("claude-opus-4-6", &empty_routes, &pricing),
            None
        );
    }

    #[test]
    fn build_codex_models_catalog_maps_openai_response_models_and_efforts() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]},
                {"model_name": "deepseek-v4-pro", "description": "DeepSeek V4 Pro。开源 MoE 旗舰，长程编码与智能体。 上下文 1M。"}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["gemini", "openai", "anthropic"]},
                {"id": "deepseek-v4-pro", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "deepseek-v4.1-flash-1017", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "hy4flash-free", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-image-2", "supported_endpoint_types": ["openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });

        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        let slugs: Vec<&str> = models.iter().map(|m| m["slug"].as_str().unwrap()).collect();

        assert_eq!(
            slugs,
            vec![
                "gpt-6.2-sol",
                "swe-2",
                "claude-opus-4-8",
                "deepseek-v4.1-flash",
                "deepseek-v4.1-flash-1017",
                "gemini-3.8-flash",
                "kimi-k3",
                "codex-auto-review"
            ]
        );
        assert!(slugs.contains(&"deepseek-v4.1-flash-1017"));
        assert!(!slugs.contains(&"k3"));
        assert!(!slugs.contains(&"hy4flash-free"));
        assert!(!slugs.contains(&"gpt-image-2"));

        let sol = &models[0];
        assert_eq!(sol["display_name"].as_str(), Some("GPT-6.2 Sol"));
        assert_eq!(sol["description"].as_str(), Some("1M · 6.2 编程与智能体主力"));
        assert_eq!(sol["context_window"].as_u64(), Some(1_000_000));
        assert_eq!(sol["visibility"].as_str(), Some("list"));
        assert_eq!(sol["experimental_supported_tools"], json!([]));
        assert!(!sol["base_instructions"].as_str().unwrap().is_empty());

        let swe = &models[1];
        assert_eq!(swe["context_window"].as_u64(), Some(262_000));
        let swe_efforts: Vec<&str> = swe["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["effort"].as_str().unwrap())
            .collect();
        assert_eq!(swe_efforts, vec!["medium", "high", "max"]);

        let ds = &models[3];
        assert_eq!(ds["display_name"].as_str(), Some("DeepSeek V4.1 Flash"));

        let review = models.last().unwrap();
        assert_eq!(review["visibility"].as_str(), Some("hide"));
    }

    #[test]
    fn build_codex_models_catalog_whitelists_input_modalities() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "claude-opus-4-8", "input_modalities": ["Text", "pdf", "IMAGE", "video", "document"]},
                {"model_name": "gemini-3.8-flash", "input_modalities": ["pdf", "video"]},
                {"model_name": "swe-2-1", "input_modalities": ["text", "image", "audio", "pdf"]}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["openai", "openai-response", "gemini"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });

        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        assert!(!models.is_empty());

        for row in models {
            let mods: Vec<&str> = row["input_modalities"]
                .as_array()
                .expect("input_modalities must be an array")
                .iter()
                .map(|m| m.as_str().unwrap())
                .collect();
            assert!(
                !mods.is_empty(),
                "every catalog row must carry at least one modality"
            );
            assert!(
                mods.iter().all(|m| matches!(*m, "text" | "image" | "audio")),
                "input_modalities {:?} for {} contains a value outside the Codex enum",
                mods,
                row["slug"].as_str().unwrap_or("?")
            );
        }

        let claude = models.iter().find(|m| m["slug"] == "claude-opus-4-8").unwrap();
        assert_eq!(claude["input_modalities"], json!(["text", "image"]));

        // Unknown-only input collapses onto the guaranteed text fallback.
        let gemini = models.iter().find(|m| m["slug"] == "gemini-3.8-flash").unwrap();
        assert_eq!(gemini["input_modalities"], json!(["text"]));

        // Audio is part of the client enum and must survive filtering.
        let swe = models.iter().find(|m| m["slug"] == "swe-2-1").unwrap();
        assert_eq!(swe["input_modalities"], json!(["text", "image", "audio"]));
    }

    #[test]
    fn finalize_local_catalog_rows_strips_poisoned_pdf_modalities() {
        let mut rows = vec![
            json!({"slug": "claude-opus-4-8", "input_modalities": ["text", "pdf", "image"]}),
            json!({"slug": "gemini-3.8-flash", "input_modalities": ["pdf", "video"]}),
            json!({"slug": "no-modality-row"}),
            json!({"slug": "mixed-case-row", "input_modalities": ["PDF", "Image", "TEXT", "audio", "image"]}),
            json!({"slug": "no-text-row", "input_modalities": ["image", "audio"]}),
        ];
        finalize_local_catalog_rows_impl(&mut rows, true);

        assert_eq!(rows[0]["input_modalities"], json!(["text", "image"]));
        assert_eq!(rows[1]["input_modalities"], json!(["text"]));
        assert_eq!(rows[2]["input_modalities"], json!(["text"]));
        assert_eq!(rows[3]["input_modalities"], json!(["image", "text", "audio"]));
        assert_eq!(rows[4]["input_modalities"], json!(["text", "image", "audio"]));
    }

    #[test]
    fn build_claude_models_catalog_filters_to_real_claude_models() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {
                    "model_name": "claude-opus-5",
                    "description": "Claude Opus 5。仅支持 Claude Code 客户端使用，其他客户端上游会报错。反代渠道，价格更便宜。最强 Claude 档的反代入口。 上下文 1M。"
                }
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4-pro", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "deepseek-v4.1-flash-1017", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "gemini-3.8-flash", "owned_by": "google gemini", "supported_endpoint_types": ["gemini", "anthropic"]},
                {"id": "gemma-3-27b", "owned_by": "google gemini", "supported_endpoint_types": ["gemini", "anthropic"]},
                {"id": "kimi-k3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "k3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "gpt-image-2", "owned_by": "openai", "supported_endpoint_types": ["image-generation", "anthropic"]},
                {"id": "jev-latest", "owned_by": "systemone", "supported_endpoint_types": ["systemone", "anthropic"]},
                {"id": "hy4flash-free", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "claude-haiku-4-5-20251001", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]}
            ]
        });

        let catalog = build_claude_models_catalog(&upstream, &pricing);
        let data = catalog["data"].as_array().unwrap();
        let ids: Vec<&str> = data.iter().map(|m| m["id"].as_str().unwrap()).collect();

        assert_eq!(
            ids,
            vec![
                "claude-opus-5-5",
                "claude-opus-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
                "claude-haiku-4-5",
                "gpt-6.2-sol",
                "deepseek-v4.1-flash",
                "deepseek-v4.1-flash-1017",
                "gemini-3.8-flash",
                "kimi-k3"
            ]
        );
        assert!(!ids.contains(&"claude-haiku-4-5-20251001"));
        assert!(!ids.contains(&"deepseek-v4-pro"));
        assert!(ids.contains(&"deepseek-v4.1-flash-1017"));
        assert!(ids.contains(&"gemini-3.8-flash"));
        assert!(!ids.contains(&"gemma-3-27b"));
        assert!(!ids.contains(&"k3"));
        assert!(!ids.contains(&"gpt-image-2"));
        assert!(!ids.contains(&"jev-latest"));
        assert!(!ids.contains(&"hy4flash-free"));

        // Every entry sets supports_1m = false to eliminate duplicate "[1m]" rows in Claude Desktop.
        assert!(data.iter().all(|m| m["supports_1m"].as_bool() == Some(false)));
        // Every entry advertises an effort ceiling so Claude Desktop renders the effort selector.
        assert!(data
            .iter()
            .all(|m| matches!(m["max_effort_level"].as_str(), Some("low" | "medium" | "high" | "xhigh" | "max"))));

        assert_eq!(data[0]["display_name"].as_str(), Some("Claude Opus 5.5"));
        assert_eq!(data[0]["is_family_default"].as_bool(), Some(true));
        assert_eq!(data[0]["max_input_tokens"].as_u64(), Some(1_000_000));
        assert_eq!(data[1]["description"].as_str(), Some("1M · 旗舰推理与编码"));
        assert!(data[1].get("is_family_default").is_none());
        assert_eq!(data[2]["is_family_default"].as_bool(), Some(true));
        assert_eq!(data[5]["max_input_tokens"].as_u64(), Some(200_000));
        // Non-Claude Tako models omit anthropic_family_tier / is_family_default so Claude's
        // internal tier aliases stay cleanly pinned to Claude models.
        assert_eq!(data[6]["id"].as_str(), Some("gpt-6.2-sol"));
        assert_eq!(data[6]["display_name"].as_str(), Some("GPT-6.2 Sol"));
        assert!(data[6].get("anthropic_family_tier").is_none());
        assert!(data[6].get("is_family_default").is_none());
    }

    #[test]
    fn filter_claude_models_catalog_handles_recommended_custom_all_and_fallback() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-opus-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]}
            ]
        });

        let full = build_claude_models_catalog(&upstream, &pricing);

        let rec = filter_claude_models_catalog(&full, &ClientModelFilter::default_claude());
        let rec_data = rec["data"].as_array().unwrap();
        let rec_ids: Vec<&str> = rec_data.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(
            rec_ids,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5"
            ]
        );
        assert!(rec_data
            .iter()
            .all(|m| m["is_family_default"].as_bool() == Some(true)));
        assert_eq!(rec["first_id"].as_str(), Some("claude-opus-5-5"));
        assert_eq!(rec["last_id"].as_str(), Some("claude-haiku-5-5"));

        let custom = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["claude-opus-5".to_string(), "claude-haiku-4-5".to_string()],
            },
        );
        let custom_data = custom["data"].as_array().unwrap();
        let custom_ids: Vec<&str> = custom_data.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(custom_ids, vec!["claude-opus-5", "claude-haiku-4-5"]);
        assert_eq!(custom_data[0]["is_family_default"].as_bool(), Some(true));
        assert_eq!(custom_data[1]["is_family_default"].as_bool(), Some(true));

        let fallback = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["claude-nonexistent".to_string()],
            },
        );
        let fallback_ids: Vec<&str> = fallback["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            fallback_ids,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5"
            ]
        );

        let all = filter_claude_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::All,
                enabled_ids: vec![],
            },
        );
        let all_data = all["data"].as_array().unwrap();
        assert_eq!(all_data.len(), 6);
        assert!(all_data[1].get("is_family_default").is_none());

        let empty_perf = HashMap::new();
        let ui_opts = build_claude_model_options(
            &upstream,
            &pricing,
            &empty_perf,
            &ClientModelFilter::default_claude(),
        );
        assert_eq!(ui_opts.visible_count, 4);
        assert_eq!(ui_opts.total_count, 6);
        assert_eq!(ui_opts.models[0].family, "Claude");
        assert!(ui_opts.models[0].visible);
        assert!(!ui_opts.models[1].visible);
    }

    #[test]
    fn claude_inference_models_carry_tier_and_effort() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["anthropic"]}
            ]
        });
        let full = build_claude_models_catalog(&upstream, &pricing);
        let models = build_claude_inference_models(&full, &ClientModelFilter::default_claude());
        let arr = models.as_array().unwrap();
        assert_eq!(arr.len(), 4);

        let opus = &arr[0];
        assert_eq!(opus["name"].as_str(), Some("claude-opus-5-5"));
        assert_eq!(opus["labelOverride"].as_str(), Some("Claude Opus 5.5"));
        assert_eq!(opus["anthropicFamilyTier"].as_str(), Some("opus"));
        assert_eq!(opus["isFamilyDefault"].as_bool(), Some(true));
        assert_eq!(opus["maxEffort"].as_str(), Some("max"));
        assert!(opus.get("behavesAs").is_none());

        // Non-Claude models are wire-encoded with `claude-tako-<safe-base16>` + `labelOverride` + `behavesAs`
        let gpt = &arr[1];
        let gpt_wire = gpt["name"].as_str().unwrap();
        assert!(gpt_wire.starts_with(CLAUDE_TAKO_MODEL_WIRE_PREFIX));
        assert!(!gpt_wire.contains("gpt"));
        assert_eq!(decode_claude_wire_model_id(gpt_wire).as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(gpt["labelOverride"].as_str(), Some("GPT-6.2 Sol"));
        assert_eq!(gpt["behavesAs"].as_str(), Some("claude-sonnet-5-5"));
        assert_eq!(gpt["maxEffort"].as_str(), Some("max"));
        assert!(gpt.get("anthropicFamilyTier").is_none());
        assert!(gpt.get("isFamilyDefault").is_none());

        // Local gateway request normalization decodes the wire alias (even with `[1m]`) back to upstream ID
        let req_body = format!(r#"{{"model":"{gpt_wire}[1m]","max_tokens":64}}"#);
        let normalized: Value =
            serde_json::from_slice(&normalize_claude_request_body(req_body.as_bytes())).unwrap();
        assert_eq!(normalized["model"].as_str(), Some("gpt-6.2-sol"));

        // Verify safe alphabet never produces any blocked vendor token across all model names
        for raw in [
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "deepseek-v4.1-flash",
            "swe-2",
            "glm-5.3",
            "kimi-k3.1-pro",
            "grok-4.7",
            "minimax-m3",
            "mimo-v2.6-pro",
            "abab-test",
        ] {
            let wire = encode_claude_wire_model_id(raw);
            let suffix = wire.strip_prefix(CLAUDE_TAKO_MODEL_WIRE_PREFIX).unwrap();
            assert!(suffix
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'u'..=b'z').contains(&b)));
            assert_eq!(decode_claude_wire_model_id(&wire).as_deref(), Some(raw));
        }
    }

    #[test]
    fn filter_codex_models_catalog_preserves_hidden_review_and_filters_visible() {
        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-4-8", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "deepseek-v4-pro", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-3.8-flash", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]}
            ]
        });

        let full = build_codex_models_catalog(&upstream, &pricing, None);
        let rec_filter = ClientModelFilter {
            mode: ModelFilterMode::Recommended,
            enabled_ids: vec![],
        };
        let rec = filter_codex_models_catalog(&full, &rec_filter);
        let rec_slugs: Vec<&str> = rec["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            rec_slugs,
            vec![
                "gpt-6.2-sol",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "codex-auto-review"
            ]
        );
        assert_eq!(
            rec["models"].as_array().unwrap().last().unwrap()["visibility"].as_str(),
            Some("hide")
        );

        let custom = filter_codex_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["kimi-k3".to_string()],
            },
        );
        let custom_slugs: Vec<&str> = custom["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(custom_slugs, vec!["kimi-k3", "codex-auto-review"]);

        let fallback = filter_codex_models_catalog(
            &full,
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["missing-model".to_string()],
            },
        );
        let fallback_slugs: Vec<&str> = fallback["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            fallback_slugs,
            vec!["gpt-6.2-sol", "swe-2-1", "claude-opus-4-8", "codex-auto-review"]
        );

        let empty_perf = HashMap::new();
        let ui_opts = build_codex_model_options(&upstream, &pricing, &empty_perf, &rec_filter);
        assert_eq!(ui_opts.visible_count, 3);
        assert_eq!(ui_opts.total_count, 6);
        assert!(!ui_opts.models.iter().any(|m| m.id == "codex-auto-review"));
    }

    #[test]
    fn codex_series_fold_keeps_latest_and_preserves_selected_older() {
        assert_eq!(
            latest_codex_series_ids([
                "gpt-6.2-sol",
                "gpt-6.3-astra",
                "gpt-6.2-astra",
                "GPT-6-Astra",
                "gpt-6.1-terra",
                "gpt-5.6-terra",
                "gpt-6-luna",
                "gpt-6.4-luna",
                "swe-2-1",
                "gpt-6.3-astra-20260101",
            ]),
            vec![
                "gpt-6.3-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "gpt-6.1-terra".to_string(),
                "gpt-6.4-luna".to_string(),
            ]
        );
        // A longer version wins a shared prefix, and 6.10 beats 6.9.
        assert_eq!(
            latest_codex_series_ids(["gpt-6.9-sol", "gpt-6.10-sol", "gpt-6-sol"]),
            vec!["gpt-6.10-sol".to_string()]
        );
        assert!(latest_codex_series_ids(["swe-2-1", "claude-opus-5-5"]).is_empty());
        assert_eq!(codex_series_id("models/gpt-6.3-astra-20260101").as_deref(), Some("astra"));
        assert_eq!(codex_series_id("gpt-image-1"), None);

        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.1-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.1-terra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6-luna", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "codex-auto-review", "supported_endpoint_types": ["openai-response"]}
            ]
        });
        let full = build_codex_models_catalog(&upstream, &pricing, None);
        let selected_older = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["gpt-6.1-sol".to_string(), "swe-2-1".to_string()],
        };
        let filtered = filter_codex_models_catalog(&full, &selected_older);
        let rows = filtered["models"].as_array().unwrap();
        let vis = |slug: &str| {
            rows.iter()
                .find(|row| row["slug"].as_str() == Some(slug))
                .and_then(|row| row["visibility"].as_str())
        };
        // Selected older sol stays listed. Unselected older astra is folded,
        // not deleted. The review router stays hidden.
        assert_eq!(vis("gpt-6.1-sol"), Some("list"));
        assert_eq!(vis("gpt-6.2-astra"), Some("hide"));
        assert_eq!(vis("gpt-6-astra"), Some("hide"));
        assert_eq!(vis("swe-2-1"), Some("list"));
        assert_eq!(vis("codex-auto-review"), Some("hide"));
        assert!(rows.iter().any(|row| row["slug"] == "gpt-6.2-astra"));
        assert!(!rows.iter().any(|row| row["slug"] == "gpt-6.3-astra"));

        let empty = filter_codex_models_catalog(
            &json!({ "models": [] }),
            &ClientModelFilter {
                mode: ModelFilterMode::Custom,
                enabled_ids: vec!["gpt-6.2-sol".to_string()],
            },
        );
        assert!(empty["models"].as_array().unwrap().is_empty());
    }

    #[test]
    fn expand_models_catalog_with_filter_filters_before_placeholder_cap() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gemini-4-neon", "reasoning_levels": ["low", "medium", "high", "xhigh"]},
                {"model_name": "swe-2", "reasoning_levels": ["medium", "high", "max"]}
            ]
        }));

        let mut upstream_models = vec![
            json!({"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}),
            json!({"name": "models/deepseek-v4.1-flash", "displayName": "deepseek-v4.1-flash"}),
            json!({"name": "models/swe-2", "displayName": "swe-2"}),
        ];
        for i in 0..38 {
            upstream_models.push(json!({
                "name": format!("models/z-extra-model-{i:02}"),
                "displayName": format!("z-extra-model-{i:02}")
            }));
        }
        let upstream = json!({ "models": upstream_models });

        let custom_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["deepseek-v4.1-flash".to_string(), "swe-2".to_string()],
        };
        let (filtered, routes) =
            expand_models_catalog_with_filter(upstream.clone(), &pricing, Some(&custom_filter));
        let names: Vec<&str> = filtered["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();

        assert_eq!(
            names,
            vec![
                "models/deepseek-v4.1-flash",
                "models/swe-2-medium",
                "models/swe-2-high",
                "models/swe-2-max",
            ]
        );
        assert!(routes.get("gemini-4-neon-xhigh").is_some());

        let empty_perf = HashMap::new();
        let ui_opts =
            build_antigravity_model_options(&upstream, &pricing, &empty_perf, &custom_filter);
        assert_eq!(ui_opts.visible_count, 2);
        assert_eq!(ui_opts.total_count, 41);
        assert_eq!(
            ui_opts
                .models
                .iter()
                .find(|m| m.id == "gemini-4-neon")
                .map(|m| m.effort_levels.clone()),
            Some(vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string()
            ])
        );
    }

    #[test]
    fn snapshot_suffix_and_concise_descriptions_behave_cleanly() {
        assert_eq!(
            strip_dated_snapshot_suffix("claude-haiku-4-5-20251001"),
            Some("claude-haiku-4-5")
        );
        assert_eq!(
            strip_dated_snapshot_suffix("deepseek-v4.1-flash-1017"),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(strip_dated_snapshot_suffix("gpt-6.2-sol"), None);
        assert_eq!(strip_dated_snapshot_suffix("model-9999"), None);
        // A dated suffix is parsed for display, but it is no longer treated as a
        // duplicate alias: locked snapshot models stay listed next to the floating base.
        assert_eq!(
            strip_dated_snapshot_suffix("deepseek-v4.1-flash-1214"),
            Some("deepseek-v4.1-flash")
        );
        let dated_ids = [
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1017",
            "deepseek-v4.1-flash-1214",
        ];
        let dated_set: HashSet<String> = dated_ids.iter().map(|id| (*id).to_string()).collect();
        for id in dated_ids {
            assert!(
                !is_duplicate_alias(id, &dated_set),
                "{id} is an independent locked snapshot and must stay visible"
            );
        }
        // A full-date pin whose undated base is also listed is still an alias.
        let haiku_set: HashSet<String> = ["claude-haiku-4-5", "claude-haiku-4-5-20251001"]
            .iter()
            .map(|id| (*id).to_string())
            .collect();
        assert!(is_duplicate_alias("claude-haiku-4-5-20251001", &haiku_set));
        assert!(!is_duplicate_alias("claude-haiku-4-5", &haiku_set));
        // A full-date pin with no undated base in the catalog is its own model.
        let orphan: HashSet<String> = ["claude-haiku-4-5-20251001"]
            .iter()
            .map(|id| (*id).to_string())
            .collect();
        assert!(!is_duplicate_alias("claude-haiku-4-5-20251001", &orphan));
        // The short-alias dedupe is unchanged.
        let k3_set: HashSet<String> = ["k3", "kimi-k3"].iter().map(|id| (*id).to_string()).collect();
        assert!(is_duplicate_alias("k3", &k3_set));
        assert!(!is_duplicate_alias("kimi-k3", &k3_set));

        let sanitized = concise_model_description(
            "future-model-x",
            Some("Future Model X。仅支持 Claude Code 客户端使用，其他客户端上游会报错。反代渠道，价格更便宜。专注超快代码重构与单测生成。上下文 1M。"),
        );
        assert_eq!(sanitized, "专注超快代码重构与单测生成");
        assert_eq!(concise_model_description("unknown-empty", None), "Tako 托管模型");
    }

    #[test]
    fn dated_locked_snapshots_stay_visible_beside_the_floating_base() {
        // The public catalog lists the floating model and its locked pins as
        // separate rows. Every client picker must keep all three.
        let locked = [
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1017",
            "deepseek-v4.1-flash-1214",
        ];
        let pricing = PricingCache::default();
        let perf = HashMap::new();
        let all_filter = ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: vec![],
        };

        let v1 = json!({
            "data": locked
                .iter()
                .map(|id| json!({"id": id, "supported_endpoint_types": ["openai", "openai-response", "anthropic"]}))
                .collect::<Vec<_>>()
        });
        for id in locked {
            let claude = build_claude_models_catalog(&v1, &pricing);
            let claude_ids: Vec<&str> = claude["data"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["id"].as_str())
                .collect();
            assert!(claude_ids.contains(&id), "claude catalog hid {id}");

            let codex = build_codex_models_catalog(&v1, &pricing, None);
            let codex_slugs: Vec<&str> = codex["models"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["slug"].as_str())
                .collect();
            assert!(codex_slugs.contains(&id), "codex catalog hid {id}");

            let wb = build_workbuddy_model_options(&v1, &pricing, &perf, &all_filter);
            assert!(wb.models.iter().any(|m| m.id == id), "workbuddy picker hid {id}");
        }

        let agy = json!({
            "models": locked
                .iter()
                .map(|id| json!({"name": format!("models/{id}"), "displayName": id}))
                .collect::<Vec<_>>()
        });
        let (expanded, _) = expand_models_catalog(agy, &pricing);
        let agy_names: Vec<&str> = expanded["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["name"].as_str())
            .collect();
        for id in locked {
            assert!(
                agy_names.contains(&format!("models/{id}").as_str()),
                "antigravity catalog hid {id}"
            );
        }
    }

    #[test]
    fn normalize_claude_request_body_strips_1m_suffix() {
        let with_1m = br#"{"model":"claude-opus-4-8[1m]","max_tokens":64}"#;
        let out_1m: Value =
            serde_json::from_slice(&normalize_claude_request_body(with_1m)).unwrap();
        assert_eq!(out_1m["model"].as_str(), Some("claude-opus-4-8"));

        let plain = br#"{"model":"claude-sonnet-5-5","max_tokens":64}"#;
        assert_eq!(normalize_claude_request_body(plain), plain);
    }

    #[test]
    fn rewrite_genai_error_body_maps_openai_quota_error_to_google_shape() {
        // Real Tako (new-api) insufficient-quota body shape, captured format:
        // {"error":{"message":"user quota is not enough, ... (request id: X)","type":"new_api_error"}}
        let upstream = br#"{"error":{"message":"user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(429)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let err = &parsed["error"];
        assert_eq!(err["code"].as_u64(), Some(429));
        assert_eq!(err["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(
            err["message"].as_str(),
            Some("user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)")
        );
    }

    #[test]
    fn rewrite_genai_error_body_maps_invalid_token_to_unauthenticated() {
        let upstream = br#"{"error":{"code":"","message":"Invalid token (request id: xyz)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(401)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(401));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAUTHENTICATED"));
        assert!(parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Invalid token"));
    }

    #[test]
    fn rewrite_genai_error_body_infers_status_for_midstream_sse_frames() {
        // Mid-stream frames arrive with HTTP 200 already committed; the error
        // type must drive the inferred code/status.
        let frame = br#"{"error":{"message":"user quota is not enough (request id: r1)","type":"insufficient_quota"}}"#;
        let rewritten = rewrite_genai_error_body(frame, None).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
        assert_eq!(parsed["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
    }

    #[test]
    fn rewrite_genai_error_body_passes_canonical_google_shape_verbatim() {
        let canonical = br#"{"error":{"code":429,"message":"quota exhausted","status":"RESOURCE_EXHAUSTED"}}"#;
        let rewritten = rewrite_genai_error_body(canonical, Some(429)).expect("must keep");
        assert_eq!(rewritten, canonical.to_vec());
    }

    #[test]
    fn rewrite_genai_error_body_scrubs_credential_tokens() {
        let upstream = br#"{"error":{"message":"upstream channel key sk-abc123def456 failed for cr_xyz789 (request id: r2)","type":"new_api_error"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(500)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(!msg.contains("sk-abc123def456"), "openai key must be scrubbed: {msg}");
        assert!(!msg.contains("cr_xyz789"), "tako key must be scrubbed: {msg}");
        assert!(msg.contains("***"));
    }

    #[test]
    fn rewrite_genai_error_body_truncates_pathological_messages() {
        let long_msg = "x".repeat(10_000);
        let upstream = format!(r#"{{"error":{{"message":"{long_msg}","type":"new_api_error"}}}}"#);
        let rewritten = rewrite_genai_error_body(upstream.as_bytes(), Some(500)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(msg.len() < 2100, "must truncate: len={}", msg.len());
        assert!(msg.ends_with("…(truncated)"));
    }

    #[test]
    fn rewrite_genai_error_body_rejects_non_error_json_and_oversized() {
        let not_error = br#"{"candidates":[{"content":{}}]}"#;
        assert!(rewrite_genai_error_body(not_error, Some(200)).is_none());
        let huge = vec![b' '; GENAI_ERROR_REWRITE_MAX_BYTES + 1];
        assert!(rewrite_genai_error_body(&huge, Some(500)).is_none());
    }

    #[test]
    fn wrap_genai_non_json_error_produces_canonical_shape() {
        let html = b"<html><body>502 Bad Gateway from upstream</body></html>";
        let wrapped = wrap_genai_non_json_error(html, 502);
        let parsed: Value = serde_json::from_slice(&wrapped).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(502));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAVAILABLE"));
        assert!(parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("502 Bad Gateway"));

        let empty = wrap_genai_non_json_error(b"", 500);
        let parsed: Value = serde_json::from_slice(&empty).unwrap();
        assert!(parsed["error"]["message"].as_str().unwrap().contains("HTTP 500"));
    }

    #[test]
    fn rewrite_sse_segment_rewrites_error_frames_and_passes_content_frames() {
        // Error frame (OpenAI shape) rewritten to canonical Google shape.
        let err_frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r9)\",\"type\":\"insufficient_quota\"}}\n\n";
        let out = rewrite_sse_segment(err_frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.starts_with("data: {"), "frame shape: {out_str}");
        assert!(out_str.ends_with("\n\n"));
        let payload = out_str
            .strip_prefix("data: ")
            .unwrap()
            .trim_end_matches('\n');
        let parsed: Value = serde_json::from_str(payload).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
        assert_eq!(parsed["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert!(parsed["error"]["message"].as_str().unwrap().contains("user quota"));

        // Normal content frames pass through byte-identical.
        let content_frame = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hi\"}]}}]}\n\n";
        assert_eq!(rewrite_sse_segment(content_frame), content_frame.to_vec());

        // Keepalive empty frames and comment pings pass through.
        let ping = b"data: {}\n\n";
        assert_eq!(rewrite_sse_segment(ping), ping.to_vec());
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_rewrites_across_chunk_boundaries() {
        // Simulate an upstream SSE error frame split across arbitrary TCP chunk
        // boundaries — the rewriter must buffer partial frames.
        let frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r10)\",\"type\":\"new_api_error\"}}\n\n";
        let mut chunks: Vec<Result<Bytes, std::io::Error>> = Vec::new();
        // normal content frame first
        chunks.push(Ok(Bytes::from_static(
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"a\"}]}}]}\n\n",
        )));
        for piece in frame.chunks(7) {
            chunks.push(Ok(Bytes::copy_from_slice(piece)));
        }
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        let text = String::from_utf8(collected).unwrap();
        assert!(text.contains("\"candidates\""), "content frame must survive: {text}");
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error frame rewritten: {text}");
        assert!(text.contains("user quota is not enough"));
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_bearer_tokens() {
        // The dead-code regression this protects against: whitespace splitting
        // can never yield a token containing a space, so the bearer check must
        // be pattern-based over the raw text.
        let scrubbed = sanitize_upstream_error_message(
            "401 unauthorized: Bearer abcdef1234567890token expired",
        );
        assert!(!scrubbed.contains("abcdef1234567890token"), "bearer token leaked: {scrubbed}");
        assert!(scrubbed.contains("Bearer ***"), "scheme word kept: {scrubbed}");
        // Case-insensitive scheme match.
        let lower = sanitize_upstream_error_message("bearer sk-live987654321abcdef x");
        assert!(!lower.contains("sk-live987654321abcdef"));
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_wrapped_keys() {
        // Quote/paren/bracket-wrapped and key=-assigned tokens.
        let scrubbed = sanitize_upstream_error_message(
            r#"channel key "sk-abcdef0123456789" failed (cr_0123456789abcdef) [cr_short]"#,
        );
        assert!(!scrubbed.contains("sk-abcdef0123456789"), "quoted sk- leaked: {scrubbed}");
        assert!(!scrubbed.contains("cr_0123456789abcdef"), "paren cr_ leaked: {scrubbed}");
        assert!(!scrubbed.contains("cr_short"), "bracket cr_ leaked: {scrubbed}");
        assert!(scrubbed.contains('"'), "surrounding quotes preserved: {scrubbed}");
        let kv = sanitize_upstream_error_message("token=sk-abcdef0123456789 trailing");
        assert!(!kv.contains("sk-abcdef0123456789"), "key=-assigned sk- leaked: {kv}");
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_url_credentials() {
        // Query-string `?key=` / `&key=` values are fully redacted.
        let scrubbed = sanitize_upstream_error_message(
            "upstream rejected https://api.example.com/v1/chat?key=AIzaSySecretKey123456789012345&model=x",
        );
        assert!(!scrubbed.contains("AIzaSySecretKey123456789012345"), "query key leaked: {scrubbed}");
        assert!(scrubbed.contains("key=***&model=x"), "rest of query kept: {scrubbed}");
        // user:pass@ userinfo redacted, host preserved.
        let ui = sanitize_upstream_error_message("proxy https://user:passw0rdsecret@host.example.com/path failed");
        assert!(!ui.contains("user:passw0rdsecret"), "userinfo leaked: {ui}");
        assert!(ui.contains("host.example.com"), "host must survive: {ui}");
    }

    #[test]
    fn sanitize_upstream_error_message_redacts_aiza_keys_and_keeps_prose() {
        let scrubbed = sanitize_upstream_error_message("google key AIzaSy0123456789012345678901234567890123 rejected");
        assert!(!scrubbed.contains("AIzaSy0123456789012345678901234567890123"), "AIza key leaked: {scrubbed}");
        // Ordinary prose containing hyphenated words must survive unmangled.
        let prose = sanitize_upstream_error_message("upstream risk-management task-skipped by policy");
        assert_eq!(prose, "upstream risk-management task-skipped by policy");
    }

    #[test]
    fn sanitize_upstream_error_message_handles_multibyte_utf8_and_chinese_messages() {
        // Pure Chinese error must never panic on UTF-8 char boundaries.
        assert_eq!(sanitize_upstream_error_message("您的余额不足"), "您的余额不足");

        // Chinese prefix + Bearer secret + Chinese punctuation.
        let bearer = sanitize_upstream_error_message("当前额度不足 Bearer sk-secret123456");
        assert_eq!(bearer, "当前额度不足 Bearer ***");
        assert!(!bearer.contains("sk-secret123456"));

        let bearer_punct =
            sanitize_upstream_error_message("当前额度不足 Bearer sk-secret123456，请充值");
        assert_eq!(bearer_punct, "当前额度不足 Bearer ***，请充值");

        // Chinese prefix + URL query credential.
        let query = sanitize_upstream_error_message("网络连接失败 ?key=abc");
        assert_eq!(query, "网络连接失败 ?key=***");

        let query_full = sanitize_upstream_error_message(
            "网络连接失败 https://api.example.com/v1/chat?key=abc12345&model=gemini，请重试",
        );
        assert!(!query_full.contains("abc12345"));
        assert!(query_full.contains("?key=***&model=gemini，请重试"));

        // Chinese prefix + URL userinfo + Chinese punctuation.
        let userinfo = sanitize_upstream_error_message(
            "代理异常 https://user:secretpass@proxy.example.com，请检查配置",
        );
        assert_eq!(
            userinfo,
            "代理异常 https://***@proxy.example.com，请检查配置"
        );

        // Prefixed key directly adjacent to Chinese characters.
        let adjacent = sanitize_upstream_error_message("密钥sk-abcdef0123456789无效");
        assert_eq!(adjacent, "密钥***无效");

        // Long Chinese error truncates safely on char boundaries.
        let long_cn = "余".repeat(GENAI_ERROR_MESSAGE_MAX_CHARS + 50);
        let truncated = sanitize_upstream_error_message(&long_cn);
        assert!(truncated.ends_with("…(truncated)"));
    }

    #[test]
    fn rewrite_genai_error_body_rewrites_string_code_shape() {
        // A string `code` is not canonical Google wire format — the Go genai
        // client expects a number — so it must be rewritten, not passed through.
        let upstream = br#"{"error":{"code":"429","message":"quota exhausted","status":"RESOURCE_EXHAUSTED"}}"#;
        let rewritten = rewrite_genai_error_body(upstream, Some(429)).expect("must rewrite");
        assert_ne!(rewritten, upstream.to_vec(), "string code must not pass verbatim");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["error"]["code"].as_u64(), Some(429));
    }

    #[test]
    fn rewrite_genai_error_body_scrubs_canonical_shape_messages() {
        // Even an upstream error that is already in canonical Google shape must
        // not leak credentials verbatim through the passthrough fast-path.
        let canonical = br#"{"error":{"code":401,"message":"bad key sk-abcdef0123456789 given","status":"UNAUTHENTICATED"}}"#;
        let rewritten = rewrite_genai_error_body(canonical, Some(401)).expect("must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        let msg = parsed["error"]["message"].as_str().unwrap();
        assert!(!msg.contains("sk-abcdef0123456789"), "canonical path skipped scrubbing: {msg}");
        assert_eq!(parsed["error"]["code"].as_u64(), Some(401));
        assert_eq!(parsed["error"]["status"].as_str(), Some("UNAUTHENTICATED"));
    }

    #[test]
    fn rewrite_genai_error_body_rejects_empty_error_object() {
        assert!(rewrite_genai_error_body(br#"{"error":{}}"#, Some(500)).is_none());
        assert!(rewrite_genai_error_body(br#"{"error":{"code":500}}"#, Some(500)).is_none());
    }

    #[test]
    fn find_sse_frame_boundary_recognizes_crlf_and_mixed_endings() {
        // Return index is just past the terminating newline run: "data: x" is
        // 7 bytes, then the 4 CRLF bytes end the frame at index 11.
        assert_eq!(find_sse_frame_boundary(b"data: x\r\n\r\nrest"), Some(11));
        assert_eq!(find_sse_frame_boundary(b"data: x\n\nrest"), Some(9));
        // Mixed LF-then-CRLF boundary.
        assert_eq!(find_sse_frame_boundary(b"data: x\n\r\nrest"), Some(10));
        // A run of newline bytes at the buffer tail is not provably complete —
        // more newline bytes might still arrive.
        assert_eq!(find_sse_frame_boundary(b"data: x\n\r\n"), None);
        assert_eq!(find_sse_frame_boundary(b"data: x"), None);
    }

    #[test]
    fn rewrite_sse_segment_rewrites_crlf_error_frames() {
        let err_frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r11)\",\"type\":\"insufficient_quota\"}}\r\n\r\n";
        let out = rewrite_sse_segment(err_frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "crlf error rewritten: {out_str}");
        // CRLF content frames pass through byte-identical.
        let content = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hi\"}]}}]}\r\n\r\n";
        assert_eq!(rewrite_sse_segment(content), content.to_vec());
    }

    #[test]
    fn rewrite_sse_segment_rewrites_event_error_frames() {
        // new-api style mid-stream failures may arrive as `event: error` —
        // those frames must be rewritten, not skipped.
        let frame = b"event: error\ndata: {\"error\":{\"message\":\"user quota is not enough (request id: r12)\",\"type\":\"insufficient_quota\"}}\n\n";
        let out = rewrite_sse_segment(frame);
        let out_str = String::from_utf8(out).unwrap();
        assert!(out_str.contains("event: error"), "event line preserved: {out_str}");
        assert!(out_str.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error payload rewritten: {out_str}");
        assert!(out_str.contains("user quota is not enough"));
        // Non-error event frames pass through unchanged.
        let benign = b"event: message\ndata: {\"candidates\":[]}\n\n";
        assert_eq!(rewrite_sse_segment(benign), benign.to_vec());
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_handles_crlf_frames() {
        let frame = b"data: {\"error\":{\"message\":\"user quota is not enough (request id: r13)\",\"type\":\"new_api_error\"}}\r\n\r\n";
        let mut chunks: Vec<Result<Bytes, std::io::Error>> = Vec::new();
        for piece in frame.chunks(5) {
            chunks.push(Ok(Bytes::copy_from_slice(piece)));
        }
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        let text = String::from_utf8(collected).unwrap();
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "crlf stream rewritten: {text}");
        assert!(text.contains("user quota is not enough"));
    }

    #[tokio::test]
    async fn sse_error_rewrite_stream_preserves_newline_split_across_cap_flush() {
        // A huge non-error frame flushed verbatim at the size cap must not glue
        // a `\n` at the flush point to the following frame head: trailing
        // newline bytes stay buffered so the boundary still forms.
        let mut big = vec![b'x'; GENAI_ERROR_REWRITE_MAX_BYTES + 64];
        big.push(b'\n');
        let err = b"\ndata: {\"error\":{\"message\":\"user quota is not enough (request id: r14)\",\"type\":\"new_api_error\"}}\n\n";
        let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
            Ok(Bytes::from(big.clone())),
            Ok(Bytes::copy_from_slice(err)),
        ];
        let stream = futures_util::stream::iter(chunks);
        let mut rewritten = SseErrorRewriteStream {
            inner: Box::pin(stream),
            pending: Vec::new(),
        };
        let mut collected = Vec::new();
        while let Some(item) = rewritten.next().await {
            collected.extend_from_slice(&item.unwrap());
        }
        // The verbatim big frame survives byte-identical at the head (the
        // rewrite only applies to the trailing error frame, which changes
        // length), and the error frame is still rewritten after the flush.
        assert!(collected.starts_with(&big), "verbatim big frame corrupted at cap flush");
        let text = String::from_utf8_lossy(&collected);
        assert!(text.contains("\"status\":\"RESOURCE_EXHAUSTED\""), "error frame after cap flush rewritten");
        assert!(text.contains("user quota is not enough"));
    }

    #[test]
    fn build_rewritten_error_response_replaces_content_type_exactly_once() {
        // Regression for the double content-type bug: the upstream's original
        // content-type (e.g. text/html on a 502) must be removed before the
        // JSON one is attached, not appended alongside it.
        let mut upstream_headers = reqwest::header::HeaderMap::new();
        upstream_headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("text/html; charset=utf-8"),
        );
        upstream_headers.insert(
            reqwest::header::HeaderName::from_static("x-upstream-id"),
            reqwest::header::HeaderValue::from_static("abc"),
        );
        let resp = build_rewritten_error_response(
            &upstream_headers,
            StatusCode::BAD_GATEWAY,
            b"{}".to_vec(),
        );
        let content_types: Vec<_> = resp.headers().get_all("content-type").iter().collect();
        assert_eq!(content_types.len(), 1, "exactly one content-type: {content_types:?}");
        assert_eq!(
            content_types[0].to_str().unwrap(),
            "application/json; charset=utf-8"
        );
        assert_eq!(resp.headers().get("x-upstream-id").unwrap(), "abc");
    }

    #[test]
    fn parse_pricing_and_perf_metrics_populates_price_and_speed_on_options() {
        let pricing = parse_pricing_metadata(&json!({
            "group_ratio": { "default": 1.0, "agy": 1.0 },
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "quota_type": 0,
                    "model_ratio": 2.0,
                    "completion_ratio": 5.0,
                    "model_price": 0.0,
                    "standard_load_price_per_million": 0.664,
                    "realized_price_per_million": 178.166,
                    "cache_hit_rate": 0.9278,
                    "enable_groups": ["default", "agy"],
                    "group_channel_ratio_min": { "default": 3.6, "agy": 0.05 },
                    "group_channel_ratio_max": { "default": 3.6, "agy": 0.05 },
                    "channels": [
                        {
                            "channel_name": "Antigravity反代池-Claude5.5-0.05x",
                            "channel_ratio": 0.05,
                            "standard_load_price_per_million": 0.0332
                        },
                        {
                            "channel_name": "CC Max-官方订阅-0.15x",
                            "channel_ratio": 3.6,
                            "standard_load_price_per_million": 2.3904
                        }
                    ]
                },
                {
                    "model_name": "gemma-4-31b-it",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "completion_ratio": 1.0,
                    "model_price": 0.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 5.25 }
                },
                {
                    "model_name": "tako-auto",
                    "quota_type": 1,
                    "model_ratio": 0.0,
                    "completion_ratio": 0.0,
                    "model_price": 0.0,
                    "enable_groups": ["default"]
                },
                {
                    "model_name": "grok-4.6",
                    "quota_type": 0,
                    "billing_mode": "tiered_expr",
                    "billing_expr": "len <= 200000 ? tier(\"standard\", p * 2 + c * 6 + cr * 0.5) : tier(\"long\", p * 4 + c * 12)",
                    "model_ratio": 0.0,
                    "completion_ratio": 3.0,
                    "model_price": 0.0,
                    "realized_price_per_million": 0.919,
                    "cache_hit_rate": 0.372,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.53 }
                },
                {
                    "model_name": "deepseek-v4.1-flash",
                    "quota_type": 0,
                    "model_ratio": 0.15,
                    "completion_ratio": 4.0,
                    "model_price": 0.0,
                    "standard_load_price_per_million": 0.03852,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 2.63 }
                }
            ]
        }));

        let perf = parse_perf_metrics_summary(&json!({
            "success": true,
            "data": {
                "models": [
                    {
                        "model_name": "claude-opus-5-5",
                        "avg_tps": 119.6,
                        "avg_latency_ms": 10416,
                        "success_rate": 100.0
                    },
                    {
                        "model_name": "deepseek-v4.1-flash",
                        "avg_tps": 297.57,
                        "avg_latency_ms": 4274,
                        "success_rate": 99.77
                    },
                    {
                        "model_name": "tako-auto",
                        "avg_tps": 0.0,
                        "avg_latency_ms": 1200,
                        "success_rate": 100.0
                    }
                ]
            }
        }));

        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "deepseek-v4.1-flash", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemma-4-31b-it", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "grok-4.6", "supported_endpoint_types": ["openai"]},
                {"id": "tako-auto", "supported_endpoint_types": ["openai"]}
            ]
        });

        let resp = build_codex_model_options(
            &upstream,
            &pricing,
            &perf,
            &ClientModelFilter::default_codex(),
        );
        let opus = resp.models.iter().find(|m| m.id == "claude-opus-5-5").unwrap();
        assert!(!opus.is_free);
        assert!(!opus.is_dynamic_pricing);
        assert!((opus.standard_load_usd_per_m.unwrap() - 0.0332).abs() < 1e-6);
        assert!((opus.standard_load_max_usd_per_m.unwrap() - 2.3904).abs() < 1e-6);
        assert!((opus.realized_usd_per_m.unwrap() - 178.166).abs() < 1e-6);
        assert!((opus.cache_hit_rate.unwrap() - 0.9278).abs() < 1e-6);
        assert_eq!(opus.channels.len(), 2);
        assert!((opus.input_usd_per_m.unwrap() - 0.2).abs() < 1e-6);
        assert!((opus.output_usd_per_m.unwrap() - 1.0).abs() < 1e-6);
        assert_eq!(opus.avg_tps, Some(119.6));
        assert_eq!(opus.avg_latency_ms, Some(10416.0));
        assert_eq!(opus.success_rate, Some(100.0));

        // Gemini-family models never reach the Codex catalog.
        assert!(!resp.models.iter().any(|m| m.id == "gemma-4-31b-it"));
        assert!(pricing.prices.get("gemma-4-31b-it").unwrap().is_free);

        let auto = resp.models.iter().find(|m| m.id == "tako-auto").unwrap();
        assert!(!auto.is_free);
        assert_eq!(auto.avg_tps, None);
        assert_eq!(auto.avg_latency_ms, Some(1200.0));

        let grok = resp.models.iter().find(|m| m.id == "grok-4.6").unwrap();
        assert!(!grok.is_free);
        assert!(grok.is_dynamic_pricing);
        assert_eq!(grok.standard_load_usd_per_m, None);
        assert!((grok.realized_usd_per_m.unwrap() - 0.919).abs() < 1e-6);
        assert!((grok.cache_hit_rate.unwrap() - 0.372).abs() < 1e-6);

        let ds = resp
            .models
            .iter()
            .find(|m| m.id == "deepseek-v4.1-flash")
            .unwrap();
        assert!(!ds.is_free);
        assert!((ds.standard_load_usd_per_m.unwrap() - (0.03852 * 2.63)).abs() < 1e-6);
        assert_eq!(ds.standard_load_max_usd_per_m, None);
        assert_eq!(ds.avg_tps, Some(297.57));
    }

    #[test]
    fn plaza_model_options_syncs_pr296_pricing_multipliers_promos_and_capabilities() {
        let pricing_body = json!({
            "group_ratio": { "default": 1.0 },
            "data": [
                {
                    "model_name": "gemini-4-carbon",
                    "description": "Google 旗舰多模态编程推理模型，支持 2M 上下文。",
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 4.0,
                    "cache_ratio": 0.1,
                    "enable_groups": ["default"],
                    "reasoning_levels": ["low", "medium", "high"],
                    "tags": ["限时特惠", "编程"],
                    "channels": [
                        { "channel_name": "official-pool", "channel_ratio": 1.224, "standard_load_price_per_million": 0.42 },
                        { "channel_name": "backup", "channel_ratio": 2.04, "standard_load_price_per_million": 0.70 }
                    ]
                },
                {
                    "model_name": "claude-opus-5-5",
                    "description": "旗舰长程智能体",
                    "quota_type": 0,
                    "billing_mode": "tiered_expr",
                    "tiered_prices": [
                        { "inputPrice": 5.0, "cacheReadPrice": 0.5, "outputPrice": 25.0 }
                    ],
                    "enable_groups": ["default"],
                    "tags": ["1M", "智能体"],
                    "channels": [
                        { "channel_name": "tiered", "channel_ratio": 2.0 }
                    ]
                },
                {
                    "model_name": "flux-1.1-pro",
                    "description": "高质量文生图模型",
                    "quota_type": 1,
                    "model_price": 0.12,
                    "enable_groups": ["default"],
                    "supported_endpoint_types": ["image"]
                }
            ]
        });
        let perf = parse_perf_metrics_summary(&json!({
            "data": {
                "models": [
                    { "model_name": "gemini-4-carbon", "avg_tps": 168.5, "avg_latency_ms": 2100.0, "success_rate": 99.8 }
                ]
            }
        }));

        let resp = build_plaza_model_options(&pricing_body, &perf);
        assert_eq!(resp.app_id, AppId::DshTako);
        assert_eq!(resp.total_count, 3);

        let carbon = resp
            .models
            .iter()
            .find(|m| m.id == "gemini-4-carbon")
            .unwrap();
        assert_eq!(carbon.vendor_name.as_deref(), Some("Google"));
        assert_eq!(carbon.context_window, Some(2_000_000));
        assert!((carbon.input_usd_per_m.unwrap() - 3.0).abs() < 1e-6);
        assert!((carbon.cache_usd_per_m.unwrap() - 0.3).abs() < 1e-6);
        assert!((carbon.output_usd_per_m.unwrap() - 12.0).abs() < 1e-6);
        assert!((carbon.official_multiplier.unwrap() - 0.06).abs() < 1e-6);
        assert_eq!(
            resolve_promo_ends_on_at_date("gemini-4-carbon", None, "2026-11-22").as_deref(),
            Some("2026-11-30")
        );
        assert_eq!(
            resolve_promo_ends_on_at_date("gemini-4-carbon", None, "2026-12-01"),
            None
        );
        assert!(carbon.capabilities.contains(&"chat".to_string()));
        assert!(carbon.capabilities.contains(&"reason".to_string()));
        assert!(carbon.capabilities.contains(&"vision".to_string()));
        assert!(carbon.capabilities.contains(&"code".to_string()));
        assert_eq!(carbon.avg_tps, Some(168.5));

        let opus = resp
            .models
            .iter()
            .find(|m| m.id == "claude-opus-5-5")
            .unwrap();
        assert!(opus.is_dynamic_pricing);
        assert_eq!(opus.official_multiplier, None);
        assert!((opus.cache_usd_per_m.unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(opus.context_window, Some(1_000_000));

        let flux = resp
            .models
            .iter()
            .find(|m| m.id == "flux-1.1-pro")
            .unwrap();
        assert_eq!(flux.quota_type, 1);
        assert!((flux.request_usd.unwrap() - 0.12).abs() < 1e-6);
        assert_eq!(flux.official_multiplier, None);
        assert!(flux.capabilities.contains(&"image".to_string()));
        assert!(!flux.capabilities.contains(&"chat".to_string()));
        assert_eq!(flux.context_window, None);
    }

    #[tokio::test]
    async fn shared_catalog_cache_supports_gzip_caching_stale_fallback_and_cred_isolation() {
        use std::sync::atomic::AtomicUsize;

        const GZIP_PRICING: &[u8] = &[
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xab, 0x56, 0x4a, 0x49,
            0x2c, 0x49, 0x54, 0xb2, 0x8a, 0xae, 0x56, 0xca, 0xcd, 0x4f, 0x49, 0xcd, 0x89, 0xcf,
            0x4b, 0xcc, 0x4d, 0x55, 0xb2, 0x52, 0x4a, 0x2f, 0x28, 0xd1, 0x35, 0xd3, 0x33, 0xd2,
            0x2d, 0xce, 0xcf, 0x51, 0xd2, 0x51, 0x2a, 0x2c, 0xcd, 0x2f, 0x49, 0x8c, 0x2f, 0xa9,
            0x2c, 0x00, 0x4a, 0x19, 0xe8, 0x40, 0x55, 0x16, 0x25, 0x96, 0x64, 0xe6, 0x2b, 0x59,
            0x19, 0xea, 0x01, 0x45, 0x92, 0xf3, 0x73, 0x0b, 0x72, 0x52, 0x81, 0xfc, 0x3c, 0x98,
            0xb0, 0xb1, 0x9e, 0x41, 0x6d, 0x6c, 0x2d, 0x00, 0x6a, 0xf6, 0xf0, 0x5c, 0x5f, 0x00,
            0x00, 0x00,
        ];

        let pricing_hits = Arc::new(AtomicUsize::new(0));
        let empty_first_hits = Arc::new(AtomicUsize::new(0));
        let models_hits = Arc::new(AtomicUsize::new(0));
        let saw_gzip_header = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let p_hits = pricing_hits.clone();
        let e_hits = empty_first_hits.clone();
        let m_hits = models_hits.clone();
        let gzip_flag = saw_gzip_header.clone();

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let p_hits = p_hits.clone();
                let e_hits = e_hits.clone();
                let m_hits = m_hits.clone();
                let gzip_flag = gzip_flag.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let p_hits = p_hits.clone();
                        let e_hits = e_hits.clone();
                        let m_hits = m_hits.clone();
                        let gzip_flag = gzip_flag.clone();
                        async move {
                            let path = req.uri().path().to_string();
                            if let Some(ae) = req.headers().get("accept-encoding") {
                                if ae.to_str().unwrap_or("").contains("gzip") {
                                    gzip_flag.store(true, Ordering::SeqCst);
                                }
                            }
                            let resp = match path.as_str() {
                                "/api/pricing" => {
                                    let n = p_hits.fetch_add(1, Ordering::SeqCst);
                                    if n == 0 {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .header("content-encoding", "gzip")
                                            .body(full_body(Bytes::from_static(GZIP_PRICING)))
                                            .unwrap()
                                    } else {
                                        Response::builder()
                                            .status(StatusCode::SERVICE_UNAVAILABLE)
                                            .body(full_body("upstream down"))
                                            .unwrap()
                                    }
                                }
                                "/empty-first/api/pricing" => {
                                    let n = e_hits.fetch_add(1, Ordering::SeqCst);
                                    if n == 0 {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(full_body(r#"{"data":[]}"#))
                                            .unwrap()
                                    } else {
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .header("content-encoding", "gzip")
                                            .body(full_body(Bytes::from_static(GZIP_PRICING)))
                                            .unwrap()
                                    }
                                }
                                "/v1/models" => {
                                    let n = m_hits.fetch_add(1, Ordering::SeqCst) + 1;
                                    let auth = req
                                        .headers()
                                        .get("authorization")
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("");
                                    let body = json!({
                                        "data": [{"id": "gpt-6.2-sol"}],
                                        "hit": n,
                                        "auth": auth
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let base = format!("http://{addr}");
        let cache = SharedCatalogCache::new();

        // 1. First fetch decodes gzip response and populates cache.
        let snap1 = cache
            .get_or_fetch_pricing(&base, true, false, true)
            .await
            .unwrap();
        assert!(saw_gzip_header.load(Ordering::SeqCst));
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 1);
        let p1 = snap1.parsed.prices.get("gpt-6.2-sol").unwrap();
        assert!((p1.input_usd_per_m.unwrap() - 2.0).abs() < 1e-6);
        assert!((p1.output_usd_per_m.unwrap() - 6.0).abs() < 1e-6);

        // 2. Second fetch hits warm cache without calling server again.
        let snap2 = cache
            .get_or_fetch_pricing(&base, true, false, true)
            .await
            .unwrap();
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 1);
        assert!(snap2.parsed.prices.contains_key("gpt-6.2-sol"));

        // 3. Forced refresh that fails falls back to stale pricing when allowed.
        let snap3 = cache
            .get_or_fetch_pricing(&base, true, true, true)
            .await
            .unwrap();
        assert_eq!(pricing_hits.load(Ordering::SeqCst), 2);
        assert!(snap3.parsed.prices.contains_key("gpt-6.2-sol"));

        // 4. Forced refresh without stale fallback surfaces upstream HTTP error.
        let err = cache
            .get_or_fetch_pricing(&base, true, true, false)
            .await
            .err()
            .unwrap();
        assert!(err.contains("HTTP 503"));

        // 5. /v1/models is cached per credential and invalidated when key changes.
        let m1 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-a", false)
            .await
            .unwrap();
        let m2 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-a", false)
            .await
            .unwrap();
        assert_eq!(models_hits.load(Ordering::SeqCst), 1);
        assert_eq!(m1["hit"], json!(1));
        assert_eq!(m2["hit"], json!(1));

        let m3 = cache
            .get_or_fetch_models_list(false, &base, true, "sk-key-b", false)
            .await
            .unwrap();
        assert_eq!(models_hits.load(Ordering::SeqCst), 2);
        assert_eq!(m3["auth"], json!("Bearer sk-key-b"));

        // 6. Empty pricing response is never cached as fresh, so next call recovers.
        let empty_cache = SharedCatalogCache::new();
        let empty_base = format!("{base}/empty-first");
        let first = empty_cache
            .get_or_fetch_pricing(&empty_base, true, false, true)
            .await
            .unwrap();
        assert!(first.parsed.prices.is_empty());
        let recovered = empty_cache
            .get_or_fetch_pricing(&empty_base, true, false, true)
            .await
            .unwrap();
        assert_eq!(empty_first_hits.load(Ordering::SeqCst), 2);
        assert!(recovered.parsed.prices.contains_key("gpt-6.2-sol"));

        server_task.abort();
    }

    #[test]
    fn sanitize_claude_code_rel_path_blocks_traversal() {
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/2.1.331/win32-x64/claude.exe.zst"),
            Some("2.1.331/win32-x64/claude.exe.zst")
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/2.1.331/darwin-arm64/claude.app.tar.zst"),
            Some("2.1.331/darwin-arm64/claude.app.tar.zst")
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/../secret"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases//etc/passwd"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path("/claude-code-releases/foo?bar=1"),
            None
        );
        assert_eq!(
            sanitize_claude_code_rel_path(
                "/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
            ),
            Some("rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst")
        );
        assert_eq!(
            claude_code_mirror_rel_candidates(
                "rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
            ),
            vec![
                "2.1.354/win32-x64/claude.exe.zst".to_string(),
                "rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/win32-x64/claude.exe.zst"
                    .to_string(),
            ]
        );
        assert_eq!(
            claude_code_mirror_rel_candidates("beta/2.1.354/win32-x64/claude.exe.zst"),
            vec![
                "2.1.354/win32-x64/claude.exe.zst".to_string(),
                "beta/2.1.354/win32-x64/claude.exe.zst".to_string(),
            ]
        );
        assert_eq!(
            claude_code_mirror_rel_candidates("2.1.354/darwin-arm64/claude.app.tar.zst"),
            vec!["2.1.354/darwin-arm64/claude.app.tar.zst".to_string()]
        );
    }

    #[tokio::test]
    async fn claude_code_releases_proxy_prefers_mirror_and_falls_back_to_upstream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| async move {
                        let path = req.uri().path().to_string();
                        let range = req
                            .headers()
                            .get("range")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let resp = match path.as_str() {
                            "/mirror/2.1.331/win32-x64/claude.exe.zst" => {
                                if range == "bytes=4-" {
                                    Response::builder()
                                        .status(StatusCode::PARTIAL_CONTENT)
                                        .header("content-range", "bytes 4-9/10")
                                        .header("content-length", "6")
                                        .body(full_body("MIRROR"))
                                        .unwrap()
                                } else {
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-length", "10")
                                        .body(full_body("0123MIRROR"))
                                        .unwrap()
                                }
                            }
                            "/mirror/2.1.354/darwin-arm64/claude.app.tar.zst" => Response::builder()
                                .status(StatusCode::OK)
                                .header("content-length", "13")
                                .body(full_body("MIRROR_RC_MAC"))
                                .unwrap(),
                            "/upstream/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.999/win32-x64/claude.exe.zst" => {
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-length", "11")
                                    .body(full_body("UPSTREAM_RC"))
                                    .unwrap()
                            }
                            "/upstream/2.1.999/win32-x64/claude.exe.zst" => Response::builder()
                                .status(StatusCode::OK)
                                .header("content-length", "8")
                                .body(full_body("UPSTREAM"))
                                .unwrap(),
                            _ => Response::builder()
                                .status(StatusCode::NOT_FOUND)
                                .body(full_body("not found"))
                                .unwrap(),
                        };
                        Ok::<_, Infallible>(resp)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        std::env::set_var(
            "TAKO_CLAUDE_CODE_MIRROR_URL",
            format!("http://{backend_addr}/mirror"),
        );
        std::env::set_var(
            "TAKO_CLAUDE_CODE_UPSTREAM_URL",
            format!("http://{backend_addr}/upstream"),
        );

        let client = Client::builder().no_proxy().build().unwrap();

        // 1. Mirror hit + Range forwarding
        let r1 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/2.1.331/win32-x64/claude.exe.zst"
            ))
            .header("range", "bytes=4-")
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            r1.headers().get("content-range").and_then(|v| v.to_str().ok()),
            Some("bytes 4-9/10")
        );
        assert_eq!(r1.text().await.unwrap(), "MIRROR");

        // 2. Mirror 404 falls back cleanly to upstream
        let r2 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/2.1.999/win32-x64/claude.exe.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), reqwest::StatusCode::OK);
        assert_eq!(r2.text().await.unwrap(), "UPSTREAM");

        // 3. RC commit-scoped path (Claude Desktop 19.39161.7) maps to canonical China CDN mirror
        let r_rc_mirror = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.354/darwin-arm64/claude.app.tar.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_rc_mirror.status(), reqwest::StatusCode::OK);
        assert_eq!(r_rc_mirror.text().await.unwrap(), "MIRROR_RC_MAC");

        // 4. RC commit-scoped path missing from mirror falls back to upstream with exact RC path
        let r_rc_upstream = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823/2.1.999/win32-x64/claude.exe.zst"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r_rc_upstream.status(), reqwest::StatusCode::OK);
        assert_eq!(r_rc_upstream.text().await.unwrap(), "UPSTREAM_RC");

        // 5. Traversal path rejected with 400
        let r3 = client
            .get(format!(
                "http://{proxy_addr}/claude-code-releases/..%2Fsecret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), reqwest::StatusCode::BAD_REQUEST);

        std::env::remove_var("TAKO_CLAUDE_CODE_MIRROR_URL");
        std::env::remove_var("TAKO_CLAUDE_CODE_UPSTREAM_URL");
        proxy_task.abort();
        backend_task.abort();
    }

    #[test]
    fn workbuddy_request_body_strips_custom_model_prefix() {
        let prefixed = br#"{"model":"custom:claude-opus-5-5","messages":[{"role":"user","content":"hi"}]}"#;
        let out: Value = serde_json::from_slice(&normalize_workbuddy_request_body(prefixed)).unwrap();
        assert_eq!(out["model"], "claude-opus-5-5");
        assert_eq!(out["messages"][0]["content"], "hi");

        let local_prefixed = br#"{"model":"custom-local:gpt-6.2-sol","stream":true}"#;
        let out2: Value =
            serde_json::from_slice(&normalize_workbuddy_request_body(local_prefixed)).unwrap();
        assert_eq!(out2["model"], "gpt-6.2-sol");
        assert_eq!(out2["stream"], true);

        let canonical = br#"{"model":"deepseek-v4.1-flash"}"#;
        let out3: Value = serde_json::from_slice(&normalize_workbuddy_request_body(canonical)).unwrap();
        assert_eq!(out3["model"], "deepseek-v4.1-flash");
    }

    #[test]
    fn workbuddy_model_options_filters_non_chat_and_marks_recommended() {
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "gpt-4o-mini", "supported_endpoint_types": ["openai"]},
                {"id": "claude-haiku-4-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-3.1-flash-image", "supported_endpoint_types": ["gemini", "openai"]},
                {"id": "text-embedding-3-large", "supported_endpoint_types": ["openai"]}
            ]
        });
        let mut pricing = PricingCache::default();
        pricing.reasoning_levels.insert(
            "claude-opus-5-5".to_string(),
            vec!["low".to_string(), "medium".to_string(), "high".to_string()],
        );
        pricing.reasoning_levels.insert(
            "swe-2-1".to_string(),
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
                "max".to_string(),
            ],
        );
        pricing.reasoning_levels.insert(
            "gemini-4-neon".to_string(),
            vec![
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string(),
            ],
        );
        let perf = HashMap::new();
        let filter = ClientModelFilter::default_workbuddy();
        let resp = build_workbuddy_model_options(&upstream, &pricing, &perf, &filter);
        assert_eq!(resp.app_id, AppId::WorkBuddy);
        let ids: Vec<&str> = resp.models.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"claude-opus-5-5"));
        assert!(ids.contains(&"gpt-6.2-sol"));
        assert!(ids.contains(&"swe-2-1"));
        assert!(ids.contains(&"gemini-4-neon"));
        assert!(ids.contains(&"gpt-4o-mini"));
        assert!(ids.contains(&"claude-haiku-4-5"));
        assert!(!ids.contains(&"gemini-3.1-flash-image"));
        assert!(!ids.contains(&"text-embedding-3-large"));
        assert_eq!(resp.visible_count, 4);

        let by_id = |target: &str| {
            resp.models
                .iter()
                .find(|m| m.id == target)
                .expect(target)
                .effort_levels
                .clone()
        };
        assert_eq!(by_id("claude-opus-5-5"), vec!["low", "medium", "high"]);
        assert_eq!(
            by_id("swe-2-1"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(by_id("gemini-4-neon"), vec!["low", "medium", "high", "xhigh"]);
        assert_eq!(
            by_id("gpt-6.2-sol"),
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert!(by_id("gpt-4o-mini").is_empty());
        assert!(by_id("claude-haiku-4-5").is_empty());
    }

    #[test]
    fn health_matches_current_binary_rejects_stale_protocol_or_exe_mtime() {
        let ver = env!("CARGO_PKG_VERSION");
        let fresh = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{{\"ok\":true,\"service\":\"tako-switch-gateway\",\"version\":\"{ver}\",\"protocol_rev\":{GATEWAY_PROTOCOL_REV},\"capabilities\":[\"claude_wire_alias\"],\"exe_mtime\":1795690000,\"routes\":[\"antigravity\",\"codex\",\"claude\",\"claude-code\",\"workbuddy\",\"claude-code-releases\"]}}"
        );
        assert!(health_matches_current_binary(&fresh, Some(1795690000)));
        assert!(!health_matches_current_binary(&fresh, Some(1795699999)));

        // Legacy gateway from same Cargo version without protocol_rev / claude_wire_alias must reload.
        let legacy_same_ver = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{{\"ok\":true,\"service\":\"tako-switch-gateway\",\"version\":\"{ver}\",\"routes\":[\"antigravity\",\"codex\",\"claude\",\"workbuddy\",\"claude-code-releases\"]}}"
        );
        assert!(!health_matches_current_binary(&legacy_same_ver, None));
    }

    #[test]
    fn model_picker_description_embeds_concise_intro_and_price_tier() {
        let pricing = parse_pricing_metadata(&json!({
            "group_ratio": { "default": 1.0 },
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "quota_type": 0,
                    "model_ratio": 2.0,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.8 }
                },
                {
                    "model_name": "claude-fable-5-2",
                    "quota_type": 0,
                    "model_ratio": 4.0,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 3.6 }
                },
                {
                    "model_name": "swe-2-1",
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 5.0,
                    "enable_groups": ["default"],
                    "group_channel_ratio_min": { "default": 0.2 }
                },
                {
                    "model_name": "gemma-4-31b-it",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "model_price": 0.0
                },
                {
                    "model_name": "hy4flash-free",
                    "quota_type": 0,
                    "model_ratio": 0.0,
                    "model_price": 0.0
                }
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-fable-5-2", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "glm-5.3", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });

        let catalog = build_claude_models_catalog(&upstream, &pricing);
        let data = catalog["data"].as_array().unwrap();
        let desc_of = |id: &str| {
            data.iter()
                .find(|m| m["id"].as_str() == Some(id))
                .and_then(|m| m["description"].as_str())
                .unwrap_or("")
                .to_string()
        };

        // input = 2*2*0.8 = $3.2 -> ¥1.07; output = $16 -> ¥5.33 => 适中
        assert_eq!(
            desc_of("claude-opus-5-5"),
            "1M · 最新旗舰推理与编码 · 适中"
        );
        // output = ¥48 => 贵
        assert_eq!(
            desc_of("claude-fable-5-2"),
            "1M · 创作、写作与分析 · 贵"
        );
        // input = ¥0.2; output = ¥1 => 便宜
        assert_eq!(desc_of("swe-2-1"), "262K · 新一代专精编码智能体 · 便宜");
        // Model missing from pricing falls back cleanly to intro only.
        assert_eq!(desc_of("glm-5.3"), "1M · 旗舰长程编码与交付");

        // Codex catalog shares the same tier tag formatting.
        let codex_catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let codex_swe = codex_catalog["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["slug"].as_str() == Some("swe-2-1"))
            .and_then(|m| m["description"].as_str());
        assert_eq!(codex_swe, Some("262K · 新一代专精编码智能体 · 便宜"));

        // Free model avoids duplicating "免费" when already in tagline, and appends "免费" otherwise.
        let free_desc = format_model_picker_description(
            "gemma-4-31b-it",
            None,
            pricing.prices.get("gemma-4-31b-it"),
        );
        assert_eq!(free_desc, "262K · 开源指令模型（免费档）");
        let hy_free_desc = format_model_picker_description(
            "hy4flash-free",
            None,
            pricing.prices.get("hy4flash-free"),
        );
        assert_eq!(hy_free_desc, "Tako 托管模型 · 免费");
    }

    #[test]
    fn strip_tako_model_prefix_rewrites_only_prefixed_models() {
        // prefixed -> stripped body routed to Tako
        let body = br#"{"model":"tako-claude-opus-5-5","input":"hi","stream":true}"#;
        let out = strip_tako_model_prefix(body).expect("prefixed must rewrite");
        let val: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(val["model"], "claude-opus-5-5");
        assert_eq!(val["input"], "hi");
        assert_eq!(val["stream"], true);

        // unprefixed official model -> None (stays on official route)
        assert!(strip_tako_model_prefix(br#"{"model":"gpt-5.4","input":"hi"}"#).is_none());
        // bare prefix with empty remainder -> None (never blank-slug upstream)
        assert!(strip_tako_model_prefix(br#"{"model":"tako-"}"#).is_none());
        // no model field -> None
        assert!(strip_tako_model_prefix(br#"{"input":"hi"}"#).is_none());
        // malformed JSON -> None (official route, never silently re-billed)
        assert!(strip_tako_model_prefix(b"not json").is_none());
        // empty body -> None
        assert!(strip_tako_model_prefix(b"").is_none());
        // array body -> None
        assert!(strip_tako_model_prefix(b"[1,2]").is_none());
    }

    #[test]
    fn map_codex_official_path_strips_v1_and_keeps_query() {
        assert_eq!(map_codex_official_path("/v1/responses"), "/responses");
        assert_eq!(
            map_codex_official_path("/v1/responses?stream=true"),
            "/responses?stream=true"
        );
        assert_eq!(map_codex_official_path("/v1"), "/");
        assert_eq!(
            map_codex_official_path("/v1beta/models"),
            "/v1beta/models",
            "only the exact /v1 prefix is stripped"
        );
    }

    #[test]
    fn codex_gpt_series_parses_dotted_versions_and_ignores_codenames() {
        assert_eq!(codex_gpt_series("gpt-5.4"), Some(vec![5, 4]));
        assert_eq!(codex_gpt_series("gpt-5.1-codex-max"), Some(vec![5, 1]));
        assert_eq!(codex_gpt_series("gpt-6.2-sol"), Some(vec![6, 2]));
        assert_eq!(codex_gpt_series("gpt-5"), Some(vec![5]));
        assert_eq!(codex_gpt_series("gpt-4o-mini"), Some(vec![4]));
        assert_eq!(codex_gpt_series("claude-opus-5-5"), None);
        assert_eq!(codex_gpt_series("swe-2-1"), None);
        // ordering used for the newest-series fallback
        assert!(vec![6, 2] > vec![5, 4]);
        assert!(vec![5, 10] > vec![5, 4]);
        assert!(vec![5, 4, 1] > vec![5, 4]);
    }

    #[test]
    fn fusion_rows_inherit_official_base_instructions_from_cache() {
        // rows synthesized for proxy models must stop carrying the frozen
        // one-line template when the local official cache offers instructions:
        // exact series wins first, then the newest official series; rows with
        // no gpt donor keep the default template.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"OFFICIAL-54-INSTRUCTIONS"},
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","base_instructions":"OFFICIAL-NEWEST-INSTRUCTIONS"}
            ]}"#,
        )
        .unwrap();
        let tako_catalog = json!({"models":[
            {"slug":"gpt-5.4-mini","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"gpt-6.3-sol","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"claude-opus-5-5","display_name":"x","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        let get = |slug: &str| {
            rows.iter()
                .find(|r| r["slug"].as_str() == Some(slug))
                .and_then(|r| r["base_instructions"].as_str().map(str::to_string))
        };
        // exact-series inheritance for the 5.4 family
        assert_eq!(get("tako-gpt-5.4-mini").as_deref(), Some("OFFICIAL-54-INSTRUCTIONS"));
        // newest-series fallback for a series with no exact donor
        assert_eq!(get("tako-gpt-6.3-sol").as_deref(), Some("OFFICIAL-NEWEST-INSTRUCTIONS"));
        // non-gpt proxy rows never inherit foreign instructions
        assert_eq!(get("tako-claude-opus-5-5").as_deref(), Some(DEFAULT_CODEX_BASE_INSTRUCTIONS));

        // no cache at all -> template stays, nothing crashes
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        fs::create_dir_all(&paths2.codex_dir).unwrap();
        let merged2 = build_fusion_merged_catalog(&paths2, Some(&tako_catalog));
        let rows2 = merged2["models"].as_array().unwrap();
        assert_eq!(
            rows2[0]["base_instructions"].as_str(),
            Some(DEFAULT_CODEX_BASE_INSTRUCTIONS)
        );
    }

    #[test]
    fn official_instructions_harvest_skips_artifact_rows() {
        // fused client caches contain our own tako- rows and unprefixed ghost
        // rows with localized descriptions; none of them may feed back into
        // the official instructions table.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"tako-gpt-9","display_name":"[Tako] x","base_instructions":"ARTIFACT-INSTR"},
                {"slug":"gpt-8.1","display_name":"x","base_instructions":"ARTIFACT-INSTR2","description":"1M · 编程主力"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"GENUINE-INSTR"}
            ]}"#,
        )
        .unwrap();
        let table = load_official_codex_instructions(&paths);
        assert!(table.newest.is_some());
        let merged = table
            .by_series
            .values()
            .cloned()
            .collect::<Vec<String>>()
            .join("|");
        assert_eq!(merged, "GENUINE-INSTR");
    }

    #[test]
    fn managed_catalog_pins_all_rows_to_v1_and_inherits_official_instructions() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","base_instructions":"OFFICIAL-INSTR"}
            ]}"#,
        )
        .unwrap();
        let catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"[Tako] GPT-6.2 Sol","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS},
            {"slug":"swe-2","display_name":"SWE-2","base_instructions":DEFAULT_CODEX_BASE_INSTRUCTIONS}
        ]});
        let merged = build_codex_managed_catalog(&paths, Some(&catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        // managed rows are unprefixed but still proxy-routed: v1 for all
        for row in rows {
            assert_eq!(row["multi_agent_version"], "v1");
        }
        // gpt rows inherit the official instructions (newest-series fallback),
        // even though the slug prefix was stripped in managed mode
        assert_eq!(rows[0]["base_instructions"].as_str(), Some("OFFICIAL-INSTR"));
        assert_eq!(
            rows[1]["base_instructions"].as_str(),
            Some(DEFAULT_CODEX_BASE_INSTRUCTIONS)
        );
    }

    #[test]
    fn codex_catalog_auto_compact_token_limit_is_server_controlled_and_clamped() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "swe-2"},
                {"model_name": "gpt-6.2-sol", "client_overrides": {"codex": {"auto_compact_token_limit": 800000}}},
                {"model_name": "kimi-k3", "client_overrides": {"codex": {"auto_compact_token_limit": 99000000}}}
            ]
        }));
        let upstream = json!({
            "data": [
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "kimi-k3", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let models = catalog["models"].as_array().unwrap();
        let row = |slug: &str| {
            models
                .iter()
                .find(|m| m["slug"].as_str() == Some(slug))
                .cloned()
                .unwrap()
        };
        // without a server override no limit is emitted — no hardcoded cap
        assert!(row("swe-2").get("auto_compact_token_limit").is_none());
        // server override passes through
        assert_eq!(
            row("gpt-6.2-sol")["auto_compact_token_limit"].as_u64(),
            Some(800000)
        );
        // oversized values clamp to the row's context window
        let dp = row("kimi-k3");
        let ctx = dp["context_window"].as_u64().unwrap();
        assert_eq!(dp["auto_compact_token_limit"].as_u64(), Some(ctx));
    }


    #[test]
    fn fusion_merged_catalog_official_rows_keep_v2_tako_rows_pin_v1() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4","priority":7,"multi_agent_version":"v2"},
                {"slug":"gpt-5.5","display_name":"GPT-5.5","priority":9}
            ]}"#,
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"claude-opus-5-5","display_name":"Claude Opus 5.5","priority":1},
            {"slug":"codex-auto-review","display_name":"Review","priority":99}
        ]});

        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 4);

        // official rows come first and keep their original slugs
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "gpt-5.5");
        // tako rows are re-slugged with the prefix
        assert_eq!(rows[2]["slug"], "tako-claude-opus-5-5");
        assert_eq!(rows[3]["slug"], "tako-codex-auto-review");
        // tako rows carry a [Tako] display prefix; official rows do not
        assert_eq!(rows[0]["display_name"], "GPT-5.4");
        assert_eq!(rows[2]["display_name"], "[Tako] Claude Opus 5.5");
        assert_eq!(rows[3]["display_name"], "[Tako] Review");
        // proxy-routed rows are pinned to the classic v1 sub-agent protocol,
        // while genuine official rows keep the upstream v2 protocol: their
        // traffic passes through to the official backend unchanged, so v2
        // sub-agents can still be decrypted there.
        for row in &rows[..2] {
            assert_eq!(row["multi_agent_version"], "v2");
        }
        for row in &rows[2..] {
            assert_eq!(row["multi_agent_version"], "v1");
        }
        // priorities are re-numbered contiguously from 1
        let prios: Vec<i64> = rows.iter().map(|r| r["priority"].as_i64().unwrap()).collect();
        assert_eq!(prios, vec![1, 2, 3, 4]);

        // without tako rows the official rows still ship (picker never empty)
        let merged_official_only = build_fusion_merged_catalog(&paths, None);
        let rows2 = merged_official_only["models"].as_array().unwrap();
        assert_eq!(rows2.len(), 2);
        assert_eq!(rows2[0]["slug"], "gpt-5.4");

        // without any cache the catalog is valid but empty
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        let merged_empty = build_fusion_merged_catalog(&paths2, None);
        assert_eq!(merged_empty["models"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn fusion_merged_catalog_never_duplicates_when_client_caches_the_merge() {
        // models_cache.json is written by the Codex client and, in fusion mode,
        // caches OUR merged output. Feeding it back must never re-add the
        // tako- rows, no matter how many refresh rounds pass.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","priority":1},
            {"slug":"gpt-6.2-astra","display_name":"GPT-6.2 Astra","priority":1},
            {"slug":"swe-2-1","display_name":"SWE-2.1","priority":1},
            {"slug":"claude-opus-5-5","display_name":"Claude Opus 5.5","priority":1},
            {"slug":"claude-sonnet-5-5","display_name":"Claude Sonnet 5.5","priority":1},
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash","priority":1}
        ]});

        // round 1: client already cached official rows only
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[{"slug":"gpt-5.4","display_name":"GPT-5.4"}]}"#,
        )
        .unwrap();
        let round1 = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        assert_eq!(round1["models"].as_array().unwrap().len(), 7);

        // simulate the client caching the merged catalog back, then re-merge
        // repeatedly: the row count and slug set must be a fixed point.
        let mut current = round1;
        for _ in 0..3 {
            fs::write(
                paths.codex_dir.join("models_cache.json"),
                serde_json::to_vec(&current).unwrap(),
            )
            .unwrap();
            current = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        }
        let rows = current["models"].as_array().unwrap();
        assert_eq!(rows.len(), 7, "re-merging must be idempotent");

        let mut slugs: Vec<&str> = rows.iter().map(|r| r["slug"].as_str().unwrap()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), rows.len(), "no duplicate slugs");

        let tako_count = rows
            .iter()
            .filter(|r| r["slug"].as_str().unwrap().starts_with(TAKO_MODEL_PREFIX))
            .count();
        assert_eq!(tako_count, 6, "each tako model appears exactly once");

        // display prefixes never double up across rounds
        for row in rows {
            let name = row["display_name"].as_str().unwrap_or("");
            assert!(
                !name.contains("[Tako] [Tako]"),
                "display prefix must not accumulate: {name}"
            );
            if row["slug"].as_str().unwrap().starts_with(TAKO_MODEL_PREFIX) {
                assert!(
                    name.starts_with(TAKO_DISPLAY_PREFIX),
                    "tako rows always carry the display prefix: {name}"
                );
            } else {
                assert!(
                    !name.starts_with(TAKO_DISPLAY_PREFIX),
                    "official rows never carry the display prefix: {name}"
                );
            }
        }

        // priorities stay contiguous after renumbering
        let prios: Vec<i64> = rows.iter().map(|r| r["priority"].as_i64().unwrap()).collect();
        let expect: Vec<i64> = (1..=rows.len() as i64).collect();
        assert_eq!(prios, expect);
    }

    #[test]
    fn fusion_merged_catalog_dedupes_shared_slugs_and_skips_prefix_in_cache() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        // the cache itself already has a duplicated official row and a stale
        // merged artifact row
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4 clone"},
                {"slug":"tako-stale-model","display_name":"[Tako] Stale"}
            ]}"#,
        )
        .unwrap();
        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"tako-gpt-6.2-sol","display_name":"GPT-6.2 Sol double-prefixed input"}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        // 1 official row (deduped) + 1 tako row (double-prefixed input deduped
        // onto the same final slug)
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[0]["display_name"], "GPT-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
    }

    #[test]
    fn fusion_merged_catalog_drops_tako_mode_ghost_rows_from_cache() {
        // While running in full-Tako mode the client caches the unprefixed
        // rows of /codex/models. In fusion those slugs would be routed to the
        // OFFICIAL upstream (no prefix) and fail, and their display names
        // collide with the [Tako] rows — the exact duplication users saw.
        // Rows carrying our synthesized base_instructions template are ghosts
        // and must never enter the official section.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_val = json!({
            "models": [
                {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gemini-4-neon", "display_name": "Gemini 4 Neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gpt-5.4", "display_name": "GPT-5.4", "base_instructions": "real official instructions"},
                {"slug": "gpt-5.5", "display_name": "GPT-5.5"}
            ]
        });
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            serde_json::to_vec(&cache_val).unwrap(),
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"}
        ]});
        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        let slugs: Vec<&str> = rows.iter().map(|r| r["slug"].as_str().unwrap()).collect();
        assert_eq!(slugs, vec!["gpt-5.4", "gpt-5.5", "tako-gpt-6.2-sol"]);
        // official rows missing base_instructions entirely are untouched, and
        // no unprefixed ghost of a Tako-only model survives
        assert!(!slugs.contains(&"gpt-6.2-sol"));
    }

    #[test]
    fn sanitize_codex_models_cache_removes_artifacts_and_keeps_official_rows() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_path = paths.codex_dir.join("models_cache.json");
        let cache_val = json!({
            "fetched_at": 123,
            "models": [
                {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "gemini-4-neon", "display_name": "Gemini 4 Neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS},
                {"slug": "tako-claude-opus-5-5", "display_name": "[Tako] Claude Opus 5.5"},
                {"slug": "gpt-5.4", "display_name": "GPT-5.4"},
                {"slug": "gpt-5.5", "display_name": "GPT-5.5", "base_instructions": "official real ones"}
            ]
        });
        fs::write(
            &cache_path,
            serde_json::to_vec(&cache_val).unwrap(),
        )
        .unwrap();

        sanitize_codex_models_cache(&paths);
        let val: Value =
            serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        let slugs: Vec<&str> = val["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, vec!["gpt-5.4", "gpt-5.5"]);
        // non-model keys survive the rewrite
        assert_eq!(val["fetched_at"], json!(123));

        // already-clean files are left byte-identical (no rewrite)
        let clean_bytes = fs::read(&cache_path).unwrap();
        sanitize_codex_models_cache(&paths);
        assert_eq!(fs::read(&cache_path).unwrap(), clean_bytes);

        // missing / invalid files are no-ops, never errors
        let tmp2 = tempfile::TempDir::new().unwrap();
        let paths2 = AppPaths::for_test(tmp2.path());
        sanitize_codex_models_cache(&paths2);
        fs::create_dir_all(&paths2.codex_dir).unwrap();
        fs::write(paths2.codex_dir.join("models_cache.json"), b"not json").unwrap();
        sanitize_codex_models_cache(&paths2);
        assert_eq!(
            fs::read(paths2.codex_dir.join("models_cache.json")).unwrap(),
            b"not json"
        );
    }

    #[test]
    fn codex_default_base_instructions_enforces_one_go_completion_and_legacy_compat() {
        let upstream = json!({
            "data": [
                {"id": "gemini-4-neon", "owned_by": "google", "supported_endpoint_types": ["openai", "openai-response", "gemini"]}
            ]
        });
        let pricing = PricingCache::default();
        let catalog = build_codex_models_catalog(&upstream, &pricing, None);
        let neon = catalog["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["slug"].as_str() == Some("gemini-4-neon"))
            .expect("gemini-4-neon must be in codex catalog");
        let instr = neon["base_instructions"].as_str().unwrap();
        assert_eq!(instr, DEFAULT_CODEX_BASE_INSTRUCTIONS);
        assert!(instr.contains("# Autonomy and One-Go Completion"));
        assert!(instr.contains("ask the user to reply \"continue\" / \"继续\""));
        assert!(instr.contains("If the user simply replied 'continue'"));
        assert!(instr.contains("[file.ts](/abs/path/to/file.ts)"));
        assert!(instr.contains("never use image embed syntax `![...]`"));

        // Both current and legacy 167-char synthesized base_instructions must be
        // recognized as Tako template rows so fusion upgrades never leak ghost rows
        // or harvest our own synthesized templates as official GPT instructions.
        assert!(is_tako_template_row(
            &json!({"slug": "gemini-4-neon", "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS})
        ));
        assert!(is_tako_template_row(
            &json!({"slug": "gemini-4-neon", "base_instructions": LEGACY_DEFAULT_CODEX_BASE_INSTRUCTIONS})
        ));
        assert!(!is_tako_template_row(
            &json!({"slug": "gpt-5.4", "base_instructions": "You are Codex, an agent based on GPT-5."})
        ));
    }

    #[test]
    fn fusion_merged_catalog_none_falls_back_to_cached_tako_rows() {
        // Transient outage path: no fresh upstream rows. Cached tako- rows are
        // preserved (deduped, prefix-normalized) instead of vanishing.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            r#"{"models":[
                {"slug":"gpt-5.4","display_name":"GPT-5.4"},
                {"slug":"tako-gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
                {"slug":"tako-claude-opus-5-5","display_name":"[Tako] Claude Opus 5.5"}
            ]}"#,
        )
        .unwrap();
        let merged = build_fusion_merged_catalog(&paths, None);
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[2]["display_name"], "[Tako] Claude Opus 5.5");
        assert_eq!(rows[2]["multi_agent_version"], "v1");
    }

    #[test]
    fn fusion_drops_tako_ghost_rows_even_when_client_strips_base_instructions() {
        // Real Codex clients omit `base_instructions` when writing
        // `models_cache.json` on disk, while keeping Tako's localized
        // ` · 便宜/适中/贵` description suffix. Both sanitize and merge must
        // still drop those unprefixed ghost rows and preserve genuine official
        // rows.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let cache_path = paths.codex_dir.join("models_cache.json");
        fs::write(
            &cache_path,
            r#"{"models":[
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","description":"1M · 6.2 编程与智能体主力 · 适中"},
                {"slug":"swe-2-1","display_name":"SWE-2.1","description":"262K · 新一代专精编码智能体 · 便宜"},
                {"slug":"gpt-5.4","display_name":"GPT-5.4","description":"Latest frontier agentic coding model."}
            ]}"#,
        )
        .unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"swe-2-1","display_name":"SWE-2.1"}
        ]});

        let merged = build_fusion_merged_catalog(&paths, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["slug"], "gpt-5.4");
        assert_eq!(rows[1]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[1]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[2]["slug"], "tako-swe-2-1");
        assert_eq!(rows[2]["display_name"], "[Tako] SWE-2.1");

        sanitize_codex_models_cache(&paths);
        let cleaned: Value = serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
        let cleaned_slugs: Vec<&str> = cleaned["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["slug"].as_str().unwrap())
            .collect();
        assert_eq!(cleaned_slugs, vec!["gpt-5.4"]);
    }

    #[test]
    fn upstream_headers_for_codex_official_pass_authorization_through_verbatim() {
        // CodexOfficial must copy the client Authorization header untouched
        // and must never receive an injected Tako bearer token.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        crate::config::save_switch_auth(&paths, Some("cr_must_not_leak"), Some("1"), Some("oauth")).unwrap();

        let mut incoming = hyper::HeaderMap::new();
        incoming.insert("authorization", HeaderValue::from_static("Bearer user-official-token"));
        incoming.insert("openai-beta", HeaderValue::from_static("responses=experimental"));
        incoming.insert("content-length", HeaderValue::from_static("123"));

        let out = build_upstream_headers(&paths, &incoming, ClientKind::CodexOfficial);
        assert_eq!(
            out.get("authorization").unwrap().to_str().unwrap(),
            "Bearer user-official-token",
            "official token forwarded verbatim"
        );
        assert!(
            !out.get("authorization").unwrap().to_str().unwrap().contains("cr_must_not_leak"),
            "tako key must never ride on official requests"
        );
        assert!(out.get("openai-beta").is_some(), "client beta flags pass through");
        assert!(out.get("content-length").is_none(), "hop headers still stripped");

        // contrast: plain Codex kind replaces Authorization with the Tako key
        let out2 = build_upstream_headers(&paths, &incoming, ClientKind::Codex);
        assert_eq!(
            out2.get("authorization").unwrap().to_str().unwrap(),
            "Bearer cr_must_not_leak"
        );
    }

    #[test]
    fn official_failure_never_falls_back_to_tako() {
        // Unprefixed / malformed bodies stay on the official route (None).
        // A later 5xx from chatgpt.com cannot be reclassified onto Tako.
        assert!(strip_tako_model_prefix(br#"{"model":"gpt-5.4"}"#).is_none());
        assert!(strip_tako_model_prefix(b"not-json").is_none());
        // Prefixed bodies are rewritten once; the official token is not involved.
        let rewritten = strip_tako_model_prefix(br#"{"model":"tako-claude-opus-5-5"}"#).unwrap();
        let val: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(val["model"], "claude-opus-5-5");

        let official = format!(
            "{CODEX_OFFICIAL_UPSTREAM_BASE}{}",
            map_codex_official_path("/v1/responses")
        );
        assert_eq!(
            official,
            "https://chatgpt.com/backend-api/codex/responses"
        );
        assert!(
            !official.contains("127.0.0.1"),
            "official upstream is not the local Tako proxy"
        );
    }

    /// Live `/api/pricing` item captured 2026-12-01. `enable_groups` has no
    /// `default` (the live `usable_group` map renamed that bucket), and `tags`
    /// is the comma-separated string `反代,Vision,1M,仅Claude Code`.
    /// Channel names in the fixture are placeholders; ratios and prices match
    /// the captured item.
    const LIVE_OPUS_5_5_PRICING_2026_12_01: &str =
        include_str!("../fixtures/live_opus_5_5_pricing_2026_12_01.json");

    fn catalog_ids(catalog: &Value, list_key: &str, id_key: &str) -> Vec<String> {
        catalog
            .get(list_key)
            .and_then(Value::as_array)
            .unwrap_or(&Vec::new())
            .iter()
            .filter_map(|row| row.get(id_key).and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn live_pricing_opus_5_5_without_default_group_stays_in_plaza() {
        let pricing_body: Value =
            serde_json::from_str(LIVE_OPUS_5_5_PRICING_2026_12_01).expect("live fixture parses");
        let item = &pricing_body["data"][0];
        assert_eq!(item["model_name"], "claude-opus-5-5");
        assert!(
            !item["enable_groups"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g.as_str() == Some("default")),
            "fixture must keep the live no-default-group shape"
        );
        assert!(
            item["tags"].as_str().unwrap().contains("仅Claude Code"),
            "fixture must keep the live claude-code-only tag"
        );
        let channel_names: Vec<&str> = item["channels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|ch| ch.get("channel_name").and_then(Value::as_str))
            .collect();
        assert!(
            channel_names.iter().all(|name| name.starts_with("relay-pool-")),
            "public fixture must not name upstream suppliers, got {channel_names:?}"
        );

        let plaza = build_plaza_model_options(&pricing_body, &HashMap::new());
        let opus = plaza
            .models
            .iter()
            .find(|m| m.id == "claude-opus-5-5")
            .expect("plaza must keep claude-opus-5-5 even without a default group");
        assert!(opus.visible);
        assert!(opus.recommended);
        assert_eq!(opus.family, "Claude");
        assert_eq!(opus.display_name, "Claude Opus 5.5");
        assert_eq!(opus.vendor_name.as_deref(), Some("Anthropic"));
        assert!(
            opus.tags.iter().any(|t| t == "仅Claude Code"),
            "claude-code-only tag must not hide the model, got {:?}",
            opus.tags
        );
        assert!(plaza.recommended_ids.iter().any(|id| id == "claude-opus-5-5"));
        assert!(
            opus.input_usd_per_m.is_some() && opus.output_usd_per_m.is_some(),
            "authorized groups must still produce a visible price, got in={:?} out={:?}",
            opus.input_usd_per_m,
            opus.output_usd_per_m
        );
    }

    /// Live `/v1/models` returns both Claude 5.5 ids with `owned_by: "google gemini"`
    /// because `supported_endpoint_types` includes `gemini`. Catalog membership is
    /// the model id, and `/api/pricing` must not inject models the key's `/v1/models`
    /// did not authorize.
    #[test]
    fn google_gemini_owner_keeps_claude_5_5_and_pricing_does_not_inject_catalog() {
        let upstream = json!({
            "data": [
                {
                    "id": "claude-opus-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "id": "claude-sonnet-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "id": "models/gemini-3.8-flash",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["gemini", "openai", "anthropic"]
                },
                {
                    "id": "gemini-4-neon",
                    "owned_by": "google",
                    "supported_endpoint_types": ["gemini", "openai"]
                },
                {
                    "id": "gemma-3-27b",
                    "owned_by": "google",
                    "supported_endpoint_types": ["gemini", "openai", "anthropic"]
                },
                {
                    "id": "deepseek-v4-pro",
                    "owned_by": "deepseek",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gpt-6.2-sol",
                    "owned_by": "openai",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        let pricing_body = json!({
            "data": [
                {
                    "model_name": "claude-opus-5-5",
                    "owned_by": "google gemini",
                    "supported_endpoint_types": ["anthropic", "openai", "gemini"]
                },
                {
                    "model_name": "web_search",
                    "owned_by": "openai",
                    "supported_endpoint_types": ["search", "openai", "anthropic", "gemini"]
                },
                {
                    "model_name": "secret-unlisted-model",
                    "supported_endpoint_types": ["anthropic", "openai"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&pricing_body);
        let empty = PricingCache::default();

        assert_eq!(
            infer_vendor_name(
                "claude-opus-5-5",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Anthropic")
        );
        assert_eq!(
            infer_vendor_name(
                "claude-sonnet-5-5",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Anthropic")
        );
        assert_eq!(
            infer_vendor_name(
                "gemini-3.8-flash",
                Some(&json!({"owned_by": "google gemini"}))
            )
            .as_deref(),
            Some("Google")
        );

        for pricing_cache in [&pricing, &empty] {
            let claude = build_claude_models_catalog(&upstream, pricing_cache);
            let claude_ids = catalog_ids(&claude, "data", "id");
            assert!(
                claude_ids.iter().any(|id| id == "claude-opus-5-5"),
                "claude catalog dropped opus-5-5: {claude_ids:?}"
            );
            assert!(
                claude_ids.iter().any(|id| id == "claude-sonnet-5-5"),
                "claude catalog dropped sonnet-5-5: {claude_ids:?}"
            );
            assert!(
                claude_ids.iter().any(|id| id == "gemini-3.8-flash"),
                "claude catalog should unlock normalized gemini-3.8-flash: {claude_ids:?}"
            );
            assert!(
                !claude_ids.iter().any(|id| id.starts_with("models/") || id.contains("gemma")),
                "claude catalog kept unnormalized models/ prefix or gemma model: {claude_ids:?}"
            );
            assert!(!claude_ids.iter().any(|id| id == "gemini-4-neon"));
            assert!(!claude_ids.iter().any(|id| id == "deepseek-v4-pro"));
            assert!(!claude_ids.iter().any(|id| id == "web_search"));
            assert!(!claude_ids.iter().any(|id| id == "secret-unlisted-model"));

            let recommended =
                filter_claude_models_catalog(&claude, &ClientModelFilter::default_claude());
            let recommended_ids = catalog_ids(&recommended, "data", "id");
            assert!(recommended_ids.iter().any(|id| id == "claude-opus-5-5"));
            assert!(recommended_ids.iter().any(|id| id == "claude-sonnet-5-5"));

            let inference =
                build_claude_inference_models(&claude, &ClientModelFilter::default_claude());
            let inference_names: Vec<&str> = inference
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row.get("name").and_then(Value::as_str))
                .collect();
            assert!(inference_names.contains(&"claude-opus-5-5"), "{inference_names:?}");
            assert!(inference_names.contains(&"claude-sonnet-5-5"), "{inference_names:?}");

            let claude_options = build_claude_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter::default_claude(),
            );
            for id in ["claude-opus-5-5", "claude-sonnet-5-5"] {
                let model = claude_options
                    .models
                    .iter()
                    .find(|m| m.id == id)
                    .unwrap_or_else(|| panic!("{id} missing from claude options"));
                assert!(model.visible, "{id} not visible under default claude filter");
                assert_eq!(model.vendor_name.as_deref(), Some("Anthropic"));
            }
            assert!(claude_options.models.iter().any(|m| m.id == "gemini-3.8-flash"));
            assert!(claude_options.models.iter().all(|m| {
                m.id != "web_search"
                    && m.id != "secret-unlisted-model"
                    && !m.id.starts_with("models/")
                    && !m.id.contains("gemma")
                    && m.id != "deepseek-v4-pro"
            }));

            let codex = build_codex_models_catalog(&upstream, pricing_cache, None);
            let codex_ids = catalog_ids(&codex, "models", "slug");
            assert!(codex_ids.iter().any(|id| id == "claude-opus-5-5"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "claude-sonnet-5-5"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "gemini-3.8-flash"), "{codex_ids:?}");
            assert!(codex_ids.iter().any(|id| id == "gemini-4-neon"), "{codex_ids:?}");
            assert!(!codex_ids.iter().any(|id| id.starts_with("models/") || id.contains("gemma")));
            assert!(!codex_ids.iter().any(|id| id == "deepseek-v4-pro"));
            assert!(!codex_ids.iter().any(|id| id == "web_search"));
            assert!(!codex_ids.iter().any(|id| id == "secret-unlisted-model"));

            let codex_options = build_codex_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter {
                    mode: ModelFilterMode::All,
                    enabled_ids: Vec::new(),
                },
            );
            for id in ["claude-opus-5-5", "claude-sonnet-5-5", "gemini-3.8-flash", "gemini-4-neon"] {
                assert!(
                    codex_options.models.iter().any(|m| m.id == id && m.visible),
                    "{id} missing from codex options: {:?}",
                    codex_options.models.iter().map(|m| &m.id).collect::<Vec<_>>()
                );
            }
            assert!(codex_options.models.iter().all(|m| {
                m.id != "web_search"
                    && m.id != "secret-unlisted-model"
                    && !m.id.starts_with("models/")
                    && !m.id.contains("gemma")
            }));

            let workbuddy = build_workbuddy_model_options(
                &upstream,
                pricing_cache,
                &HashMap::new(),
                &ClientModelFilter {
                    mode: ModelFilterMode::All,
                    enabled_ids: Vec::new(),
                },
            );
            let workbuddy_ids: Vec<&str> =
                workbuddy.models.iter().map(|m| m.id.as_str()).collect();
            assert!(!workbuddy_ids.contains(&"web_search"), "{workbuddy_ids:?}");
            assert!(!workbuddy_ids.contains(&"secret-unlisted-model"), "{workbuddy_ids:?}");
        }
    }

    #[test]
    fn fusion_merged_catalog_prefers_official_upstream_and_disables_websockets() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let official_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol","prefer_websockets":true},
            {"slug":"gpt-5.4","display_name":"GPT-5.4","prefer_websockets":true}
        ]});
        let tako_catalog = json!({"models":[
            {"slug":"gpt-6.2-sol","display_name":"GPT-6.2 Sol"},
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash"}
        ]});

        let merged = build_fusion_merged_catalog_with_official(
            &paths,
            Some(&official_catalog),
            Some(&tako_catalog),
        );
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["slug"], "gpt-6.2-sol");
        assert_eq!(rows[1]["slug"], "gpt-5.4");
        assert_eq!(rows[2]["slug"], "tako-gpt-6.2-sol");
        assert_eq!(rows[2]["display_name"], "[Tako] GPT-6.2 Sol");
        assert_eq!(rows[3]["slug"], "tako-deepseek-v4.1-flash");
        assert_eq!(rows[3]["display_name"], "[Tako] DeepSeek V4.1 Flash");
        for row in rows {
            assert_eq!(row["prefer_websockets"], false);
        }
        // official rows keep upstream v2; proxy-routed tako rows pin v1
        assert_eq!(rows[0]["multi_agent_version"], "v2");
        assert_eq!(rows[1]["multi_agent_version"], "v2");
        assert_eq!(rows[2]["multi_agent_version"], "v1");
        assert_eq!(rows[3]["multi_agent_version"], "v1");
    }

    #[test]
    fn migrate_codex_fusion_active_model_rewrites_tako_only_slug() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        let config_path = paths.codex_dir.join("config.toml");
        fs::write(
            &config_path,
            "model = \"deepseek-v4.1-flash\"\nmodel_provider = \"openai\"\nopenai_base_url = \"http://127.0.0.1:18419/codex/v1\"\nmodel_catalog_json = \"/tmp/cat.json\"\n",
        )
        .unwrap();

        let merged = json!({"models":[
            {"slug":"gpt-6.2-sol"},
            {"slug":"tako-deepseek-v4.1-flash"}
        ]});
        migrate_codex_fusion_active_model(&paths, &merged);

        let updated = fs::read_to_string(&config_path).unwrap();
        assert!(updated.contains("model = \"tako-deepseek-v4.1-flash\""));
    }

    #[test]
    fn strip_tako_model_prefix_for_request_handles_zstd_and_gzip() {
        use std::io::Write;

        // Helper: build a valid RFC 8878 single-raw-block zstd frame (len <= 255).
        let wrap_zstd_raw = |payload: &[u8]| -> Vec<u8> {
            assert!(payload.len() <= 255);
            let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0x20, payload.len() as u8];
            let block_hdr = ((payload.len() as u32) << 3) | 1; // Last_Block=1, Raw_Block=0
            frame.extend_from_slice(&block_hdr.to_le_bytes()[..3]);
            frame.extend_from_slice(payload);
            frame
        };

        // 1. zstd-compressed Tako model -> decompressed & prefix stripped
        let zstd_tako = wrap_zstd_raw(br#"{"model":"tako-deepseek-v4.1-flash","input":"hi"}"#);
        let mut zstd_headers = hyper::HeaderMap::new();
        zstd_headers.insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static("zstd"),
        );
        let rewritten = strip_tako_model_prefix_for_request(&zstd_headers, &zstd_tako)
            .expect("zstd tako request must rewrite");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["model"], "deepseek-v4.1-flash");

        // 2. zstd-compressed Official model -> returns None (stays on official route)
        let zstd_official = wrap_zstd_raw(br#"{"model":"gpt-6.2-sol","input":"hi"}"#);
        assert!(strip_tako_model_prefix_for_request(&zstd_headers, &zstd_official).is_none());

        // 3. gzip-compressed Tako model -> decompressed & prefix stripped
        let mut gz_encoder =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz_encoder
            .write_all(br#"{"model":"tako-claude-opus-5-5","input":"hi"}"#)
            .unwrap();
        let gz_tako = gz_encoder.finish().unwrap();
        let mut gz_headers = hyper::HeaderMap::new();
        gz_headers.insert(
            hyper::header::CONTENT_ENCODING,
            hyper::header::HeaderValue::from_static("gzip"),
        );
        let rewritten_gz = strip_tako_model_prefix_for_request(&gz_headers, &gz_tako)
            .expect("gzip tako request must rewrite");
        let parsed_gz: Value = serde_json::from_slice(&rewritten_gz).unwrap();
        assert_eq!(parsed_gz["model"], "claude-opus-5-5");
    }

    #[test]
    fn fusion_preserves_existing_official_rows_when_live_fetch_fails() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();
        // Existing merged catalog already has official + Tako rows; models_cache.json is empty.
        let catalog_path = crate::adapters::codex::CodexAdapter::fusion_catalog_path(&paths);
        fs::write(
            &catalog_path,
            r#"{"models":[
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol"},
                {"slug":"tako-deepseek-v4.1-flash","display_name":"[Tako] DeepSeek V4.1 Flash"}
            ]}"#,
        )
        .unwrap();
        fs::write(paths.codex_dir.join("models_cache.json"), r#"{"models":[]}"#).unwrap();

        let tako_catalog = json!({"models":[
            {"slug":"deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash"}
        ]});
        let merged =
            build_fusion_merged_catalog_with_official(&paths, None, Some(&tako_catalog));
        let rows = merged["models"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["slug"], "gpt-6.2-sol");
        assert_eq!(rows[1]["slug"], "tako-deepseek-v4.1-flash");
        assert_eq!(rows[1]["display_name"], "[Tako] DeepSeek V4.1 Flash");
    }

    #[tokio::test]
    async fn claude_code_route_swaps_placeholder_auth_and_normalizes_1m_model() {
        let captured = Arc::new(std::sync::Mutex::new(
            None::<(String, Option<String>, Option<String>, Value)>,
        ));
        let captured_srv = captured.clone();

        let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend_listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            let Ok((stream, _)) = backend_listener.accept().await else {
                return;
            };
            let io = TokioIo::new(stream);
            let svc = service_fn(move |req: Request<Incoming>| {
                let captured_srv = captured_srv.clone();
                async move {
                    let path = req.uri().path().to_string();
                    let auth = req
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let x_api_key = req
                        .headers()
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let body_bytes = req.into_body().collect().await.unwrap().to_bytes();
                    let body_json: Value = serde_json::from_slice(&body_bytes).unwrap();
                    *captured_srv.lock().unwrap() = Some((path, auth, x_api_key, body_json));
                    Ok::<_, Infallible>(
                        Response::builder()
                            .status(StatusCode::OK)
                            .header("content-type", "application/json")
                            .body(full_body(r#"{"id":"msg_ok","type":"message"}"#))
                            .unwrap(),
                    )
                }
            });
            let _ = http1::Builder::new().serve_connection(io, svc).await;
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{backend_addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();
        crate::config::save_switch_auth(&paths, Some("cr_real_tako_key_999"), None, Some("api_key"))
            .unwrap();

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        let client = Client::builder().no_proxy().build().unwrap();
        let resp = client
            .post(format!("http://{proxy_addr}/claude-code/v1/messages"))
            .header("x-api-key", CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .body(r#"{"model":"claude-sonnet-4-5[1m]","max_tokens":16,"messages":[]}"#)
            .send()
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let resp_json: Value = resp.json().await.unwrap();
        assert_eq!(resp_json["id"], "msg_ok");

        let (upstream_path, upstream_auth, upstream_x_key, upstream_body) =
            captured.lock().unwrap().clone().expect("upstream request captured");
        assert_eq!(upstream_path, "/v1/messages");
        assert_eq!(upstream_auth.as_deref(), Some("Bearer cr_real_tako_key_999"));
        assert!(upstream_x_key.is_none(), "placeholder x-api-key must be stripped");
        assert_eq!(upstream_body["model"], "claude-sonnet-4-5");

        proxy_task.abort();
        backend_task.abort();
    }

    #[tokio::test]
    async fn antigravity_quota_error_is_rewritten_to_google_shape_end_to_end() {
        // Mock upstream that mimics real Tako (new-api) behavior: 429 with an
        // OpenAI-shaped error body for both unary and SSE error frames.
        let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_addr = backend_listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = backend_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| async move {
                        let path = req.uri().path().to_string();
                        let resp = if path.contains("streamGenerateContent") {
                            // Mid-stream failure shape: HTTP 200 SSE whose terminal
                            // frame carries the OpenAI-format error object.
                            let sse = concat!(
                                "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"working\"}]}}]}\n\n",
                                "data: {\"error\":{\"message\":\"user quota is not enough, user quota: 0, need quota: 500000 (request id: mid123)\",\"type\":\"insufficient_quota\"}}\n\n"
                            );
                            Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "text/event-stream")
                                .body(full_body(sse))
                                .unwrap()
                        } else {
                            Response::builder()
                                .status(StatusCode::TOO_MANY_REQUESTS)
                                .header("content-type", "application/json; charset=utf-8")
                                .body(full_body(r#"{"error":{"code":"","message":"user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)","type":"new_api_error"}}"#))
                                .unwrap()
                        };
                        Ok::<_, Infallible>(resp)
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = read_switch_state(&paths);
        st.base_url = format!("http://{backend_addr}");
        crate::config::save_switch_state(&paths, &st).unwrap();
        crate::config::save_switch_auth(&paths, Some("cr_real_tako_key_999"), None, Some("api_key"))
            .unwrap();

        let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_task = tokio::spawn(async move {
            let _ = serve_proxy_on_listener(proxy_listener, paths).await;
        });

        let client = Client::builder().no_proxy().build().unwrap();

        // 1. Non-streaming 429 business error: body must surface the real Tako
        //    message in canonical Google shape so the IDE can render it.
        let resp = client
            .post(format!(
                "http://{proxy_addr}/v1beta/models/gemini-3.1-flash-lite-preview:generateContent"
            ))
            .header("content-type", "application/json")
            .body(r#"{"contents":[{"parts":[{"text":"hi"}]}]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .contains("application/json"));
        let err_json: Value = resp.json().await.unwrap();
        assert_eq!(err_json["error"]["code"].as_u64(), Some(429));
        assert_eq!(err_json["error"]["status"].as_str(), Some("RESOURCE_EXHAUSTED"));
        assert_eq!(
            err_json["error"]["message"].as_str(),
            Some("user quota is not enough, user quota: 0, need quota: 500000 (request id: abc123)")
        );

        // 2. Mid-stream SSE error frame: rewritten into canonical Google shape
        //    while content frames pass through.
        let resp = client
            .post(format!(
                "http://{proxy_addr}/v1beta/models/gemini-3.1-flash-lite-preview:streamGenerateContent?alt=sse"
            ))
            .header("content-type", "application/json")
            .body(r#"{"contents":[{"parts":[{"text":"hi"}]}]}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let sse_text = resp.text().await.unwrap();
        assert!(sse_text.contains("\"candidates\""), "content frame survives: {sse_text}");
        assert!(
            sse_text.contains("\"status\":\"RESOURCE_EXHAUSTED\""),
            "error frame rewritten: {sse_text}"
        );
        assert!(sse_text.contains("user quota is not enough"));
        assert!(sse_text.contains("\"code\":429"), "429 inferred for quota type: {sse_text}");

        proxy_task.abort();
        backend_task.abort();
    }

    #[test]
    fn parse_and_attach_aihot_leaderboard_matches_dots_and_effort_suffixes() {
        let payload = json!({
            "data": {
                "board": "overall",
                "entries": [
                    {"rank": 1, "score": 78.3, "slug": "claude-fable-5-2", "name": "Claude Fable 5.2", "url": "https://aihot.news/leaderboard/claude-fable-5-2"},
                    {"rank": 2, "score": 77.3, "slug": "gemini-4-neon", "name": "Gemini 4 Neon"},
                    {"rank": 3, "score": 76.6, "slug": "gemini-4-carbon", "name": "Gemini 4 Carbon"},
                    {"rank": 8, "score": 72.8, "slug": "gpt-6-2-sol", "name": "GPT-6.2 Sol"}
                ]
            }
        });
        let index = parse_aihot_leaderboard(&payload);
        assert_eq!(lookup_aihot_rank("gemini-4-neon", &index).map(|r| r.rank), Some(2));
        assert_eq!(lookup_aihot_rank("gemini-4-neon-high", &index).map(|r| r.rank), Some(2));
        assert_eq!(lookup_aihot_rank("gemini-4-carbon", &index).map(|r| r.rank), Some(3));
        assert_eq!(lookup_aihot_rank("gpt-6.2-sol", &index).map(|r| r.rank), Some(8));
        assert_eq!(
            lookup_aihot_rank("claude-fable-5-2", &index).and_then(|r| r.score),
            Some(78.3)
        );
    }

    #[test]
    fn server_context_window_overrides_local_fallbacks_across_codex_claude_and_antigravity() {
        let pricing = parse_pricing_metadata(&json!({
            "data": [
                {
                    "model_name": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "tags": "Vision,1M",
                    "description": "GPT-6.2 Sol。上下文 1M。"
                },
                {
                    "model_name": "swe-2-1",
                    "context_window": 1_000_000,
                    "tags": "262K,Vision"
                },
                {
                    "model_name": "gemini-4-neon",
                    "context_window": 400_000,
                    "reasoning_levels": ["low", "high"],
                    "tags": "Reasoning,Vision"
                },
                {
                    "model_name": "grok-imagine-image-quality",
                    "tags": "Vision,生图,8K",
                    "supported_endpoint_types": ["image-generation"]
                }
            ]
        }));

        // Media-only model with 8K resolution tag must not produce an 8000-token context window.
        assert_eq!(
            pricing
                .prices
                .get("grok-imagine-image-quality")
                .and_then(|p| p.context_window),
            None
        );

        // Codex catalog honors server 400K (including rewriting curated 1M prefix) & server 1M upgrade.
        let codex_upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2-1", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let codex_catalog = build_codex_models_catalog(&codex_upstream, &pricing, None);
        let codex_models = codex_catalog["models"].as_array().unwrap();
        let codex_sol = codex_models
            .iter()
            .find(|m| m["slug"].as_str() == Some("gpt-6.2-sol"))
            .unwrap();
        assert_eq!(codex_sol["context_window"].as_u64(), Some(400_000));
        assert!(
            codex_sol["description"]
                .as_str()
                .unwrap()
                .starts_with("400K · "),
            "expected description prefix rewritten to 400K, got: {:?}",
            codex_sol["description"]
        );
        let codex_swe = codex_models
            .iter()
            .find(|m| m["slug"].as_str() == Some("swe-2-1"))
            .unwrap();
        assert_eq!(codex_swe["context_window"].as_u64(), Some(1_000_000));

        // Claude catalog honors server 400K & 1M upgrade, stamps source in cache, and strips on wire.
        let claude_upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]},
                {"id": "swe-2-1", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });
        let claude_catalog = build_claude_models_catalog(&claude_upstream, &pricing);
        let claude_data = claude_catalog["data"].as_array().unwrap();
        let claude_sol = claude_data
            .iter()
            .find(|m| m["id"].as_str() == Some("gpt-6.2-sol"))
            .unwrap();
        assert_eq!(claude_sol["max_input_tokens"].as_u64(), Some(400_000));
        assert_eq!(claude_sol["context_window_source"].as_str(), Some("server"));

        let wire_encoded = encode_claude_models_response_wire_ids(claude_catalog.clone());
        assert!(wire_encoded["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m.get("context_window_source").is_none()));

        // load_claude_model_context_windows trusts server-authored cache: caps gpt-6.2-sol at 400K
        // and lifts swe-2-1 (no longer capped even though it is in KNOWN_NON_1M_TAKO_CLAUDE_MODELS).
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();
        fs::write(
            claude_catalog_cache_path(&paths),
            serde_json::to_vec(&claude_catalog).unwrap(),
        )
        .unwrap();
        let windows: HashMap<String, u64> =
            load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude())
                .into_iter()
                .collect();
        assert_eq!(
            windows.get(&encode_claude_wire_model_id("gpt-6.2-sol")),
            Some(&400_000)
        );
        assert!(
            !windows.contains_key(&encode_claude_wire_model_id("swe-2-1")),
            "server 1M upgrade must prevent local KNOWN_NON_1M fallback from re-capping swe-2-1"
        );

        // Antigravity expansion preserves upstream inputTokenLimit and falls back to server pricing context_window.
        let agy_upstream = json!({
            "models": [
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"},
                {"name": "models/gemini-4-hydrogen", "displayName": "gemini-4-hydrogen", "inputTokenLimit": 400_000}
            ]
        });
        let (expanded, _) = expand_models_catalog_with_filter(agy_upstream, &pricing, None);
        let agy_models = expanded["models"].as_array().unwrap();
        let neon_high = agy_models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(neon_high["inputTokenLimit"].as_u64(), Some(400_000));
        let hydrogen = agy_models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-hydrogen"))
            .unwrap();
        assert_eq!(hydrogen["inputTokenLimit"].as_u64(), Some(400_000));
    }

    #[test]
    fn ui_model_options_honor_server_context_window_and_description_prefix() {
        let pricing_body = json!({
            "data": [
                {
                    "model_name": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "tags": "Vision,1M",
                    "supported_endpoint_types": ["openai", "openai-response", "anthropic"]
                },
                {
                    "model_name": "gemini-4-neon",
                    "context_window": 400_000,
                    "tags": "Reasoning,Vision",
                    "supported_endpoint_types": ["gemini", "openai"]
                },
                {
                    "model_name": "gemini-3.8-flash",
                    "context_window": 400_000,
                    "tags": "Reasoning,Vision,1M",
                    "supported_endpoint_types": ["gemini", "openai"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&pricing_body);
        let perf: HashMap<String, ModelPerfInfo> = HashMap::new();

        // 1. Server pricing 400K rewrites curated "1M · ..." prefix across all 5 UI option builders.
        let codex_up = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let codex_ui = build_codex_model_options(&codex_up, &pricing, &perf, &ClientModelFilter::default_codex());
        let codex_sol = codex_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(codex_sol.context_window, Some(400_000));
        assert!(codex_sol.description.starts_with("400K · "), "codex desc: {}", codex_sol.description);

        let claude_up = json!({
            "data": [
                {"id": "gpt-6.2-sol", "owned_by": "openai", "supported_endpoint_types": ["openai", "anthropic"]}
            ]
        });
        let claude_ui = build_claude_model_options(&claude_up, &pricing, &perf, &ClientModelFilter::default_claude());
        let claude_sol = claude_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(claude_sol.context_window, Some(400_000));
        assert!(claude_sol.description.starts_with("400K · "), "claude desc: {}", claude_sol.description);

        let wb_ui = build_workbuddy_model_options(&codex_up, &pricing, &perf, &ClientModelFilter::default_workbuddy());
        let wb_sol = wb_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(wb_sol.context_window, Some(400_000));
        assert!(wb_sol.description.starts_with("400K · "), "workbuddy desc: {}", wb_sol.description);

        let agy_up = json!({
            "models": [
                {"name": "models/gemini-3.8-flash", "displayName": "gemini-3.8-flash"},
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon"}
            ]
        });
        let agy_ui = build_antigravity_model_options(&agy_up, &pricing, &perf, &ClientModelFilter::default_antigravity());
        let agy_flash = agy_ui.models.iter().find(|m| m.id == "gemini-3.8-flash").unwrap();
        assert_eq!(agy_flash.context_window, Some(400_000));
        assert!(agy_flash.description.starts_with("400K · "), "agy desc: {}", agy_flash.description);
        let agy_neon = agy_ui.models.iter().find(|m| m.id == "gemini-4-neon").unwrap();
        assert_eq!(agy_neon.context_window, Some(400_000));

        let plaza_ui = build_plaza_model_options(&pricing_body, &perf);
        let plaza_sol = plaza_ui.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(plaza_sol.context_window, Some(400_000));
        assert!(plaza_sol.description.starts_with("400K · "), "plaza desc: {}", plaza_sol.description);

        // 2. When pricing has no server context_window (only local fallback), upstream catalog limits still win.
        let fallback_only_pricing = parse_pricing_metadata(&json!({
            "data": [
                {"model_name": "gpt-6.2-sol", "tags": "Vision"},
                {"model_name": "gemini-4-neon", "tags": "Reasoning,Vision"}
            ]
        }));
        assert!(!fallback_only_pricing.prices["gpt-6.2-sol"].context_window_from_server);
        assert!(!fallback_only_pricing.prices["gemini-4-neon"].context_window_from_server);

        let agy_up_with_limit = json!({
            "models": [
                {"name": "models/gemini-4-neon", "displayName": "gemini-4-neon", "inputTokenLimit": 400_000}
            ]
        });
        let agy_ui2 = build_antigravity_model_options(
            &agy_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_antigravity(),
        );
        let agy_neon2 = agy_ui2.models.iter().find(|m| m.id == "gemini-4-neon").unwrap();
        assert_eq!(agy_neon2.context_window, Some(400_000));

        let claude_up_with_limit = json!({
            "data": [
                {
                    "id": "gpt-6.2-sol",
                    "owned_by": "openai",
                    "max_input_tokens": 400_000,
                    "supported_endpoint_types": ["openai", "anthropic"]
                }
            ]
        });
        let claude_ui2 = build_claude_model_options(
            &claude_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_claude(),
        );
        let claude_sol2 = claude_ui2.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(claude_sol2.context_window, Some(400_000));
        assert!(claude_sol2.description.starts_with("400K · "), "claude upstream desc: {}", claude_sol2.description);

        let codex_up_with_limit = json!({
            "data": [
                {
                    "id": "gpt-6.2-sol",
                    "context_window": 400_000,
                    "supported_endpoint_types": ["openai", "openai-response"]
                }
            ]
        });
        let codex_ui2 = build_codex_model_options(
            &codex_up_with_limit,
            &fallback_only_pricing,
            &perf,
            &ClientModelFilter::default_codex(),
        );
        let codex_sol2 = codex_ui2.models.iter().find(|m| m.id == "gpt-6.2-sol").unwrap();
        assert_eq!(codex_sol2.context_window, Some(400_000));
        assert!(codex_sol2.description.starts_with("400K · "), "codex upstream desc: {}", codex_sol2.description);
    }

    #[test]
    fn unified_catalog_v2_parses_open_capabilities_media_spec_exact_modalities_and_presets() {
        let unified_body = json!({
            "success": true,
            "schema_version": 2,
            "etag": "W/\"cat-v2-test\"",
            "capabilities": [
                { "id": "chat", "label_zh": "对话", "order": 10 },
                { "id": "video", "label_zh": "视频", "order": 30 },
                { "id": "3d", "label_zh": "3D 资产", "order": 80 }
            ],
            "capability_tags": [
                { "id": "video.first_last_frame", "capability": "video", "label_zh": "首尾帧" },
                { "id": "video.audio_sync", "capability": "video", "label_zh": "音画同步" }
            ],
            "client_presets": {
                "desktop": {
                    "codex": {
                        "recommended_models": ["gpt-6.3-astra", "swe-2-1"],
                        "featured_models": ["gpt-6.3-astra"],
                        "excluded_families": ["gemini"]
                    },
                    "antigravity": {
                        "extra_allowed_models": ["gemini-3.1-flash-image"]
                    }
                },
                "cli": {
                    "claude_cli": { "default_model": "claude-opus-5-5" }
                }
            },
            "models": [
                {
                    "id": "gpt-6.3-astra",
                    "capability": "chat",
                    "capability_tags": ["reasoning", "code"],
                    "input_modalities": ["text", "image"],
                    "output_modalities": ["text"],
                    "context_window": 1_000_000,
                    "effective_context_window": 450_000,
                    "max_output_tokens": 128_000,
                    "reasoning_levels": ["low", "medium", "high", "xhigh"],
                    "default_reasoning_level": "xhigh",
                    "client_overrides": {
                        "codex": { "effective_window_percent": 90 }
                    },
                    "endpoints": ["openai", "openai-response", "anthropic"],
                    "quota_type": 0,
                    "model_ratio": 1.2,
                    "completion_ratio": 4.0
                },
                {
                    "id": "swe-2-1",
                    "capability": "chat",
                    "capability_tags": ["code"],
                    "input_modalities": ["text"],
                    "output_modalities": ["text"],
                    "context_window": 262_000,
                    "effective_context_window": 262_000,
                    "endpoints": ["openai", "openai-response", "anthropic"],
                    "quota_type": 0,
                    "model_ratio": 0.5,
                    "completion_ratio": 2.0
                },
                {
                    "id": "happywan-pro",
                    "capability": "video",
                    "capability_tags": ["video.first_last_frame", "video.audio_sync"],
                    "media_spec": {
                        "video": {
                            "modes": ["text_to_video", "image_to_video", "first_last_frame"],
                            "resolutions": ["720p", "1080p"],
                            "durations": { "values": [5, 10, 15, 30, 45], "supports_auto_duration": true }
                        }
                    },
                    "endpoints": ["openai-video", "openai-response"],
                    "quota_type": 1,
                    "model_price": 0.5
                },
                {
                    "id": "mesh-forge-1",
                    "capability": "3d",
                    "capability_tags": ["3d.pbr"],
                    "endpoints": ["3d-generation"],
                    "quota_type": 1,
                    "model_price": 1.0
                }
            ]
        });

        let pricing = parse_pricing_metadata(&unified_body);
        assert_eq!(pricing.schema_version, 2);
        assert_eq!(pricing.capability_defs.len(), 3);
        assert_eq!(pricing.capability_tag_defs.len(), 2);

        let v1_synth = synthesize_v1_models_from_unified_catalog(&unified_body);
        let codex_cat = build_codex_models_catalog(&v1_synth, &pricing, None);
        let codex_models = codex_cat["models"].as_array().unwrap();
        let codex_slugs: Vec<&str> = codex_models
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        // Video (even with openai-response endpoint!) and future 3d capabilities are strictly isolated out of Codex!
        assert!(codex_slugs.contains(&"gpt-6.3-astra"));
        assert!(codex_slugs.contains(&"swe-2-1"));
        assert!(!codex_slugs.contains(&"happywan-pro"));
        assert!(!codex_slugs.contains(&"mesh-forge-1"));

        let astra = codex_models.iter().find(|m| m["slug"] == "gpt-6.3-astra").unwrap();
        assert_eq!(astra["context_window"], json!(450_000));
        assert_eq!(astra["effective_context_window_percent"], json!(90));
        assert_eq!(astra["default_reasoning_level"], json!("xhigh"));
        assert_eq!(astra["input_modalities"], json!(["text", "image"]));

        let swe = codex_models.iter().find(|m| m["slug"] == "swe-2-1").unwrap();
        // Pure-text model gets exact ["text"] modalities rather than hardcoded ["text", "image"]!
        assert_eq!(swe["input_modalities"], json!(["text"]));
        assert_eq!(swe["effective_context_window_percent"], json!(95));

        let perf = HashMap::new();
        let plaza = build_plaza_model_options(&unified_body, &perf);
        assert_eq!(plaza.capability_registry.len(), 3);
        let hw = plaza.models.iter().find(|m| m.id == "happywan-pro").unwrap();
        assert_eq!(hw.primary_capability.as_deref(), Some("video"));
        assert!(hw.media_spec.is_some());
    }

    #[test]
    fn simple_mode_roster_filters_noise_and_follows_recommended_or_family_fallback() {
        let chat_endpoints = json!(["openai", "openai-response", "anthropic", "gemini"]);
        let mut models = Vec::new();
        let mut push = |id: &str, capability: &str, endpoints: Value| {
            models.push(json!({
                "id": id,
                "capability": capability,
                "endpoints": endpoints,
                "context_window": 1_000_000,
                "quota_type": 0,
                "model_ratio": 1.0,
                "completion_ratio": 3.0
            }));
        };
        for id in [
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-sol",
            "gpt-6.1-terra",
            "gpt-6-sol",
            "gpt-6-astra",
            "gpt-6-luna",
            "gpt-5.6",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-4-8",
            "claude-haiku-4-5",
            "claude-haiku-4-5-20251001",
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-3.8-flash",
            "deepseek-v4.1-flash",
            "deepseek-v4.1-flash-1214",
            "deepseek-v4-flash",
            "glm-5.4",
            "minimax-m4",
            "kimi-k3.1-pro",
            "swe-2-1",
        ] {
            push(id, "chat", chat_endpoints.clone());
        }
        for (id, capability) in [
            ("gpt-4o-mini-tts", "tts"),
            ("whisper-1", "asr"),
            ("gpt-image-2.6-sunburst", "image"),
            ("lyria-3.5", "music"),
            ("grok-imagine-video-1.5", "video"),
        ] {
            push(
                id,
                capability,
                json!(["speech-tts", "image-generation", "openai-video"]),
            );
        }

        // Part A: Without server client_presets, deterministic fallback includes
        // latest flagship tiers + Gemini Flash + DeepSeek latest Flash, and filters noise.
        let body_no_presets = json!({ "schema_version": 2, "models": models });
        let pricing_no_presets = parse_pricing_metadata(&body_no_presets);

        let claude = simple_mode_roster_for_app(AppId::Claude, &pricing_no_presets);
        assert_eq!(
            claude,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash",
                "deepseek-v4.1-flash",
            ]
        );

        let codex = simple_mode_roster_for_app(AppId::Codex, &pricing_no_presets);
        assert_eq!(
            &codex[..4],
            ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna"]
        );
        assert!(codex.contains(&"claude-opus-5-5".to_string()));
        assert!(codex.contains(&"gemini-4-neon".to_string()));
        assert!(codex.contains(&"deepseek-v4.1-flash".to_string()));
        assert!(!codex.iter().any(|id| id.contains("tts")
            || id.contains("image")
            || id.contains("video")
            || id.contains("music")
            || id.contains("whisper")));
        assert!(!codex.iter().any(|id| id == "gpt-6.2-astra"));
        assert!(!codex.iter().any(|id| id == "claude-fable-5-2"));

        let workbuddy = simple_mode_roster_for_app(AppId::WorkBuddy, &pricing_no_presets);
        assert_eq!(
            &workbuddy[..4],
            [
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-3.8-flash"
            ]
        );
        assert!(workbuddy.contains(&"gpt-6.3-astra".to_string()));
        assert!(workbuddy.contains(&"deepseek-v4.1-flash".to_string()));

        let agy_fallback = simple_mode_roster_for_app(AppId::Antigravity, &pricing_no_presets);
        assert!(agy_fallback.contains(&"gemini-4-neon".to_string()));
        assert!(agy_fallback.contains(&"gemini-3.8-flash".to_string()));
        assert!(agy_fallback.contains(&"claude-opus-5-5".to_string()));
        assert!(!agy_fallback.iter().any(|id| id.starts_with("gpt-")));

        // Part B: With server client_presets.desktop.<app>.recommended_models,
        // Simple Mode follows server recommendations directly (filtering non-chat noise,
        // preserving family order, and folding older Codex GPT series).
        let body_with_presets = json!({
            "schema_version": 2,
            "models": models,
            "client_presets": {
                "desktop": {
                    "antigravity": {
                        "featured_models": ["gemini-4-neon"],
                        "recommended_models": [
                            "gemini-4-neon",
                            "gemini-4-hydrogen",
                            "gemini-4-carbon",
                            "gemini-3.8-flash",
                            "claude-opus-5-5",
                            "claude-sonnet-5-5",
                            "gpt-4o-mini-tts"
                        ]
                    },
                    "claude": {
                        "featured_models": ["claude-opus-5-5"],
                        "recommended_models": [
                            "claude-opus-5-5",
                            "claude-sonnet-5-5",
                            "claude-fable-5-2",
                            "gpt-6.3-astra",
                            "gemini-4-neon",
                            "gpt-6.2-sol",
                            "swe-2-1",
                            "deepseek-v4.1-flash",
                            "glm-5.4",
                            "minimax-m4",
                            "kimi-k3.1-pro",
                            "whisper-1"
                        ]
                    },
                    "codex": {
                        "recommended_models": [
                            "gpt-6.3-astra",
                            "gpt-6.2-sol",
                            "gpt-6.2-astra",
                            "claude-opus-5-5",
                            "gemini-4-neon",
                            "swe-2-1",
                            "deepseek-v4.1-flash",
                            "glm-5.4",
                            "minimax-m4",
                            "lyria-3.5"
                        ]
                    },
                    "workbuddy": {
                        "recommended_models": [
                            "gemini-4-neon",
                            "claude-opus-5-5",
                            "gpt-6.3-astra",
                            "glm-5.4",
                            "minimax-m4",
                            "deepseek-v4.1-flash",
                            "swe-2-1",
                            "grok-imagine-video-1.5"
                        ]
                    }
                }
            }
        });
        let pricing_with_presets = parse_pricing_metadata(&body_with_presets);

        assert_eq!(
            simple_mode_roster_for_app(AppId::Antigravity, &pricing_with_presets),
            vec![
                "gemini-4-neon",
                "gemini-4-hydrogen",
                "gemini-4-carbon",
                "gemini-3.8-flash",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::Claude, &pricing_with_presets),
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
                "kimi-k3.1-pro",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::Codex, &pricing_with_presets),
            vec![
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "claude-opus-5-5",
                "gemini-4-neon",
                "swe-2-1",
                "deepseek-v4.1-flash",
                "glm-5.4",
                "minimax-m4",
            ]
        );
        assert_eq!(
            simple_mode_roster_for_app(AppId::WorkBuddy, &pricing_with_presets),
            vec![
                "gemini-4-neon",
                "gpt-6.3-astra",
                "claude-opus-5-5",
                "glm-5.4",
                "minimax-m4",
                "deepseek-v4.1-flash",
                "swe-2-1",
            ]
        );
        assert!(simple_mode_roster_for_app(AppId::DshTako, &pricing_with_presets).is_empty());
    }

    #[test]
    fn codex_sort_and_custom_filters_rank_latest_gpt_first_and_preserve_enabled_order() {
        let mut ids = vec![
            "gpt-4o-mini",
            "gpt-5.6-sol",
            "gpt-6-luna",
            "gpt-6.1-terra",
            "gpt-6.2-sol",
            "gpt-6.3-astra",
            "gpt-6.4-sol",
            "gpt-7.0-astra",
        ];
        ids.sort_by_key(|id| codex_model_sort_key(id));
        assert_eq!(
            ids,
            vec![
                "gpt-7.0-astra",
                "gpt-6.4-sol",
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6-luna",
                "gpt-5.6-sol",
                "gpt-4o-mini",
            ]
        );

        let pricing = PricingCache::default();
        let upstream = json!({
            "data": [
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.2-astra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6.1-terra", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "gpt-6-luna", "supported_endpoint_types": ["openai", "openai-response", "anthropic"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["anthropic", "openai"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["gemini", "openai", "anthropic"]}
            ]
        });

        let codex_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec![
                "gpt-6.3-astra".to_string(),
                "gpt-6.2-sol".to_string(),
                "claude-opus-5-5".to_string(),
                "gemini-4-neon".to_string(),
            ],
        };
        let full_codex = build_codex_models_catalog(&upstream, &pricing, None);
        let filtered_codex = filter_codex_models_catalog(&full_codex, &codex_filter);
        let listed_codex: Vec<&str> = filtered_codex["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["visibility"].as_str() != Some("hide"))
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            listed_codex,
            vec!["gpt-6.3-astra", "gpt-6.2-sol", "claude-opus-5-5", "gemini-4-neon"]
        );
        // #84 folding stays intact: unselected older astra is kept hidden in the catalog.
        let hidden_codex: Vec<&str> = filtered_codex["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["visibility"].as_str() == Some("hide"))
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert!(hidden_codex.contains(&"gpt-6.2-astra"));

        let empty_perf = HashMap::new();
        let codex_ui = build_codex_model_options(&upstream, &pricing, &empty_perf, &codex_filter);
        let codex_visible: Vec<&str> = codex_ui
            .models
            .iter()
            .filter(|m| m.visible)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            codex_visible,
            vec!["gpt-6.3-astra", "gpt-6.2-sol", "claude-opus-5-5", "gemini-4-neon"]
        );

        let claude_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec![
                "claude-opus-5-5".to_string(),
                "gpt-6.3-astra".to_string(),
                "gemini-4-neon".to_string(),
            ],
        };
        let full_claude = build_claude_models_catalog(&upstream, &pricing);
        let filtered_claude = filter_claude_models_catalog(&full_claude, &claude_filter);
        let claude_ids: Vec<&str> = filtered_claude["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            claude_ids,
            vec!["claude-opus-5-5", "gpt-6.3-astra", "gemini-4-neon"]
        );
    }

    #[test]
    fn per_model_client_compatibility_unlocks_gemini_all_clients_and_blocks_unsupported_clients() {
        let mut unified_body = json!({
            "schema_version": 2,
            "etag": "sha256:compat-v1",
            "models": [
                {
                    "id": "gemini-4-hydrogen",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["claude", "codex", "antigravity", "workbuddy", "claude_code", "codex_cli", "pi"],
                    "context_window": 1000000,
                    "quota_type": 0,
                    "model_ratio": 1.0,
                    "completion_ratio": 3.0
                },
                {
                    "id": "deepseek-v4.1-flash",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["claude", "codex", "workbuddy", "claude_code", "codex_cli", "pi"],
                    "context_window": 1000000,
                    "quota_type": 0,
                    "model_ratio": 0.15,
                    "completion_ratio": 4.0
                },
                {
                    "id": "future-agy-only-1",
                    "capability": "chat",
                    "endpoints": ["openai", "openai-response", "anthropic", "gemini"],
                    "supported_clients": ["antigravity"],
                    "context_window": 200000,
                    "quota_type": 0,
                    "model_ratio": 1.5,
                    "completion_ratio": 4.0
                }
            ]
        });

        let pricing = parse_pricing_metadata(&unified_body);
        let perf = HashMap::new();
        let v1_synth = synthesize_v1_models_from_unified_catalog(&unified_body);
        let upstream = json!({"models": [
            {"name": "models/gemini-4-hydrogen"},
            {"name": "models/deepseek-v4.1-flash"},
            {"name": "models/future-agy-only-1"}
        ]});

        // 1. Gemini ("吉米") now appears in ALL 4 desktop clients (Claude, Codex, WorkBuddy, Antigravity).
        let claude_cat = build_claude_models_catalog(&v1_synth, &pricing);
        let claude_ids: Vec<&str> = claude_cat["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert!(claude_ids.contains(&"gemini-4-hydrogen"));
        assert!(claude_ids.contains(&"deepseek-v4.1-flash"));
        assert!(!claude_ids.contains(&"future-agy-only-1"));

        let codex_cat = build_codex_models_catalog(&v1_synth, &pricing, None);
        let codex_ids: Vec<&str> = codex_cat["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["slug"].as_str().unwrap())
            .collect();
        assert!(codex_ids.contains(&"gemini-4-hydrogen"));
        assert!(codex_ids.contains(&"deepseek-v4.1-flash"));
        assert!(!codex_ids.contains(&"future-agy-only-1"));

        let wb_opts = build_workbuddy_model_options(
            &v1_synth,
            &pricing,
            &perf,
            &ClientModelFilter {
                mode: ModelFilterMode::All,
                enabled_ids: Vec::new(),
            },
        );
        assert!(wb_opts.models.iter().any(|m| m.id == "gemini-4-hydrogen"));
        assert!(wb_opts.models.iter().any(|m| m.id == "deepseek-v4.1-flash"));
        assert!(!wb_opts.models.iter().any(|m| m.id == "future-agy-only-1"));

        // 2. Antigravity includes gemini-4-hydrogen and future-agy-only-1, and excludes deepseek-v4.1-flash.
        let agy_opts = build_antigravity_model_options(
            &upstream,
            &pricing,
            &perf,
            &ClientModelFilter::default_antigravity(),
        );
        assert!(agy_opts.models.iter().any(|m| m.id == "gemini-4-hydrogen"));
        assert!(agy_opts.models.iter().any(|m| m.id == "future-agy-only-1"));
        assert!(!agy_opts.models.iter().any(|m| m.id == "deepseek-v4.1-flash"));

        // 3. When server expands future-agy-only-1's supported_clients to all clients, it immediately unlocks everywhere!
        unified_body["models"][2]["supported_clients"] =
            json!(["claude", "codex", "antigravity", "workbuddy"]);
        let pricing2 = parse_pricing_metadata(&unified_body);
        let v1_synth2 = synthesize_v1_models_from_unified_catalog(&unified_body);
        let claude_cat2 = build_claude_models_catalog(&v1_synth2, &pricing2);
        assert!(claude_cat2["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "future-agy-only-1"));
        let codex_cat2 = build_codex_models_catalog(&v1_synth2, &pricing2, None);
        assert!(codex_cat2["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["slug"] == "future-agy-only-1"));
    }

    #[tokio::test]
    async fn unified_catalog_401_403_evicts_l1_l2_and_force_refresh_skips_etag_and_ttl_renewal() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Mutex as StdMutex;

        let mode = Arc::new(StdMutex::new("ok".to_string()));
        let seen_if_none_match = Arc::new(StdMutex::new(Vec::<Option<String>>::new()));
        let hits = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let mode_srv = Arc::clone(&mode);
        let inm_srv = Arc::clone(&seen_if_none_match);
        let hits_srv = Arc::clone(&hits);

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let mode_c = Arc::clone(&mode_srv);
                let inm_c = Arc::clone(&inm_srv);
                let hits_c = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let mode_c = Arc::clone(&mode_c);
                        let inm_c = Arc::clone(&inm_c);
                        let hits_c = Arc::clone(&hits_c);
                        async move {
                            hits_c.fetch_add(1, Ordering::SeqCst);
                            let inm = req
                                .headers()
                                .get("if-none-match")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            inm_c.lock().unwrap().push(inm);
                            let cur = mode_c.lock().unwrap().clone();
                            let resp = match cur.as_str() {
                                "ok" => {
                                    let body = json!({
                                        "schema_version": 2,
                                        "etag": "etag-v1",
                                        "models": [{
                                            "id": "gpt-6.2-sol",
                                            "capability": "chat",
                                            "quota_type": 0,
                                            "model_ratio": 1.0,
                                            "completion_ratio": 3.0
                                        }]
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .header("etag", "etag-v1")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                "500" => Response::builder()
                                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                                    .body(full_body("boom"))
                                    .unwrap(),
                                "401" => Response::builder()
                                    .status(StatusCode::UNAUTHORIZED)
                                    .body(full_body("invalid api key"))
                                    .unwrap(),
                                "403" => Response::builder()
                                    .status(StatusCode::FORBIDDEN)
                                    .body(full_body("forbidden"))
                                    .unwrap(),
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let key_a = "cr_auth_evict_a_1111";
        let key_b = "cr_auth_evict_b_2222";
        let tag_a = credential_fingerprint(key_a);
        let tag_b = credential_fingerprint(key_b);

        // Deterministic SHA-256 fingerprint matches config::catalog_credential_tag & key_profile_id.
        assert_eq!(tag_a, crate::config::key_profile_id(key_a));
        assert_eq!(tag_a, catalog_credential_tag(key_a));
        assert_eq!(tag_a.len(), 12);

        let cache = SharedCatalogCache::new();

        // 1. Prime L1 + L2 for key_a and key_b.
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_b), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_a).is_some());
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        // 2. force_refresh on 500 must NOT send If-None-Match and must NOT return stale or renew TTL.
        *mode.lock().unwrap() = "500".to_string();
        let cold_cache = SharedCatalogCache::new();
        let forced = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), true)
            .await;
        assert!(matches!(forced, UnifiedCatalogOutcome::Unavailable));
        assert_eq!(seen_if_none_match.lock().unwrap().last().cloned(), Some(None));
        assert!(
            cold_cache.unified.read().await.is_empty(),
            "failed force_refresh must not populate or renew L1 cache"
        );

        // 3. Non-forced cold read on 500 serves disk fallback WITHOUT inserting a 5-min fresh L1 entry.
        let before_hits = hits.load(Ordering::SeqCst);
        let fallback1 = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
            .await;
        assert!(matches!(fallback1, UnifiedCatalogOutcome::Hit(_)));
        assert!(cold_cache.unified.read().await.is_empty());
        let fallback2 = cold_cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), false)
            .await;
        assert!(matches!(fallback2, UnifiedCatalogOutcome::Hit(_)));
        assert_eq!(
            hits.load(Ordering::SeqCst),
            before_hits + 2,
            "disk fallback after error must not suppress subsequent upstream retries"
        );

        // 4. 401 evicts BOTH L1 and L2 for key_a, returns Unauthorized, and leaves key_b untouched.
        *mode.lock().unwrap() = "401".to_string();
        let unauth_a = cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_a), true)
            .await;
        assert!(matches!(unauth_a, UnifiedCatalogOutcome::Unauthorized(_)));
        let slot_a = format!("{base}|{tag_a}");
        let slot_b = format!("{base}|{tag_b}");
        assert!(!cache.unified.read().await.contains_key(&slot_a));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_a).is_none());
        assert!(cache.unified.read().await.contains_key(&slot_b));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        // 5. 403 evicts BOTH L1 and L2 for key_b and returns Unauthorized.
        *mode.lock().unwrap() = "403".to_string();
        let unauth_b = cache
            .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(key_b), true)
            .await;
        assert!(matches!(unauth_b, UnifiedCatalogOutcome::Unauthorized(_)));
        assert!(!cache.unified.read().await.contains_key(&slot_b));
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_none());

        server.abort();
    }

    #[tokio::test]
    async fn heartbeat_catalog_refresh_aborts_on_account_switch_or_logout_without_writing_back() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let hits = Arc::new(AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let started_srv = Arc::clone(&started);
        let release_srv = Arc::clone(&release);
        let hits_srv = Arc::clone(&hits);

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let started_c = Arc::clone(&started_srv);
                let release_c = Arc::clone(&release_srv);
                let hits_c = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |_req: Request<Incoming>| {
                        let started_c = Arc::clone(&started_c);
                        let release_c = Arc::clone(&release_c);
                        let hits_c = Arc::clone(&hits_c);
                        async move {
                            hits_c.fetch_add(1, Ordering::SeqCst);
                            started_c.notify_one();
                            release_c.notified().await;
                            let body = json!({
                                "schema_version": 2,
                                "etag": "etag-v2",
                                "models": [{
                                    "id": "gpt-6.2-sol",
                                    "capability": "chat",
                                    "quota_type": 0,
                                    "model_ratio": 1.0,
                                    "completion_ratio": 3.0
                                }]
                            });
                            let resp = Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/json")
                                .header("etag", "etag-v2")
                                .body(full_body(serde_json::to_vec(&body).unwrap()))
                                .unwrap();
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let mut st = read_switch_state(&paths);
        st.base_url = base.clone();
        crate::config::save_switch_state(&paths, &st).unwrap();

        let key_a = "cr_hb_race_a_1111";
        let key_b = "cr_hb_race_b_2222";
        let tag_a = credential_fingerprint(key_a);
        let slot_a = format!("{base}|{tag_a}");

        crate::config::save_switch_auth(&paths, Some(key_a), None, Some("manual_key")).unwrap();

        // Pre-flight mismatch: calling with inactive key_b aborts immediately without hitting server.
        let cache = Arc::new(SharedCatalogCache::new());
        assert!(
            !notify_heartbeat_catalog_etag_with_cache(&cache, &paths, &base, key_b, "etag-v2")
                .await
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // Mid-flight race: key_a starts fetching, then user switches to key_b before response arrives.
        let cache_bg = Arc::clone(&cache);
        let paths_bg = paths.clone();
        let base_bg = base.clone();
        let bg = tokio::spawn(async move {
            notify_heartbeat_catalog_etag_with_cache(&cache_bg, &paths_bg, &base_bg, key_a, "etag-v2")
                .await
        });

        started.notified().await;
        crate::config::save_switch_auth(&paths, Some(key_b), None, Some("manual_key")).unwrap();
        release.notify_one();

        let updated = bg.await.unwrap();
        assert!(!updated, "stale heartbeat must abort when active key switched mid-flight");
        assert!(
            !cache.unified.read().await.contains_key(&slot_a),
            "aborted heartbeat must not write stale key_a into memory cache"
        );
        assert!(
            read_persisted_catalog_bucket(&paths, &base, &tag_a).is_none(),
            "aborted heartbeat must not persist stale key_a to disk"
        );

        // Happy path: when active key stays key_b throughout, heartbeat writes key_b bucket.
        let cache_bg2 = Arc::clone(&cache);
        let paths_bg2 = paths.clone();
        let base_bg2 = base.clone();
        let bg2 = tokio::spawn(async move {
            notify_heartbeat_catalog_etag_with_cache(&cache_bg2, &paths_bg2, &base_bg2, key_b, "etag-v2")
                .await
        });
        started.notified().await;
        release.notify_one();
        assert!(bg2.await.unwrap());
        let tag_b = credential_fingerprint(key_b);
        assert!(read_persisted_catalog_bucket(&paths, &base, &tag_b).is_some());

        server.abort();
    }

    #[tokio::test]
    async fn antigravity_models_list_uses_dedicated_agy_api_key_for_catalog_pricing_and_presets() {
        use std::sync::Mutex as StdMutex;

        let seen_catalog_auths = Arc::new(StdMutex::new(Vec::<Option<String>>::new()));
        let seen_srv = Arc::clone(&seen_catalog_auths);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let seen_c = Arc::clone(&seen_srv);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let seen_c = Arc::clone(&seen_c);
                        async move {
                            let path = req.uri().path().to_string();
                            let auth = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            let resp = match path.as_str() {
                                "/v1beta/models" => {
                                    let body = json!({
                                        "models": [
                                            {"name": "models/gemini-main-only", "displayName": "gemini-main-only"},
                                            {"name": "models/gemini-agy-special", "displayName": "gemini-agy-special"}
                                        ]
                                    });
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                "/api/catalog/me" => {
                                    seen_c.lock().unwrap().push(auth.clone());
                                    let body = if auth.as_deref() == Some("Bearer cr_dedicated_agy_key_9999") {
                                        json!({
                                            "schema_version": 2,
                                            "etag": "etag-agy",
                                            "models": [
                                                {
                                                    "id": "gemini-agy-special",
                                                    "capability": "chat",
                                                    "supported_clients": ["antigravity"],
                                                    "reasoning_levels": ["low", "high"],
                                                    "quota_type": 0,
                                                    "model_ratio": 1.0,
                                                    "completion_ratio": 2.0
                                                }
                                            ],
                                            "client_presets": {
                                                "desktop": {
                                                    "antigravity": {
                                                        "featured_models": ["gemini-agy-special"]
                                                    }
                                                }
                                            }
                                        })
                                    } else {
                                        json!({
                                            "schema_version": 2,
                                            "etag": "etag-main",
                                            "models": [
                                                {
                                                    "id": "gemini-main-only",
                                                    "capability": "chat",
                                                    "supported_clients": ["antigravity"],
                                                    "quota_type": 0,
                                                    "model_ratio": 1.0,
                                                    "completion_ratio": 2.0
                                                }
                                            ],
                                            "client_presets": {
                                                "desktop": {
                                                    "antigravity": {
                                                        "featured_models": ["gemini-main-only"]
                                                    }
                                                }
                                            }
                                        })
                                    };
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "application/json")
                                        .body(full_body(serde_json::to_vec(&body).unwrap()))
                                        .unwrap()
                                }
                                _ => Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(full_body("not found"))
                                    .unwrap(),
                            };
                            Ok::<_, Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let base = format!("http://{addr}");
        let main_key = "cr_main_key_for_agy_test_1111";
        let agy_key = "cr_dedicated_agy_key_9999";
        crate::config::save_switch_auth(&paths, Some(main_key), None, Some("manual_key")).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = base.clone();
        st.ui_mode = UiMode::Simple;
        st.agy_api_key = Some(agy_key.to_string());
        crate::config::save_switch_state(&paths, &st).unwrap();

        let state = Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: build_metadata_client(true).unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });

        let resp = handle_models_list(state, "/v1beta/models", &hyper::HeaderMap::new()).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body_bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body_bytes).unwrap();
        let names: Vec<&str> = body["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["name"].as_str())
            .collect();

        assert!(
            names.iter().any(|n| n.contains("gemini-agy-special")),
            "expected dedicated agy preset model in response: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n.contains("gemini-main-only")),
            "main account preset must not leak into dedicated agy_api_key listing: {names:?}"
        );
        let auths = seen_catalog_auths.lock().unwrap().clone();
        assert_eq!(auths, vec![Some(format!("Bearer {agy_key}"))]);

        // Verify prune_for_paths evicts both in-memory L1 and on-disk L2 buckets for removed/logged-out keys,
        // while keeping anon and active/agy keys.
        let cache = SharedCatalogCache::new();
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(main_key), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        assert!(matches!(
            cache
                .get_or_fetch_unified_catalog(Some(&paths), &base, true, Some(agy_key), false)
                .await,
            UnifiedCatalogOutcome::Hit(_)
        ));
        let main_tag = credential_fingerprint(main_key);
        let agy_tag = credential_fingerprint(agy_key);
        let main_slot = format!("{base}|{main_tag}");
        let agy_slot = format!("{base}|{agy_tag}");
        assert!(cache.unified.read().await.contains_key(&main_slot));
        assert!(cache.unified.read().await.contains_key(&agy_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &main_tag).is_some());

        crate::config::deactivate_current_auth(&paths, true).unwrap();
        cache.prune_for_paths(&paths, &[main_key]).await;
        assert!(!cache.unified.read().await.contains_key(&main_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &main_tag).is_none());
        assert!(cache.unified.read().await.contains_key(&agy_slot));
        assert!(read_persisted_catalog_bucket(&paths, &base, &agy_tag).is_some());

        server.abort();
    }

    #[test]
    fn load_claude_model_context_windows_includes_server_authoritative_native_claude_models() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        // 1. Server-authoritative claude-catalog.json: native claude-* with 100K <= ctx < 1M
        //    are included, while >= 1M, < 100K, and non-server-authoritative native models are skipped.
        let catalog = json!({
            "data": [
                {
                    "id": "claude-opus-5-5",
                    "max_input_tokens": 400_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-sonnet-5",
                    "max_input_tokens": 400_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-sonnet-5-5",
                    "max_input_tokens": 1_000_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-tiny-1",
                    "max_input_tokens": 80_000,
                    "context_window_source": "server"
                },
                {
                    "id": "claude-haiku-4-5",
                    "max_input_tokens": 200_000
                }
            ]
        });
        fs::write(
            claude_catalog_cache_path(&paths),
            serde_json::to_vec(&catalog).unwrap(),
        )
        .unwrap();

        // Persisted server catalog also carries a stale 400K for claude-sonnet-5-5 (which must NOT
        // override claude-catalog.json's authoritative 1M) plus a server-authoritative claude-fable-5-2.
        let base_url = read_switch_state(&paths).normalized_base_url();
        write_persisted_catalog_bucket(
            &paths,
            &base_url,
            "anon",
            Some("e-native".to_string()),
            json!({
                "data": [
                    {
                        "model_name": "claude-sonnet-5-5",
                        "context_window": 400_000,
                        "primary_capability": "chat"
                    },
                    {
                        "model_name": "claude-fable-5-2",
                        "context_window": 400_000,
                        "primary_capability": "chat"
                    },
                    {
                        "model_name": "claude-offline-guess",
                        "tags": "Reasoning",
                        "primary_capability": "chat"
                    }
                ]
            }),
        )
        .unwrap();

        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        let map: HashMap<String, u64> = windows.iter().cloned().collect();

        assert!(windows.len() <= CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(map.get("claude-opus-5-5"), Some(&400_000));
        assert_eq!(map.get("claude-sonnet-5"), Some(&400_000));
        assert_eq!(map.get("claude-fable-5-2"), Some(&400_000));
        assert!(
            !map.contains_key("claude-sonnet-5-5"),
            "claude-catalog.json server-authoritative 1M must override stale persisted 400K"
        );
        assert!(
            !map.contains_key("claude-tiny-1"),
            "ctx < 100K must be excluded"
        );
        assert!(
            !map.contains_key("claude-haiku-4-5"),
            "non-server-authoritative native claude-* cache entries must be skipped"
        );
        assert!(
            !map.contains_key("claude-offline-guess"),
            "native claude-* without server context window must be skipped"
        );
    }

    #[test]
    fn claude_candidates_keep_existing_keys_beyond_cap_and_prioritize_overrides() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(paths.switch_dir()).unwrap();

        let mut persisted_data = Vec::new();
        for idx in 0..70 {
            persisted_data.push(json!({
                "model_name": format!("aaa-custom-model-{idx:02}"),
                "context_window": 300_000,
                "primary_capability": "chat"
            }));
        }
        persisted_data.push(json!({
            "model_name": "claude-opus-5-5",
            "context_window": 400_000,
            "primary_capability": "chat"
        }));
        persisted_data.push(json!({
            "model_name": "claude-sonnet-5",
            "context_window": 400_000,
            "primary_capability": "chat"
        }));

        let base_url = read_switch_state(&paths).normalized_base_url();
        write_persisted_catalog_bucket(
            &paths,
            &base_url,
            "anon",
            Some("e-cap".to_string()),
            json!({ "data": persisted_data }),
        )
        .unwrap();

        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        assert!(windows.len() > CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(windows[0], ("claude-opus-5-5".to_string(), 400_000));
        assert_eq!(windows[1], ("claude-sonnet-5".to_string(), 400_000));

        let mut state = read_switch_state(&paths);
        let selected = "aaa-custom-model-69";
        state.model_overrides.insert(selected.into(), 128_000);
        crate::config::save_switch_state(&paths, &state).unwrap();
        let windows = load_claude_model_context_windows(&paths, &ClientModelFilter::default_claude());
        assert!(windows.len() > CLAUDE_MODEL_SETTINGS_KEY_CAP);
        assert_eq!(windows[0], (encode_claude_wire_model_id(selected), 128_000));
    }

    #[test]
    fn user_max_context_window_clamps_safely_and_handles_legacy_server_fallback() {
        // Auto (None) preserves server recommended default untouched.
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), None),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), None),
            200_000
        );

        // New server exposing max_context_window: min(user_pref, physical_max, safety_cap).
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), Some(600_000)),
            600_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, Some(1_000_000), Some(1_000_000)),
            1_000_000
        );
        assert_eq!(
            apply_user_max_context_window("gpt-6.2-sol", 400_000, Some(1_050_000), Some(1_000_000)),
            1_000_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), Some(600_000)),
            200_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-haiku-4-5", 200_000, Some(200_000), Some(128_000)),
            128_000
        );

        // Verified Gemini 4 models (neon / hydrogen) allow up to 650K; unverified Gemini 4 stays at 400K.
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 400_000, Some(1_048_576), Some(1_000_000)),
            650_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 600_000, Some(600_000), None),
            600_000
        );
        assert_eq!(
            apply_user_max_context_window("models/gemini-4-hydrogen", 400_000, Some(400_000), Some(600_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("models/gemini-4-hydrogen", 600_000, Some(650_000), Some(1_000_000)),
            650_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-carbon", 400_000, Some(1_048_576), Some(1_000_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("gemini-4-neon", 400_000, Some(400_000), Some(200_000)),
            200_000
        );

        // Legacy server omitting max_context_window falls back safely to base context_window.
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, None, Some(1_000_000)),
            400_000
        );
        assert_eq!(
            apply_user_max_context_window("claude-opus-5-5", 400_000, None, Some(200_000)),
            200_000
        );
    }

    #[test]
    fn codex_and_claude_catalog_builders_respect_max_context_window_and_legacy_fallback() {
        let catalog_v2 = json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "claude-haiku-4-5",
                    "capability": "chat",
                    "context_window": 200_000,
                    "effective_context_window": 200_000,
                    "max_context_window": 200_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gpt-6.2-sol",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_050_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "gemini-4-neon",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 400_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                },
                {
                    "id": "legacy-model-400k",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });
        let pricing = parse_pricing_metadata(&catalog_v2);
        let upstream = synthesize_v1_models_from_unified_catalog(&catalog_v2);

        assert_eq!(pricing.prices["claude-opus-5-5"].max_context_window, Some(1_000_000));
        assert_eq!(pricing.prices["gpt-6.2-sol"].max_context_window, Some(1_050_000));
        assert_eq!(pricing.prices["gemini-4-neon"].max_context_window, Some(400_000));
        assert_eq!(pricing.prices["legacy-model-400k"].max_context_window, None);

        // Codex catalog with 600K user preference
        let codex_600k = build_codex_models_catalog_with_user_pref(&upstream, &pricing, None, Some(600_000));
        let by_slug: HashMap<&str, u64> = codex_600k["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["slug"].as_str()?, m["context_window"].as_u64()?)))
            .collect();
        assert_eq!(by_slug.get("claude-opus-5-5"), Some(&600_000));
        assert_eq!(by_slug.get("gpt-6.2-sol"), Some(&600_000));
        assert_eq!(by_slug.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(by_slug.get("gemini-4-neon"), Some(&400_000));
        assert_eq!(by_slug.get("legacy-model-400k"), Some(&400_000));

        // Claude catalog with 1M user preference
        let claude_1m = build_claude_models_catalog_with_user_pref(&upstream, &pricing, Some(1_000_000));
        let claude_by_id: HashMap<&str, u64> = claude_1m["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| Some((m["id"].as_str()?, m["max_input_tokens"].as_u64()?)))
            .collect();
        assert_eq!(claude_by_id.get("claude-opus-5-5"), Some(&1_000_000));
        assert_eq!(claude_by_id.get("gpt-6.2-sol"), Some(&1_000_000));
        assert_eq!(claude_by_id.get("claude-haiku-4-5"), Some(&200_000));
        assert_eq!(claude_by_id.get("gemini-4-neon"), Some(&400_000));
        assert_eq!(claude_by_id.get("legacy-model-400k"), Some(&400_000));
    }

    #[tokio::test]
    async fn async_catalog_refreshes_reject_stale_commits_after_mode_switch_or_settings_change() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::sync::oneshot;

        async fn spawn_gated_catalog_server(
            body: Value,
        ) -> (
            String,
            oneshot::Receiver<()>,
            oneshot::Sender<()>,
            tokio::task::JoinHandle<()>,
        ) {
            let (entered_tx, entered_rx) = oneshot::channel::<()>();
            let (release_tx, release_rx) = oneshot::channel::<()>();
            let payload = serde_json::to_vec(&body).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = tokio::spawn(async move {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut req_buf = [0u8; 4096];
                let _ = stream.read(&mut req_buf).await;
                let _ = entered_tx.send(());
                let _ = release_rx.await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.write_all(&payload).await;
                let _ = stream.shutdown().await;
            });
            (format!("http://{addr}"), entered_rx, release_tx, handle)
        }

        let catalog_body = json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "claude-opus-5-5",
                    "capability": "chat",
                    "context_window": 400_000,
                    "effective_context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "endpoints": ["openai", "openai-response", "anthropic"]
                }
            ]
        });

        // 1. Mid-await switch to Official on Claude, WorkBuddy, and Codex must reject stale async refresh.
        for app_id in [AppId::Claude, AppId::WorkBuddy, AppId::Codex] {
            let tmp = tempfile::TempDir::new().unwrap();
            let paths = AppPaths::for_test(tmp.path());
            let (base_url, entered_rx, release_tx, server_handle) =
                spawn_gated_catalog_server(catalog_body.clone()).await;
            let key = format!("test-race-mode-{}", app_id.as_str());
            crate::config::save_switch_auth(&paths, Some(&key), None, None).unwrap();
            let mut st = read_switch_state(&paths);
            st.base_url = base_url;
            st.ui_mode = UiMode::Developer;
            st.model_filters.for_app_mut(app_id).mode = ModelFilterMode::All;
            crate::config::save_switch_state(&paths, &st).unwrap();
            crate::select_mode(&paths, app_id, AppMode::Tako).unwrap();

            let paths_task = paths.clone();
            let task = tokio::spawn(async move {
                match app_id {
                    AppId::Claude => refresh_claude_catalog_cache(&paths_task).await,
                    AppId::WorkBuddy => refresh_workbuddy_catalog_cache(&paths_task).await,
                    AppId::Codex => refresh_codex_managed_catalog(&paths_task).await.map(|_| ()),
                    _ => unreachable!(),
                }
            });

            entered_rx.await.unwrap();
            crate::select_mode(&paths, app_id, AppMode::Official).unwrap();
            let _ = release_tx.send(());

            let res = task.await.unwrap();
            assert!(res.is_err(), "stale refresh for {app_id:?} should be rejected");
            assert_eq!(
                get_adapter(app_id).read_mode(&paths),
                AppMode::Official,
                "{app_id:?} must stay in Official mode after stale refresh finishes"
            );
            server_handle.abort();
        }

        // 2. Mid-await settings update to 128K must not be overwritten by a slower 600K refresh.
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let (base_url, entered_rx, release_tx, server_handle) =
            spawn_gated_catalog_server(catalog_body.clone()).await;
        crate::config::save_switch_auth(&paths, Some("test-race-settings"), None, None).unwrap();
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.clone();
        st.ui_mode = UiMode::Developer;
        st.max_context_window = Some(600_000);
        st.model_filters.claude.mode = ModelFilterMode::All;
        st.model_filters.codex.mode = ModelFilterMode::All;
        st.model_filters.workbuddy.mode = ModelFilterMode::All;
        crate::config::save_switch_state(&paths, &st).unwrap();
        let cred_tag = catalog_cred_tag_for_main_key(&paths).unwrap();
        crate::config::write_persisted_catalog_bucket(&paths, &base_url, &cred_tag, None, catalog_body)
            .unwrap();
        crate::select_mode(&paths, AppId::Claude, AppMode::Tako).unwrap();

        let paths_task = paths.clone();
        let slow_refresh = tokio::spawn(async move { refresh_claude_catalog_cache(&paths_task).await });
        entered_rx.await.unwrap();

        let patch_128k: crate::SettingsPatch =
            serde_json::from_str(r#"{"maxContextWindow":128000}"#).unwrap();
        crate::apply_settings_patch_for_paths(&paths, patch_128k).unwrap();
        let _ = release_tx.send(());

        assert!(slow_refresh.await.unwrap().is_err());
        let claude_json: Value = serde_json::from_slice(
            &fs::read(paths.home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude_json["modelSettings"]["claude-opus-5-5"]["autoCompactWindow"].as_u64(),
            Some(128_000)
        );
        server_handle.abort();
    }

    #[test]
    fn claude_catalog_haiku_fallback_and_subagent_wire_synthesis() {
        let pricing = PricingCache::default();
        // Upstream only offers claude-haiku-4-5 (no claude-haiku-5-5): Recommended mode and
        // ensure_haiku_tier=true must still include claude-haiku-4-5 as the Haiku default.
        let upstream = json!({
            "data": [
                {"id": "claude-opus-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-sonnet-5-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "claude-haiku-4-5", "owned_by": "claude", "supported_endpoint_types": ["anthropic"]},
                {"id": "deepseek-v4.1-flash", "owned_by": "deepseek", "supported_endpoint_types": ["anthropic"]}
            ]
        });
        let full = build_claude_models_catalog(&upstream, &pricing);
        let rec = filter_claude_models_catalog(&full, &ClientModelFilter::default_claude());
        let rec_ids: Vec<&str> = rec["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert!(rec_ids.contains(&"claude-haiku-4-5"));

        // Even when a server preset omits Haiku (Custom enabled_ids without Haiku),
        // ensure_haiku_tier=true rescues claude-haiku-4-5, while explicit Developer Custom
        // (ensure_haiku_tier=false) respects the user's choice.
        let no_haiku_filter = ClientModelFilter {
            mode: ModelFilterMode::Custom,
            enabled_ids: vec!["claude-opus-5-5".to_string()],
        };
        let rescued = filter_claude_models_catalog_with_options(&full, &no_haiku_filter, &[], true);
        assert!(rescued["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"].as_str() == Some("claude-haiku-4-5")));
        let explicit_custom =
            filter_claude_models_catalog_with_options(&full, &no_haiku_filter, &[], false);
        assert!(!explicit_custom["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"].as_str() == Some("claude-haiku-4-5")));

        // Offline/uncached non-Claude subagent model (`minimax-m4`) is synthesized into
        // `inferenceModels` with a reversible `claude-tako-<safe-base16>` wire ID, and a
        // conflicting cross-tier native override (`ANTHROPIC_DEFAULT_HAIKU_MODEL=claude-opus-5-5`)
        // never steals the `opus` tier.
        let mut tier_models = std::collections::BTreeMap::new();
        tier_models.insert("haiku".to_string(), "claude-opus-5-5".to_string());
        let local_subagent = crate::adapters::claude::ClaudeLocalSubagentConfig {
            subagent_model: Some("minimax-m4".to_string()),
            workflow_subagent_model: None,
            subagent_model_force: None,
            tier_models,
        };
        let inf = build_claude_inference_models_with_options(
            &full,
            &no_haiku_filter,
            &local_subagent,
            true,
        );
        let arr = inf.as_array().unwrap();
        let mm_wire = encode_claude_wire_model_id("minimax-m4");
        let mm = arr
            .iter()
            .find(|m| m["name"].as_str() == Some(mm_wire.as_str()))
            .expect("uncached non-Claude subagent model must be synthesized into inferenceModels");
        assert_eq!(mm["behavesAs"].as_str(), Some("claude-sonnet-5-5"));
        let opus = arr
            .iter()
            .find(|m| m["name"].as_str() == Some("claude-opus-5-5"))
            .unwrap();
        assert_eq!(
            opus["anthropicFamilyTier"].as_str(),
            Some("opus"),
            "cross-tier override must never steal opus tier from claude-opus-5-5"
        );
    }

    #[test]
    fn expand_models_catalog_with_context_aligns_gemini4_and_user_preferences() {
        let pricing = parse_pricing_metadata(&json!({
            "schema_version": 2,
            "models": [
                {
                    "id": "gemini-4-neon",
                    "capability": "chat",
                    "vendor_name": "Google",
                    "context_window": 600_000,
                    "max_context_window": 650_000,
                    "reasoning_levels": ["low", "medium", "high", "xhigh"],
                    "supported_clients": ["antigravity"]
                },
                {
                    "id": "gemini-4-carbon",
                    "capability": "chat",
                    "vendor_name": "Google",
                    "context_window": 400_000,
                    "max_context_window": 1_000_000,
                    "reasoning_levels": ["low", "medium", "high"],
                    "supported_clients": ["antigravity"]
                }
            ]
        }));
        let upstream = json!({
            "models": [
                {
                    "name": "models/gemini-4-neon",
                    "displayName": "Gemini 4 Neon",
                    "inputTokenLimit": 32_768
                },
                {
                    "name": "models/gemini-4-carbon",
                    "displayName": "Gemini 4 Carbon"
                }
            ]
        });

        // Default (no user override): server catalog wins over stale/short or missing upstream limit.
        let (expanded, _) = expand_models_catalog_with_context(upstream.clone(), &pricing, None, |_| None);
        let models = expanded["models"].as_array().unwrap();
        for name in ["models/gemini-4-neon-high", "models/gemini-4-neon-xhigh"] {
            let entry = models
                .iter()
                .find(|m| m["name"].as_str() == Some(name))
                .unwrap();
            assert_eq!(entry["inputTokenLimit"].as_u64(), Some(600_000));
        }
        let carbon_high = models
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-carbon-high"))
            .unwrap();
        assert_eq!(carbon_high["inputTokenLimit"].as_u64(), Some(400_000));

        // Explicit user override lowers gemini-4-neon to 200K.
        let (lowered, _) = expand_models_catalog_with_context(
            upstream.clone(),
            &pricing,
            None,
            |id| (id == "gemini-4-neon").then_some(200_000),
        );
        let neon_lowered = lowered["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(neon_lowered["inputTokenLimit"].as_u64(), Some(200_000));

        // Explicit 1M preference clamps verified gemini-4-neon at 650K and unverified gemini-4-carbon at 400K.
        let (raised, _) = expand_models_catalog_with_context(
            upstream,
            &pricing,
            None,
            |_| Some(1_000_000),
        );
        let raised_models = raised["models"].as_array().unwrap();
        assert_eq!(
            raised_models
                .iter()
                .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
                .unwrap()["inputTokenLimit"]
                .as_u64(),
            Some(650_000)
        );
        assert_eq!(
            raised_models
                .iter()
                .find(|m| m["name"].as_str() == Some("models/gemini-4-carbon-high"))
                .unwrap()["inputTokenLimit"]
                .as_u64(),
            Some(400_000)
        );
    }

    #[tokio::test]
    async fn handle_model_info_rewrites_synthetic_effort_and_aligns_input_token_limit() {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(dir.path());
        let seen_paths = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
        let seen_clone = Arc::clone(&seen_paths);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let seen = Arc::clone(&seen_clone);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let seen = Arc::clone(&seen);
                        async move {
                            let uri = req.uri().to_string();
                            let path = req.uri().path().to_string();
                            seen.lock().await.push(uri);
                            let (status, body) = match path.as_str() {
                                "/api/catalog/me" | "/api/catalog" => (
                                    StatusCode::OK,
                                    json!({
                                        "schema_version": 2,
                                        "models": [{
                                            "id": "gemini-4-neon",
                                            "capability": "chat",
                                            "vendor_name": "Google",
                                            "context_window": 600_000,
                                            "max_context_window": 650_000,
                                            "reasoning_levels": ["low", "medium", "high", "xhigh"],
                                            "supported_clients": ["antigravity"]
                                        }]
                                    })
                                    .to_string(),
                                ),
                                "/v1beta/models" => (
                                    StatusCode::OK,
                                    json!({
                                        "models": [{
                                            "name": "models/gemini-4-neon",
                                            "displayName": "Gemini 4 Neon",
                                            "inputTokenLimit": 400_000
                                        }]
                                    })
                                    .to_string(),
                                ),
                                "/v1beta/models/gemini-4-neon" => (
                                    StatusCode::OK,
                                    json!({
                                        "name": "models/gemini-4-neon",
                                        "displayName": "Gemini 4 Neon",
                                        "inputTokenLimit": 400_000,
                                        "supportedEffortLevels": ["low", "medium", "high", "xhigh"]
                                    })
                                    .to_string(),
                                ),
                                _ => (
                                    StatusCode::NOT_FOUND,
                                    json!({"error": {"code": 404, "status": "NOT_FOUND"}}).to_string(),
                                ),
                            };
                            Ok::<_, Infallible>(
                                Response::builder()
                                    .status(status)
                                    .header("content-type", "application/json")
                                    .body(full_body(body))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });

        let base_url = format!("http://{addr}");
        let mut st = read_switch_state(&paths);
        st.base_url = base_url.clone();
        st.agy_api_key = Some("sk-test-agy".to_string());
        crate::config::save_switch_state(&paths, &st).unwrap();

        let state = Arc::new(ProxyState {
            paths: paths.clone(),
            direct_client: Client::builder().no_proxy().build().unwrap(),
            system_proxy_client_cache: RwLock::new(HashMap::new()),
            synthetic_routes: RwLock::default(),
            codex_model_messages: RwLock::new(None),
            shutdown_token: String::new(),
            shutdown_notify: Arc::new(Notify::new()),
        });
        let headers = hyper::HeaderMap::new();

        // Synthetic effort retrieve rewrites to base model on upstream and aligns inputTokenLimit to 600K.
        let resp = handle_model_info(Arc::clone(&state), "gemini-4-neon-high", None, &headers).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let payload: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["name"].as_str(), Some("models/gemini-4-neon-high"));
        assert_eq!(payload["inputTokenLimit"].as_u64(), Some(600_000));
        assert_eq!(payload["thinking"].as_bool(), Some(true));
        assert!(payload.get("supportedEffortLevels").is_none());

        // User context preference (e.g. 256K) is also respected on both list and retrieve.
        st.model_overrides.insert("gemini-4-neon".to_string(), 256_000);
        crate::config::save_switch_state(&paths, &st).unwrap();
        let resp_pref =
            handle_model_info(Arc::clone(&state), "gemini-4-neon-xhigh", None, &headers).await;
        assert_eq!(resp_pref.status(), StatusCode::OK);
        let payload_pref: Value =
            serde_json::from_slice(&resp_pref.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(payload_pref["name"].as_str(), Some("models/gemini-4-neon-xhigh"));
        assert_eq!(payload_pref["inputTokenLimit"].as_u64(), Some(256_000));

        let list_resp = handle_models_list(Arc::clone(&state), "/v1beta/models?pageSize=1000", &headers).await;
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_payload: Value =
            serde_json::from_slice(&list_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let list_high = list_payload["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"].as_str() == Some("models/gemini-4-neon-high"))
            .unwrap();
        assert_eq!(list_high["inputTokenLimit"].as_u64(), Some(256_000));

        server_handle.abort();
    }

    #[test]
    fn gpt_6_3_astra_codex_catalog_exposes_persistent_mode_and_clock_tool() {
        let upstream_models = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.3-astra-2026-12-12", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-5.4", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let mut pricing = PricingCache::default();
        pricing.reasoning_levels.insert(
            "gpt-6.3-astra".to_string(),
            vec!["low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        );

        let donor_mm = json!({
            "instructions_template": "foreign gpt-6 template must not hijack rows",
            "multi_agent": {"role": {"root": "v2 root must not leak"}},
            "persistent_instructions": "cached official persistent instructions",
            "persistent_turn_budget": {
                "instructions": "cached budget instructions",
                "deadline_template": "The task deadline is {{ deadline }}.",
                "budget_seconds": 86400,
                "refresh_interval_seconds": 43200
            }
        });
        let catalog = build_codex_models_catalog(&upstream_models, &pricing, Some(&donor_mm));
        let rows = catalog["models"].as_array().unwrap();

        let astra = rows.iter().find(|r| r["slug"] == "gpt-6.3-astra").unwrap();
        let efforts: Vec<&str> = astra["supported_reasoning_levels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["effort"].as_str())
            .collect();
        assert_eq!(
            efforts,
            vec!["low", "medium", "high", "xhigh", "max", "ultra", "persistent"]
        );
        assert_eq!(astra["supports_reasoning_effort_updates"], json!(true));
        let tools: Vec<&str> = astra["experimental_supported_tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(tools.contains(&"clock"));
        assert!(tools.contains(&"send_message_to_user_async"));
        assert!(!tools.contains(&"multi_agent_v2_in_code_mode"));
        // Proxied Astra rows must omit `instructions_template` and `multi_agent` so
        // `apply_official_base_instructions` stays authoritative and v2 prompts never leak.
        assert!(astra["model_messages"].get("instructions_template").is_none());
        assert!(astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            astra["model_messages"]["persistent_instructions"],
            json!("cached official persistent instructions")
        );
        assert_eq!(
            astra["model_messages"]["persistent_turn_budget"]["budget_seconds"],
            json!(86400)
        );

        // Non-GPT models and non-Astra GPT models must NEVER inherit `model_messages`
        // even when a donor is passed.
        for non_astra_slug in ["claude-opus-5-5", "swe-2", "gemini-4-neon", "gpt-6.2-sol", "gpt-5.4"] {
            let row = rows
                .iter()
                .find(|r| r["slug"] == non_astra_slug)
                .unwrap_or_else(|| panic!("missing {non_astra_slug}"));
            assert!(
                row.get("model_messages").is_none(),
                "{non_astra_slug} must not receive model_messages"
            );
            assert_eq!(row["experimental_supported_tools"], json!([]));
            assert!(row.get("supports_reasoning_effort_updates").is_none());
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }

        // Fresh install without cached models_cache.json still emits verbatim official
        // Persistent messages (including ## Misc / update_up_next) for Astra only.
        let fresh = build_codex_models_catalog(&upstream_models, &pricing, None);
        let fresh_snap = fresh["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["slug"] == "gpt-6.3-astra-2026-12-12")
            .unwrap();
        let fallback_pi = fresh_snap["model_messages"]["persistent_instructions"]
            .as_str()
            .unwrap();
        assert!(fallback_pi.contains("## Misc"));
        assert!(fallback_pi.contains("update_up_next"));
        assert!(fresh_snap["model_messages"].get("instructions_template").is_none());
        assert_eq!(
            fresh_snap["model_messages"]["persistent_turn_budget"]["refresh_interval_seconds"],
            json!(43200)
        );

        // Antigravity ALLOWED_EFFORTS remains unchanged so 32-slot expansion is unaffected.
        assert!(!ALLOWED_EFFORTS.contains(&"persistent"));
        assert!(!ALLOWED_EFFORTS.contains(&"ultra"));
    }

    #[test]
    fn write_codex_catalog_protects_non_gpt_and_non_astra_prompts_and_ignores_tako_artifacts() {
        use crate::adapters::codex::CodexAdapter;
        use crate::config::SwitchState;
        use tempfile::TempDir;

        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.codex_dir).unwrap();

        let models_cache = json!({
            "models": [
                {
                    "slug": "tako-gpt-6.3-astra",
                    "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS,
                    "model_messages": {
                        "instructions_template": "POISONED_TAKO_TEMPLATE",
                        "persistent_instructions": "POISONED_TAKO_PERSISTENT"
                    }
                },
                {
                    "slug": "gpt-6.3-astra",
                    "base_instructions": DEFAULT_CODEX_BASE_INSTRUCTIONS,
                    "model_messages": {
                        "instructions_template": "POISONED_TEMPLATE_ROW",
                        "persistent_instructions": "POISONED_TEMPLATE_PERSISTENT"
                    }
                },
                {
                    "slug": "gpt-6.2-sol",
                    "base_instructions": "OFFICIAL_GPT_6_2_BASE",
                    "model_messages": {
                        "instructions_template": "OFFICIAL_GPT_6_2_TEMPLATE"
                    }
                },
                {
                    "slug": "gpt-6.3-astra",
                    "base_instructions": "OFFICIAL_GPT_6_3_BASE",
                    "model_messages": {
                        "instructions_template": "OFFICIAL_GPT_6_3_TEMPLATE",
                        "multi_agent": {"role": {"root": "OFFICIAL_V2_ROOT"}},
                        "persistent_instructions": "OFFICIAL_GPT_6_3_PERSISTENT",
                        "persistent_turn_budget": {
                            "instructions": "OFFICIAL_GPT_6_3_BUDGET",
                            "deadline_template": "The task deadline is {{ deadline }}.",
                            "budget_seconds": 86400,
                            "refresh_interval_seconds": 43200
                        }
                    }
                }
            ]
        });
        fs::write(
            paths.codex_dir.join("models_cache.json"),
            serde_json::to_vec_pretty(&models_cache).unwrap(),
        )
        .unwrap();

        let upstream_models = json!({
            "data": [
                {"id": "gpt-6.3-astra", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-6.2-sol", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gpt-5.4", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "claude-opus-5-5", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "swe-2", "supported_endpoint_types": ["openai", "openai-response"]},
                {"id": "gemini-4-neon", "supported_endpoint_types": ["openai", "openai-response"]}
            ]
        });
        let pricing = PricingCache::default();
        let mut state = SwitchState::default_for(&paths);
        state.ui_mode = crate::config::UiMode::Developer;
        state.model_filters.codex = ClientModelFilter {
            mode: ModelFilterMode::All,
            enabled_ids: Vec::new(),
        };

        // Managed mode (AppMode::Tako)
        write_codex_catalog(&paths, AppMode::Tako, &state, &upstream_models, &pricing, None).unwrap();
        let managed: Value = serde_json::from_slice(
            &fs::read(CodexAdapter::managed_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let managed_rows = managed["models"].as_array().unwrap();

        for non_gpt in ["claude-opus-5-5", "swe-2", "gemini-4-neon"] {
            let row = managed_rows.iter().find(|r| r["slug"] == non_gpt).unwrap();
            assert!(row.get("model_messages").is_none(), "Managed {non_gpt} must not have model_messages");
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }
        let managed_sol = managed_rows.iter().find(|r| r["slug"] == "gpt-6.2-sol").unwrap();
        assert!(managed_sol.get("model_messages").is_none(), "Managed gpt-6.2-sol must not have model_messages");
        assert_eq!(managed_sol["base_instructions"], json!("OFFICIAL_GPT_6_2_BASE"));

        let managed_54 = managed_rows.iter().find(|r| r["slug"] == "gpt-5.4").unwrap();
        assert!(managed_54.get("model_messages").is_none(), "Managed gpt-5.4 must not have model_messages");

        let managed_astra = managed_rows.iter().find(|r| r["slug"] == "gpt-6.3-astra").unwrap();
        assert_eq!(managed_astra["base_instructions"], json!("OFFICIAL_GPT_6_3_BASE"));
        assert!(managed_astra["model_messages"].get("instructions_template").is_none());
        assert!(managed_astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            managed_astra["model_messages"]["persistent_instructions"],
            json!("OFFICIAL_GPT_6_3_PERSISTENT")
        );
        assert_eq!(
            managed_astra["model_messages"]["persistent_turn_budget"]["instructions"],
            json!("OFFICIAL_GPT_6_3_BUDGET")
        );

        // Fusion mode (AppMode::Fusion)
        write_codex_catalog(&paths, AppMode::Fusion, &state, &upstream_models, &pricing, Some(&models_cache)).unwrap();
        let fusion: Value = serde_json::from_slice(
            &fs::read(CodexAdapter::fusion_catalog_path(&paths)).unwrap(),
        )
        .unwrap();
        let fusion_rows = fusion["models"].as_array().unwrap();

        for non_gpt in ["tako-claude-opus-5-5", "tako-swe-2", "tako-gemini-4-neon"] {
            let row = fusion_rows.iter().find(|r| r["slug"] == non_gpt).unwrap();
            assert!(row.get("model_messages").is_none(), "Fusion {non_gpt} must not have model_messages");
            assert_eq!(row["base_instructions"], json!(DEFAULT_CODEX_BASE_INSTRUCTIONS));
        }
        let fusion_sol = fusion_rows.iter().find(|r| r["slug"] == "tako-gpt-6.2-sol").unwrap();
        assert!(fusion_sol.get("model_messages").is_none());
        assert_eq!(fusion_sol["base_instructions"], json!("OFFICIAL_GPT_6_2_BASE"));

        let fusion_astra = fusion_rows.iter().find(|r| r["slug"] == "tako-gpt-6.3-astra").unwrap();
        assert_eq!(fusion_astra["base_instructions"], json!("OFFICIAL_GPT_6_3_BASE"));
        assert!(fusion_astra["model_messages"].get("instructions_template").is_none());
        assert!(fusion_astra["model_messages"].get("multi_agent").is_none());
        assert_eq!(
            fusion_astra["model_messages"]["persistent_instructions"],
            json!("OFFICIAL_GPT_6_3_PERSISTENT")
        );
    }

    #[test]
    fn strip_tako_model_prefix_preserves_astra_persistent_and_clock_without_injecting_effort() {
        let headers = hyper::HeaderMap::new();

        // 1. OpenAI Public Responses Persistent shape: must keep experimental.persistent + clock and NOT add effort.
        let public_persistent = br#"{"model":"tako-gpt-6.3-astra","reasoning":{"experimental":{"persistent":{"deadline":"24h"}},"summary":"detailed"},"tools":[{"type":"clock"}],"input":[{"type":"message","role":"user","content":"work"}]}"#;
        let rewritten = strip_tako_model_prefix_for_request(&headers, public_persistent)
            .expect("tako- prefix must be stripped");
        let parsed: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed["model"], json!("gpt-6.3-astra"));
        assert_eq!(
            parsed["reasoning"]["experimental"]["persistent"]["deadline"],
            json!("24h")
        );
        assert!(parsed["reasoning"].get("effort").is_none());
        assert_eq!(parsed["tools"][0]["type"], json!("clock"));

        // 2. Codex wire Persistent shape: effort="disabled" + configuration_update + namespace clock preserved verbatim.
        let codex_persistent = br#"{"model":"tako-gpt-6.3-astra","reasoning":{"effort":"disabled"},"input":[{"type":"configuration_update","reasoning":{"effort":"disabled"}}],"tools":[{"type":"namespace","name":"clock","tools":[{"type":"function","name":"sleep"}]}]}"#;
        let rewritten_codex = strip_tako_model_prefix_for_request(&headers, codex_persistent)
            .expect("tako- prefix must be stripped");
        let parsed_codex: Value = serde_json::from_slice(&rewritten_codex).unwrap();
        assert_eq!(parsed_codex["model"], json!("gpt-6.3-astra"));
        assert_eq!(parsed_codex["reasoning"]["effort"], json!("disabled"));
        assert_eq!(
            parsed_codex["input"][0]["reasoning"]["effort"],
            json!("disabled")
        );
        assert_eq!(parsed_codex["tools"][0]["name"], json!("clock"));
    }

