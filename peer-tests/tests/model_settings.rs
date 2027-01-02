//! Settings of each model: read and changed on an icell, only read on a plain llama.cpp server.

use axum::http::StatusCode;
use http_body_util::BodyExt;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tower::ServiceExt;
use wiremock::matchers::{body_json, body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

mod common;

const CONFIG: &str = "/mtrxai/v1/models/config";

async fn state_with(servers: &[(&str, &str)]) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let config = ClientConfig {
        setup_complete: true,
        llm_servers: servers
            .iter()
            .map(|(kind, url)| LlmServerEntry {
                id: kind.to_string(),
                kind: kind.to_string(),
                url: url.to_string(),
                label: None,
                attached: true,
                order: 0,
                source: "test".into(),
                api_type: None,
                models: Vec::new(),
                advertise_to_cluster: true,
            })
            .collect(),
        ..Default::default()
    };
    let state = ProxyState::new(
        Arc::new(Mutex::new(common::test_app_state(proxy_cmd_tx))),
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
    state.llm_registry.inner.sync_from_config(&config).await.unwrap();
    state
}

async fn call(state: &ProxyState, verb: &str, uri: &str, body: Option<Value>) -> (StatusCode, String) {
    let req = axum::http::Request::builder()
        .method(verb)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let resp = peer::api::router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn icell_settings_are_read_and_changed_with_its_admin_token() {
    let cell = MockServer::start().await;
    let state = state_with(&[("inference-cell", &cell.uri())]).await;
    state.tx_store.put_server_admin_token("inference-cell", "secret", None, None).await.unwrap();
    Mock::given(method("GET"))
        .and(path(CONFIG))
        .and(header("authorization", "Bearer secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "models_max": 1, "models": [] })))
        .mount(&cell)
        .await;
    let change = json!({ "model": "qwen.gguf", "flags": "-c 8192 -ncmoe 20" });
    Mock::given(method("PUT"))
        .and(path(CONFIG))
        .and(body_json(&change))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "models": [{ "model": "qwen.gguf" }] })))
        .mount(&cell)
        .await;
    Mock::given(method("PUT"))
        .and(path(CONFIG))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "“slots” cannot be set" })))
        .with_priority(9)
        .mount(&cell)
        .await;

    let uri = "/api/client/llm/servers/inference-cell/models-config";
    let (status, body) = call(&state, "GET", uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((&body["models_max"], &body["editable"]), (&json!(1), &json!(true)));

    let (status, body) = call(&state, "PUT", uri, Some(change)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("qwen.gguf"));
    let (status, body) = call(&state, "PUT", uri, Some(json!({ "model": "*", "flags": "--slots" }))).await;
    assert_eq!((status, body.as_str()), (StatusCode::BAD_REQUEST, "“slots” cannot be set"));
    let (status, _) = call(&state, "GET", "/api/client/llm/servers/nope/models-config", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn old_icell_is_named_and_never_runs_a_model_without_the_chosen_settings() {
    let cell = MockServer::start().await;
    let state = state_with(&[("inference-cell", &cell.uri())]).await;
    let (status, body) = call(&state, "GET", "/api/client/llm/servers/inference-cell/models-config", None).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert!(body.contains("too old"), "{body}");

    let run = json!({ "model": "qwen", "hf_repo": "org/qwen", "quant": "Q4_K_M", "server_id": "inference-cell", "flags": "-c 8192" });
    let (status, body) = call(&state, "POST", "/api/client/models/run-local", Some(run.clone())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_for_run(&state, "failed").await;
    let pulls = |requests: Vec<wiremock::Request>| requests.iter().filter(|r| r.url.path().ends_with("/pull")).count();
    assert_eq!(pulls(cell.received_requests().await.unwrap()), 0);

    // A cell that has settings gets the flags together with the download.
    Mock::given(method("GET"))
        .and(path(CONFIG))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&cell)
        .await;
    Mock::given(method("POST"))
        .and(path("/mtrxai/v1/models/pull"))
        .and(body_partial_json(json!({ "repo": "org/qwen", "flags": "-c 8192" })))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "job_id": "j" })))
        .expect(1)
        .mount(&cell)
        .await;
    Mock::given(method("GET"))
        .and(path("/mtrxai/v1/models/pull/j"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "j", "status": "ok", "repo": "org/qwen", "started_at": 1 })))
        .mount(&cell)
        .await;
    let (status, body) = call(&state, "POST", "/api/client/models/run-local", Some(run)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_for_run(&state, "ready").await;
}

async fn wait_for_run(state: &ProxyState, wanted: &str) {
    for _ in 0..100 {
        if state.shared_state.lock().await.local_model_runs.iter().any(|r| r.status == wanted) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no run became {wanted}: {:?}", state.shared_state.lock().await.local_model_runs.iter().map(|r| (r.status.clone(), r.message.clone())).collect::<Vec<_>>());
}

#[tokio::test]
async fn llamacpp_settings_are_only_shown() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
            { "id": "qwen", "context_length": 8192, "status": { "value": "loaded", "preset": "[qwen]\nn-cpu-moe = 20\n" } }
        ]})))
        .mount(&server)
        .await;
    let state = state_with(&[("llamacpp", &server.uri()), ("vllm", &server.uri())]).await;
    let uri = "/api/client/llm/servers/llamacpp/models-config";
    let (status, body) = call(&state, "GET", uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({ "editable": false, "models": [
            { "model": "qwen", "status": "loaded", "context": 8192, "settings": { "n-cpu-moe": "20" } }
        ]})
    );
    assert_eq!(call(&state, "PUT", uri, Some(json!({}))).await.0, StatusCode::BAD_REQUEST);
    let (status, _) = call(&state, "GET", "/api/client/llm/servers/vllm/models-config", None).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}
