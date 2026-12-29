//! Contract tests for every supported LLM server kind.
//!
//! Each upstream is a wiremock server that answers with the response shapes the real server
//! produces (vLLM, llama.cpp, LM Studio, LocalAI, TGI, TensorRT-LLM, SGLang, hosted OpenAI,
//! inference-cell and Ollama). They exercise health checks, model listing, `/v1/chat/completions`
//! passthrough and the Ollama `/api/chat` → OpenAI translation used by Open WebUI.

use http_body_util::BodyExt;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_backend::{LlmBackend, LlmBackendKind};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tower::ServiceExt;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

mod common;

/// Kinds that talk the OpenAI-compatible protocol, with a realistic `/v1/models` entry each.
fn openai_compat_kinds() -> Vec<(&'static str, Value)> {
    vec![
        (
            "vllm",
            json!({ "id": "test-model", "object": "model", "owned_by": "vllm", "max_model_len": 8192 }),
        ),
        (
            "llamacpp",
            json!({ "id": "test-model", "object": "model", "owned_by": "llamacpp", "meta": { "n_ctx": 4096 } }),
        ),
        (
            "lmstudio",
            json!({ "id": "test-model", "object": "model", "owned_by": "organization_owner" }),
        ),
        ("localai", json!({ "id": "test-model", "object": "model" })),
        (
            "tgi",
            json!({ "id": "test-model", "object": "model", "created": 0, "owned_by": "test-model" }),
        ),
        (
            "tensorrt",
            json!({ "id": "test-model", "object": "model", "owned_by": "tensorrt_llm" }),
        ),
        (
            "sglang",
            json!({ "id": "test-model", "object": "model", "owned_by": "sglang", "max_model_len": 32768 }),
        ),
        (
            "openai",
            json!({ "id": "test-model", "object": "model", "owned_by": "system" }),
        ),
        (
            "inference-cell",
            json!({ "id": "test-model", "object": "model", "owned_by": "llamacpp" }),
        ),
    ]
}

fn entry(kind: &str, url: &str) -> LlmServerEntry {
    LlmServerEntry {
        id: format!("{kind}-1"),
        kind: kind.to_string(),
        url: url.to_string(),
        label: None,
        attached: true,
        order: 0,
        source: "test".to_string(),
        api_type: None,
        models: Vec::new(),
        advertise_to_cluster: true,
    }
}

async fn mount_models(server: &MockServer, model: Value) {
    let mut body = json!({ "object": "list", "data": [model] });
    if body["data"][0]["owned_by"] == "llamacpp" {
        // llama.cpp also returns an Ollama-style `models` array in `/v1/models`.
        body["models"] = json!([{ "name": "test-model", "model": "test-model" }]);
    }
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn proxy_for(entry: LlmServerEntry) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(common::test_app_state(proxy_cmd_tx)));
    let config = ClientConfig {
        setup_complete: true,
        llm_servers: vec![entry],
        ..Default::default()
    };
    let state = ProxyState::new(
        shared_state,
        Arc::new(RwLock::new(config.clone())),
        "127.0.0.1:8080".to_string(),
        11345,
        "127.0.0.1".to_string(),
        runtime_event_tx,
        room_notify_tx,
        swarm_notify_tx,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &config,
    );
    state
        .llm_registry
        .inner
        .sync_from_config(&config)
        .await
        .unwrap();
    let catalog = state
        .llm_registry
        .inner
        .rebuild_catalog(peer::ollama_client::gpu_probe_mode())
        .await
        .unwrap();
    {
        let mut app = state.shared_state.lock().await;
        app.local_models = catalog.model_names.clone();
        app.local_models_full = catalog.models.clone();
    }
    state
}

async fn post_json(
    state: ProxyState,
    uri: &str,
    body: Value,
) -> (axum::http::StatusCode, String, Vec<u8>) {
    let response = proxy_router(state)
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let ct = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, ct, bytes)
}

fn chat_completion(content: &str) -> Value {
    json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": content }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8 }
    })
}

fn sse(chunks: &[Value]) -> String {
    let mut out = String::new();
    for c in chunks {
        out.push_str(&format!("data: {c}\n\n"));
    }
    out.push_str("data: [DONE]\n\n");
    out
}

