//! Stopping an agent ends the command it runs, with everything that command started, and leaves
//! alone what earlier commands left running. On this computer, and in containers where Docker is there.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn proxy_state(server_uri: &str, port: u16) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(test_app_state(proxy_cmd_tx)));
    let client_config = ClientConfig {
        setup_complete: true,
        peer_id: Some("desk-peer".to_string()),
        llm_servers: vec![LlmServerEntry {
            id: "test-ollama".to_string(),
            kind: "ollama".to_string(),
            url: server_uri.to_string(),
            label: None,
            attached: true,
            order: 0,
            source: "test".to_string(),
            api_type: None,
            models: Vec::new(),
            advertise_to_cluster: true,
        }],
        ..Default::default()
    };
    let config = Arc::new(RwLock::new(client_config.clone()));
    ProxyState::new(
        shared_state,
        config,
        "127.0.0.1:8080".to_string(),
        port,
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

/// Runs the user's message as a command, then answers.
fn model(req: &Request) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&req.body).unwrap();
    let last = body["messages"].as_array().unwrap().last().unwrap();
    let message = if last["role"] == "user" {
        let args = json!({"command": last["content"]}).to_string();
        json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "bash", "arguments": args}}]})
    } else {
        json!({"role": "assistant", "content": "done"})
    };
    ResponseTemplate::new(200).set_body_json(json!({
        "id": "x", "object": "chat.completion", "model": "m",
        "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
    }))
}

fn has_docker() -> bool {
    std::process::Command::new("docker").args(["version", "--format", "{{.Server.Version}}"]).output().is_ok_and(|o| o.status.success())
}

/// Whether something still writes to `file`.
async fn grows(file: &Path) -> bool {
    let size = || std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let before = size();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    size() > before
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..600 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_an_agent_ends_its_command() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-stop-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    std::fs::write(data.join("agent_harness.json"), json!({"default_model": "m", "default_approval": "auto"}).to_string()).unwrap();

    let server = MockServer::start().await;
    let tags = json!({"models": [{"name": "m", "modified_at": "2024-01-01T00:00:00Z"}]});
    Mock::given(method("GET")).and(path("/api/tags")).respond_with(ResponseTemplate::new(200).set_body_json(tags)).mount(&server).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(model).mount(&server).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state(&server.uri(), port);
    {
        let cfg = state.client_config.read().await.clone();
        state.llm_registry.inner.sync_from_config(&cfg).await.unwrap();
        let catalog = state.llm_registry.inner.rebuild_catalog(peer::ollama_client::gpu_probe_mode()).await.unwrap();
        let mut app = state.shared_state.lock().await;
        app.local_models = catalog.model_names.clone();
        app.local_models_full = catalog.models.clone();
    }
    let routes = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state));
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}/api/client/agent/sessions");

    let mut places = vec![("host", json!({"execution": "host", "unprotected": true}))];
    if peer::agent_harness::runtime::protection().is_ok() {
        places.push(("protected host", json!({"execution": "host"})));
    } else {
        eprintln!("skipping the protected host: not supported here");
    }
    if has_docker() {
        // GNU and BusyBox tools.
        for image in ["debian:13-slim", "busybox:1.36"] {
            places.push((image, json!({"execution": "container", "image": image})));
        }
    } else {
        eprintln!("skipping containers: docker not available");
    }
    for (i, (place, mut body)) in places.into_iter().enumerate() {
        let folder = tmp.join(format!("app{i}"));
        std::fs::create_dir_all(&folder).unwrap();
        body["mounts"] = json!([folder]);
        stop_in(place, &base, body, &folder).await;
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn stop_in(place: &str, base: &str, body: Value, folder: &Path) {
    let http = reqwest::Client::new();
    let post = |path: String, body: Value| {
        let req = http.post(format!("{base}{path}")).json(&body);
        async move {
            let r = req.send().await.unwrap();
            let (status, v) = (r.status(), r.json::<Value>().await.unwrap());
            assert!(status.is_success(), "{v}");
            v
        }
    };
    let id = post(String::new(), body).await["session"]["id"].as_str().unwrap().to_string();
    let events = || async { http.get(format!("{base}/{id}/events")).send().await.unwrap().json::<Value>().await.unwrap() };

    // Left running on purpose by a command that ended.
    let server = "(while :; do echo x >> server; sleep 0.1; done) > /dev/null 2>&1 &";
    post(format!("/{id}/messages"), json!({"text": server})).await;
    let mut ended = false;
    for _ in 0..600 {
        let v = events().await;
        ended = v["events"].as_array().unwrap().iter().any(|e| e["type"] == "assistant_message" && e["text"] == "done");
        if ended && v["status"] == "idle" {
            break;
        }
        assert_ne!(v["status"], "error", "{place}: {v:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ended, "{place}: the first command did not end");

    // A child, one that ignores the polite signal, and the command itself.
    let work = "(while :; do echo x >> child; sleep 0.1; done) & \
                sh -c 'trap \"\" TERM; while :; do echo x >> stubborn; sleep 0.1; done' & \
                while :; do echo x >> work; sleep 0.1; done";
    post(format!("/{id}/messages"), json!({"text": work})).await;
    until("the command starts", || ["child", "stubborn", "work"].iter().all(|f| folder.join(f).exists())).await;
    post(format!("/{id}/cancel"), json!({})).await;
    assert_eq!(events().await["status"], "idle");

    tokio::time::sleep(Duration::from_secs(4)).await;
    for f in ["work", "child", "stubborn"] {
        assert!(!grows(&folder.join(f)).await, "{place}: '{f}' still runs after the stop");
    }
    assert!(grows(&folder.join("server")).await, "{place}: the stop ended a program of an earlier command");

    // The session goes on, and nothing more comes from the stopped run.
    let v = events().await;
    assert_eq!((&v["status"], &v["events"].as_array().unwrap().last().unwrap()["type"]), (&json!("idle"), &json!("status")), "{v:#}");
    post(format!("/{id}/messages"), json!({"text": "echo again > again"})).await;
    until("the next command runs", || folder.join("again").exists()).await;

    let _ = http.delete(format!("{base}/{id}")).send().await;
    let _ = std::process::Command::new("pkill").args(["-f", "echo x >> server"]).status();
    println!("{place}: ok");
}
