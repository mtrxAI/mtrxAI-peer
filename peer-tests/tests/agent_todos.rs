//! The agent's task list follows the conversation: a mock LLM writes a list for the first request
//! and forgets it in the second one. Unix only (runs on this machine, without a container).
#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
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

fn tool_call_reply(id: &str, name: &str, args: Value) -> Value {
    json!({
        "id": "x", "object": "chat.completion", "model": "llama3",
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": id, "type": "function",
                    "function": {"name": name, "arguments": args.to_string()}
                }]
            }
        }]
    })
}

fn text_reply(text: &str) -> Value {
    json!({
        "id": "y", "object": "chat.completion", "model": "llama3",
        "choices": [{"index": 0, "finish_reason": "stop",
                     "message": {"role": "assistant", "content": text}}]
    })
}

/// Answers by what the last message of the transcript holds (the reminder comes after it).
fn model(req: &Request) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&req.body).unwrap();
    let last = body["messages"].as_array().unwrap().last().unwrap().clone();
    let text = last["content"].as_str().unwrap();
    let reply = if last["role"] == "tool" {
        text_reply("Done.")
    } else if text.starts_with("first") {
        let todos = json!([{"content": "alpha", "status": "completed"}, {"content": "beta", "status": "in_progress"}]);
        tool_call_reply("t1", "todo_write", json!({ "todos": todos }))
    } else if text.starts_with("second") {
        tool_call_reply("t2", "bash", json!({"command": "true"}))
    } else if text.starts_with("third") {
        // As a string, like some smaller models do.
        let todos = json!([{"content": "gamma", "status": "todo"}]).to_string();
        tool_call_reply("t3", "todo_write", json!({ "todos": todos }))
    } else {
        tool_call_reply("t4", "todo_write", json!({"todos": "gamma, delta"}))
    };
    ResponseTemplate::new(200).set_body_json(reply)
}

async fn get(http: &reqwest::Client, url: String) -> Value {
    http.get(url).send().await.unwrap().json().await.unwrap()
}

/// The session's list once it has answered `requests` requests.
async fn todos_after(http: &reqwest::Client, session: &str, requests: usize) -> Value {
    for _ in 0..150 {
        let events = get(http, format!("{session}/events?after=0&wait=0")).await;
        let answers = events["events"].as_array().unwrap().iter().filter(|e| e["type"] == "assistant_message").count();
        if answers == requests && events["status"] == "idle" {
            let shown = events["events"].as_array().unwrap().iter().rev().find(|e| e["type"] == "todos").unwrap()["todos"].clone();
            let meta = get(http, session.to_string()).await["session"]["todos"].clone();
            assert_eq!(shown, meta, "the page and the saved session disagree");
            return shown;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no answer to request {requests}: {}", get(http, format!("{session}/events?after=0&wait=0")).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn task_list_follows_the_conversation() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-todos-{}", uuid::Uuid::new_v4()));
    let (data, project) = (tmp.join("data"), tmp.join("app"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let config = json!({"docker_bin": "/nonexistent/docker", "default_execution": "host", "default_approval": "auto"});
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(model).mount(&server).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state(&server.uri(), port);
    {
        let cfg = state.client_config.read().await.clone();
        state
            .llm_registry
            .inner
            .sync_from_config(&cfg)
            .await
            .unwrap();
        let catalog = state
            .llm_registry
            .inner
            .rebuild_catalog(peer::ollama_client::gpu_probe_mode())
            .await
            .unwrap();
        let mut app = state.shared_state.lock().await;
        app.local_models = catalog.model_names.clone();
        app.local_models_full = catalog.models.clone();
    }
    let app = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::new();

    let body = json!({
        "model": "llama3", "execution": "host", "unprotected": true, "approval_mode": "auto",
        "mounts": [format!("{}:/workspace", project.display())], "prompt": "first request",
    });
    let created: Value =
        http.post(format!("{base}/api/client/agent/sessions")).json(&body).send().await.unwrap().json().await.unwrap();
    let id = created["session"]["id"].as_str().unwrap_or_else(|| panic!("{created}"));
    let session = format!("{base}/api/client/agent/sessions/{id}");
    let say = |text: &'static str| {
        let req = http.post(format!("{session}/messages")).json(&json!({ "text": text }));
        async move { assert_eq!(req.send().await.unwrap().status(), 200) }
    };

    let first = todos_after(&http, &session, 1).await;
    assert_eq!(first.as_array().unwrap().len(), 2, "{first}");

    // The model does not touch the list: the old tasks must not stay on screen.
    say("second request").await;
    assert_eq!(todos_after(&http, &session, 2).await, json!([]));

    // Tasks left open are still known to the model, until it writes a new list.
    say("third request").await;
    assert_eq!(todos_after(&http, &session, 3).await, json!([{"content": "gamma", "status": "pending"}]));

    // A call that cannot be read is an error for the model, not an empty list.
    say("fourth request").await;
    todos_after(&http, &session, 4).await;
    let events = get(&http, format!("{session}/events?after=0&wait=0")).await;
    let result = events["events"].as_array().unwrap().iter().rev().find(|e| e["type"] == "tool_result").unwrap();
    assert_eq!(result["ok"], false, "{result}");

    let requests = server.received_requests().await.unwrap();
    let asked = |start: &str| {
        requests
            .iter()
            .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
            .filter_map(|b| b["messages"].as_array()?.last()?["content"].as_str().map(str::to_string))
            .find(|t| t.starts_with(start))
            .unwrap()
    };
    assert_eq!(asked("first"), "first request");
    for request in ["second", "third"] {
        let text = asked(request);
        assert!(text.contains("[in_progress] beta") && !text.contains("alpha"), "{text}");
    }
    assert!(asked("fourth").contains("[pending] gamma"));
    let _ = std::fs::remove_dir_all(&tmp);
}