#[tokio::test]
async fn every_openai_compat_kind_health_checks_and_lists_models() {
    for (kind, model) in openai_compat_kinds() {
        let server = MockServer::start().await;
        mount_models(&server, model).await;

        let backend = LlmBackend::from_server_entry(
            &entry(kind, &server.uri()),
            None,
            reqwest::Client::new(),
        )
        .unwrap();
        assert!(
            !backend.supports_ollama_native(),
            "{kind} must use the OpenAI protocol"
        );
        backend
            .health_check()
            .await
            .unwrap_or_else(|e| panic!("{kind} health check failed: {e}"));
        let mut cache = Default::default();
        let snapshot = backend
            .list_models(&mut cache, peer::ollama_client::GpuProbeMode::Off)
            .await
            .unwrap();
        assert_eq!(
            snapshot.model_names,
            vec!["test-model".to_string()],
            "{kind}"
        );
    }
}

#[tokio::test]
async fn base_url_with_v1_suffix_is_accepted() {
    // Users often paste the OpenAI-style base URL (LM Studio shows `http://localhost:1234/v1`).
    for kind in ["lmstudio", "openai", "vllm"] {
        let server = MockServer::start().await;
        mount_models(&server, json!({ "id": "test-model" })).await;
        let url = format!("{}/v1/", server.uri());
        let backend =
            LlmBackend::from_server_entry(&entry(kind, &url), None, reqwest::Client::new())
                .unwrap();
        assert_eq!(backend.base_url(), server.uri(), "{kind}");
        backend.health_check().await.unwrap();
    }
}

#[tokio::test]
async fn localai_kind_is_case_insensitive() {
    let backend = LlmBackend::from_server_entry(
        &entry("LocalAI", "http://127.0.0.1:8080"),
        None,
        reqwest::Client::new(),
    )
    .unwrap();
    assert_eq!(backend.kind(), LlmBackendKind::LocalAi);
    assert_eq!(backend.kind_str(), "localai");
}

#[tokio::test]
async fn sglang_is_a_first_class_kind() {
    assert_eq!(
        peer::llm_backend::parse_kind("sglang"),
        LlmBackendKind::OpenAiCompat
    );
    assert_eq!(
        peer::llm_backend::normalize_backend_label("SGLang"),
        "sglang"
    );
}

#[tokio::test]
async fn unauthorized_model_list_is_an_error_not_an_empty_catalog() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": { "message": "Incorrect API key provided", "type": "invalid_request_error" }
        })))
        .mount(&server)
        .await;
    let backend = LlmBackend::from_server_entry(
        &entry("openai", &server.uri()),
        Some("sk-wrong".to_string()),
        reqwest::Client::new(),
    )
    .unwrap();
    let mut cache = Default::default();
    let err = backend
        .list_models(&mut cache, peer::ollama_client::GpuProbeMode::Off)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401"), "{err}");
}

#[tokio::test]
async fn api_key_is_sent_to_openai_compat_servers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", "Bearer sk-test"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "data": [{ "id": "test-model" }] })),
        )
        .expect(1..)
        .mount(&server)
        .await;
    let backend = LlmBackend::from_server_entry(
        &entry("vllm", &server.uri()),
        Some("sk-test".to_string()),
        reqwest::Client::new(),
    )
    .unwrap();
    backend.health_check().await.unwrap();
}

#[tokio::test]
async fn every_openai_compat_kind_serves_v1_chat_completions() {
    for (kind, model) in openai_compat_kinds() {
        let server = MockServer::start().await;
        mount_models(&server, model).await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(json!({ "model": "test-model" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(chat_completion(kind)))
            .expect(1)
            .mount(&server)
            .await;

        let state = proxy_for(entry(kind, &server.uri())).await;
        let (status, _, body) = post_json(
            state,
            "/v1/chat/completions",
            json!({ "model": "test-model", "messages": [{ "role": "user", "content": "hi" }], "stream": false }),
        )
        .await;
        assert_eq!(
            status,
            axum::http::StatusCode::OK,
            "{kind}: {}",
            String::from_utf8_lossy(&body)
        );
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["choices"][0]["message"]["content"], kind);
    }
}

#[tokio::test]
async fn cell_model_listed_by_path_and_by_name_is_shown_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
            { "id": "/models/gemma.gguf", "_status": { "loaded": true } },
            { "id": "gemma.gguf", "_status": { "loaded": true } },
            { "id": "other.gguf", "_status": { "loaded": false } },
        ] })))
        .mount(&server)
        .await;
    let state = proxy_for(entry("inference-cell", &server.uri())).await;
    let app = state.shared_state.lock().await;
    assert_eq!(app.local_models, ["gemma.gguf", "other.gguf"]);
    assert_eq!(app.local_models_full[0]["_status"]["loaded"], true);
}

