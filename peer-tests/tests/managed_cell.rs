//! Starting an inference cell from the dashboard, with a script in place of the container runtime.
//! Unix only.
#![cfg(unix)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::test_app_state;
use http_body_util::BodyExt;
use peer::client_config::ClientConfig;
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use tower::ServiceExt;

/// Logs its arguments and says that every container stops right after it starts.
const FAKE_PODMAN: &str = r#"#!/bin/sh
echo "$@" >> "$(dirname "$0")/calls"
case "$1" in
  info) echo 5.0.0 ;;
  container) echo exited ;;
  logs) echo "CELL_ADMIN_TOKEN is required" >&2 ;;
esac
"#;

fn proxy_state() -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(test_app_state(proxy_cmd_tx)));
    let client_config = ClientConfig {
        setup_complete: true,
        peer_id: Some("desk-peer".to_string()),
        ..Default::default()
    };
    let config = Arc::new(RwLock::new(client_config.clone()));
    ProxyState::new(
        shared_state,
        config,
        "127.0.0.1:8080".to_string(),
        11434,
        "127.0.0.1".to_string(),
        runtime_event_tx,
        room_notify_tx,
        swarm_notify_tx,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &client_config,
    )
}

async fn call(state: &ProxyState, method: &str, path: &str, body: Value) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let app = peer::api::router(state.clone())
        .merge(peer::agent_harness::api::router(state.clone()))
        .merge(proxy_router(state.clone()));
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

async fn get(state: &ProxyState, path: &str) -> Value {
    serde_json::from_str(&call(state, "GET", path, Value::Null).await.1).unwrap()
}

#[tokio::test]
async fn custom_runtime_is_the_default_and_a_cell_that_stops_is_cleaned_up() {
    let data = std::env::temp_dir().join(format!("mtrxai-cell-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    let podman = data.join("podman");
    std::fs::write(&podman, FAKE_PODMAN).unwrap();
    std::fs::set_permissions(&podman, std::fs::Permissions::from_mode(0o755)).unwrap();
    let state = proxy_state();

    let (status, body) =
        call(&state, "PUT", "/api/client/agent/config", json!({"container_engine": "auto", "docker_bin": podman})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = get(&state, "/api/client/containers").await;
    assert_eq!(found["default"], "custom");
    assert_eq!(found["runtimes"][0]["id"], "custom");
    assert_eq!(found["runtimes"][0]["version"], "5.0.0");

    let (status, body) = call(&state, "POST", "/api/client/llm/cell", json!({"runtime": "lxc"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = call(&state, "POST", "/api/client/llm/cell", json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let mut cell = Value::Null;
    for _ in 0..100 {
        cell = get(&state, "/api/client/llm/cell").await;
        if cell["job"]["running"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let error = cell["job"]["error"].as_str().unwrap_or_default();
    assert!(error.contains("CELL_ADMIN_TOKEN is required"), "the log explains the failure: {cell}");

    // Nothing is left behind: no server, no container, no file with the tokens.
    assert!(cell["cell"].is_null());
    assert!(state.client_config.read().await.llm_servers.is_empty());
    let calls = std::fs::read_to_string(data.join("calls")).unwrap();
    let run = calls.lines().find(|l| l.starts_with("run ")).expect("container started");
    assert!(run.contains("-p 127.0.0.1:") && !run.contains("TOKEN"), "{run}");
    assert!(calls.lines().any(|l| l.starts_with("rm -f mtrxai-icell-")), "{calls}");
    let left: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(!left.iter().any(|f| f.to_string_lossy().ends_with(".env")), "{left:?}");
    let _ = std::fs::remove_dir_all(&data);
}