/// A cell flags models that have a projector (Gemma 4 and others). The chat list must keep the
/// flag: the UI shows it and the camera's automatic choice only takes flagged models.
#[tokio::test]
async fn cell_vision_models_are_picked_for_the_camera() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
            { "id": "a-text-only.gguf", "_status": { "loaded": true } },
            { "id": "gemma-4-E4B-it-Q4_K_M.gguf", "_status": { "loaded": false }, "vision": true },
        ] })))
        .mount(&server)
        .await;
    let state = proxy_for(entry("inference-cell", &server.uri())).await;
    let models = peer::api::chat_model_entries(&state).await;
    assert_eq!(models[0].vision, None, "a cell without the flag says nothing about images");
    assert_eq!(models[1].vision, Some(true));
    let values: Vec<Value> = models.iter().map(|m| serde_json::to_value(m).unwrap()).collect();
    let picked = peer::agent_harness::vision::pick_model(&values, None, None, true);
    assert_eq!(picked.as_deref(), Some("gemma-4-E4B-it-Q4_K_M.gguf"));
}

/// llama.cpp's router names models without `.gguf`, while a cell lists the file names. Agents
/// send the listed name to `/v1/chat/completions`.
#[tokio::test]
async fn cell_models_listed_by_file_name_are_served() {
    for (kind, served) in [
        ("inference-cell", "test-model"),
        ("llamacpp", "test-model"),
        ("lmstudio", "test-model.gguf"),
    ] {
        let server = MockServer::start().await;
        mount_models(
            &server,
            json!({ "id": "test-model.gguf", "object": "model" }),
        )
        .await;
        for upstream in ["/v1/chat/completions", "/v1/embeddings"] {
            Mock::given(method("POST"))
                .and(path(upstream))
                .and(body_partial_json(json!({ "model": served })))
                .respond_with(ResponseTemplate::new(200).set_body_json(chat_completion(kind)))
                .expect(1)
                .mount(&server)
                .await;
        }

        let state = proxy_for(entry(kind, &server.uri())).await;
        for (uri, body) in [
            (
                "/v1/chat/completions",
                json!({ "model": "test-model.gguf", "messages": [{ "role": "user", "content": "hi" }], "stream": false }),
            ),
            (
                "/v1/embeddings",
                json!({ "model": "test-model.gguf", "input": "hi" }),
            ),
        ] {
            let (status, _, bytes) = post_json(state.clone(), uri, body).await;
            assert_eq!(
                status,
                axum::http::StatusCode::OK,
                "{kind} {uri}: {}",
                String::from_utf8_lossy(&bytes)
            );
        }
    }
}

#[tokio::test]
async fn every_openai_compat_kind_serves_ollama_api_chat() {
    for (kind, model) in openai_compat_kinds() {
        let server = MockServer::start().await;
        mount_models(&server, model).await;
        // Ollama options must arrive as OpenAI fields, and Ollama-only fields must be stripped.
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(json!({
                "model": "test-model",
                "max_tokens": 64,
                "temperature": 0.1,
                "stream": false,
            })))
            .and(|req: &Request| {
                let body: Value = serde_json::from_slice(&req.body).unwrap_or_default();
                body.get("options").is_none() && body.get("keep_alive").is_none()
            })
            .respond_with(ResponseTemplate::new(200).set_body_json(chat_completion("ciao")))
            .expect(1)
            .mount(&server)
            .await;

        let state = proxy_for(entry(kind, &server.uri())).await;
        let (status, _, body) = post_json(
            state,
            "/api/chat",
            json!({
                "model": "test-model",
                "messages": [{ "role": "user", "content": "hi" }],
                "stream": false,
                "keep_alive": "5m",
                "options": { "num_predict": 64, "temperature": 0.1 }
            }),
        )
        .await;
        assert_eq!(
            status,
            axum::http::StatusCode::OK,
            "{kind}: {}",
            String::from_utf8_lossy(&body)
        );
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["message"]["content"], "ciao", "{kind}");
        assert_eq!(parsed["done"], true);
        assert_eq!(parsed["eval_count"], 3);
    }
}

#[tokio::test]
async fn ollama_api_chat_streams_by_default_and_translates_sse() {
    let server = MockServer::start().await;
    mount_models(&server, json!({ "id": "test-model", "owned_by": "vllm" })).await;
    let body = sse(&[
        json!({ "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "Hel" } }] }),
        json!({ "choices": [{ "index": 0, "delta": { "content": "lo" }, "finish_reason": "stop" }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 4, "completion_tokens": 2, "total_tokens": 6 } }),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(
            json!({ "stream": true, "stream_options": { "include_usage": true } }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;

    let state = proxy_for(entry("vllm", &server.uri())).await;
    // No `stream` field: Ollama semantics say this is a streaming request.
    let (status, ct, bytes) = post_json(
        state,
        "/api/chat",
        json!({ "model": "test-model", "messages": [{ "role": "user", "content": "hi" }] }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(ct.contains("ndjson"), "{ct}");
    let lines: Vec<Value> = String::from_utf8(bytes)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let text: String = lines
        .iter()
        .filter_map(|l| l["message"]["content"].as_str())
        .collect();
    assert_eq!(text, "Hello");
    let last = lines.last().unwrap();
    assert_eq!(last["done"], true);
    assert_eq!(last["prompt_eval_count"], 4);
    assert_eq!(last["eval_count"], 2);
}

#[tokio::test]
async fn ollama_api_chat_returns_tool_calls_from_openai_stream() {
    let server = MockServer::start().await;
    mount_models(
        &server,
        json!({ "id": "test-model", "owned_by": "llamacpp" }),
    )
    .await;
    let body = sse(&[
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
            { "index": 0, "id": "c1", "type": "function", "function": { "name": "get_weather", "arguments": "" } }
        ] } }] }),
        json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
            { "index": 0, "function": { "arguments": "{\"city\":\"Rome\"}" } }
        ] }, "finish_reason": "tool_calls" }] }),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(&server)
        .await;

    let state = proxy_for(entry("llamacpp", &server.uri())).await;
    let (status, _, bytes) = post_json(
        state,
        "/api/chat",
        json!({
            "model": "test-model",
            "stream": true,
            "messages": [{ "role": "user", "content": "weather in Rome?" }],
            "tools": [{ "type": "function", "function": { "name": "get_weather", "parameters": { "type": "object" } } }]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let text = String::from_utf8(bytes).unwrap();
    let call = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|l| l["message"]["tool_calls"].is_array())
        .expect("tool call chunk");
    let func = &call["message"]["tool_calls"][0]["function"];
    assert_eq!(func["name"], "get_weather");
    assert_eq!(func["arguments"]["city"], "Rome");
}

#[tokio::test]
async fn legacy_ollama_embeddings_are_translated_for_openai_servers() {
    let server = MockServer::start().await;
    mount_models(&server, json!({ "id": "test-model", "owned_by": "vllm" })).await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .and(body_partial_json(
            json!({ "model": "test-model", "input": "hello" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [{ "object": "embedding", "index": 0, "embedding": [0.25, -0.5] }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let state = proxy_for(entry("vllm", &server.uri())).await;
    let (status, _, bytes) = post_json(
        state,
        "/api/embeddings",
        json!({ "model": "test-model", "prompt": "hello" }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed, json!({ "embedding": [0.25, -0.5] }));
}

#[tokio::test]
async fn ollama_native_chat_is_passed_through() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "details": {}, "model_info": {} })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/ps"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "models": [] })))
        .mount(&server)
        .await;
    let model = common::ollama_tags_response()["models"][0]["name"]
        .as_str()
        .unwrap()
        .to_string();
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(json!({ "model": model })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": model,
            "message": { "role": "assistant", "content": "native" },
            "done": true
        })))
        .expect(1)
        .mount(&server)
        .await;

    let state = proxy_for(entry("ollama", &server.uri())).await;
    let (status, _, bytes) = post_json(
        state,
        "/api/chat",
        json!({ "model": model, "messages": [{ "role": "user", "content": "hi" }], "stream": false }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["message"]["content"], "native");
}

#[tokio::test]
async fn inference_cell_probe_picks_ollama_or_llamacpp() {
    let ollama_cell = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/mtrxai/v1/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "engine": "ollama", "inference_api": "ollama", "admin_api": "mtrxai/v1", "version": "0.4.0"
        })))
        .mount(&ollama_cell)
        .await;
    let backend = LlmBackend::from_server_entry_probed(
        &entry("inference-cell", &ollama_cell.uri()),
        None,
        reqwest::Client::new(),
    )
    .await
    .unwrap();
    assert!(backend.supports_ollama_native());

    // No admin endpoint; a llama.cpp cell answering `/v1/models` must stay OpenAI-compatible.
    let llama_cell = MockServer::start().await;
    mount_models(
        &llama_cell,
        json!({ "id": "test-model", "owned_by": "llamacpp" }),
    )
    .await;
    let backend = LlmBackend::from_server_entry_probed(
        &entry("inference-cell", &llama_cell.uri()),
        None,
        reqwest::Client::new(),
    )
    .await
    .unwrap();
    assert!(!backend.supports_ollama_native());
}
