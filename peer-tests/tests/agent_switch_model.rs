//! Changing the model of an agent session that already started: between messages, while the agent
//! works, to a multi-model profile and back, and from a paired phone.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::agent_harness::remote::{handle_control, ControlEnvelope, Transport};
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const PHONE_SECRET: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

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

/// Longest request that the model "tiny" reads.
const TINY_CONTEXT: usize = 60_000;

/// Asks for a command after "work", else answers; keeps the requests.
#[derive(Clone, Default)]
struct Model(Arc<std::sync::Mutex<Vec<Value>>>);

impl Respond for Model {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        if body["model"] == "tiny" && req.body.len() > TINY_CONTEXT {
            // What llama.cpp answers.
            return ResponseTemplate::new(400).set_body_json(json!({"error": {
                "code": 400, "type": "exceed_context_size_error",
                "message": format!("request ({} tokens) exceeds the available context size ({TINY_CONTEXT} tokens), try increasing it", req.body.len()),
                "n_prompt_tokens": req.body.len(), "n_ctx": TINY_CONTEXT
            }}));
        }
        let message = if body["messages"].as_array().unwrap().last().unwrap()["content"] == "work" {
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function",
                   "function": {"name": "bash", "arguments": "{\"command\": \"echo done\"}"}}]})
        } else {
            json!({"role": "assistant", "content": format!("answer of {}", body["model"].as_str().unwrap())})
        };
        self.0.lock().unwrap().push(body);
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "object": "chat.completion", "model": "m",
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
        }))
    }
}

struct Client {
    state: ProxyState,
    base: String,
    http: reqwest::Client,
}

impl Client {
    async fn call(&self, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
        let r = self.http.request(method, format!("{}{path}", self.base)).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    async fn switch(&self, id: &str, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::PUT, &format!("/sessions/{id}/model"), body).await
    }

    async fn phone_switch(&self, id: &str, body: Value) -> (u16, Value) {
        let mut call = ControlEnvelope {
            v: 1,
            device_id: Some("phone-1".into()),
            ts: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
            nonce: uuid::Uuid::new_v4().to_string(),
            method: "PUT".into(),
            path: format!("/api/client/agent/sessions/{id}/model"),
            body: body.to_string(),
            sig: None,
            ceiling: None,
        };
        call.sign(PHONE_SECRET);
        let text = handle_control(&self.state, &call, Transport::DeviceLink { peer: "phone-link".into() }).await;
        let v: Value = serde_json::from_str(&text).unwrap();
        (v["status"].as_u64().unwrap() as u16, v["body"].clone())
    }

    /// Send a message and wait until the session reaches `status` after it; returns all events.
    async fn say(&self, id: &str, text: &str, status: &str) -> Vec<Value> {
        let (code, v) = self.call(reqwest::Method::POST, &format!("/sessions/{id}/messages"), json!({"text": text})).await;
        assert_eq!(code, 200, "{v}");
        self.reach(id, "user_message", status).await
    }

    async fn reach(&self, id: &str, after: &str, status: &str) -> Vec<Value> {
        let mut events = Vec::new();
        for _ in 0..300 {
            let v: Value =
                self.http.get(format!("{}/sessions/{id}/events", self.base)).send().await.unwrap().json().await.unwrap();
            events = v["events"].as_array().unwrap().clone();
            let from = events.iter().rposition(|e| e["type"] == after).unwrap_or(events.len());
            if events[from..].iter().any(|e| e["status"] == status) {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("session did not reach {status}: {events:#?}");
    }
}

fn last_answer(events: &[Value]) -> &str {
    events.iter().rev().find(|e| e["type"] == "assistant_message").unwrap()["text"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_started_session_changes_model() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-switch-{}", uuid::Uuid::new_v4()));
    let (data, app) = (tmp.join("data"), tmp.join("app"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let config = json!({
        "default_execution": "host", "default_model": "small",
        "multi_model_profiles": [{"id": "duo", "name": "Duo", "planner_model": "big", "routes": [{"task": "coding", "model": "big"}]}],
        "paired_devices": [{"device_id": "phone-1", "name": "My phone", "secret": PHONE_SECRET, "created_at": 1,
                            "claimed": true, "link_peer_id": "phone-link"}],
    });
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();

    let server = MockServer::start().await;
    let model = Model::default();
    let tags = json!({"models": [{"name": "small", "modified_at": "2024-01-01T00:00:00Z"}, {"name": "big", "modified_at": "2024-01-01T00:00:00Z"}, {"name": "tiny", "modified_at": "2024-01-01T00:00:00Z"}]});
    Mock::given(method("GET")).and(path("/api/tags")).respond_with(ResponseTemplate::new(200).set_body_json(tags)).mount(&server).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(model.clone()).mount(&server).await;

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
    let routes = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let c = Client { state, base: format!("http://127.0.0.1:{port}/api/client/agent"), http: reqwest::Client::new() };
    let asked = |i: usize| model.0.lock().unwrap()[i].clone();

    let (code, v) = c.call(reqwest::Method::POST, "/sessions", json!({"mounts": [app], "approval_mode": "ask_writes"})).await;
    assert_eq!(code, 200, "{v}");
    let id = v["session"]["id"].as_str().unwrap().to_string();
    assert_eq!(last_answer(&c.say(&id, "hello", "idle").await), "answer of small");

    // Between two messages: the new model gets the conversation so far.
    let (code, v) = c.switch(&id, json!({"model": "big"})).await;
    assert_eq!((code, &v["session"]["model"]), (200, &json!("big")), "{v}");
    assert_eq!(last_answer(&c.say(&id, "again", "idle").await), "answer of big");
    let history = asked(1)["messages"].to_string();
    assert!(history.contains("hello") && history.contains("answer of small"), "{history}");

    // While it works, here stopped at an approval: the next step uses the new model.
    c.say(&id, "work", "waiting_approval").await;
    assert_eq!(c.switch(&id, json!({"model": "small"})).await.0, 200);
    let v: Value = c.http.get(format!("{}/sessions/{id}/events", c.base)).send().await.unwrap().json().await.unwrap();
    let ask = v["events"].as_array().unwrap().iter().rev().find(|e| e["type"] == "approval_required").unwrap().clone();
    let answer = json!({"approve": true, "challenge": ask["challenge"]});
    assert_eq!(c.call(reqwest::Method::POST, &format!("/sessions/{id}/approvals/c1"), answer).await.0, 200);
    let events = c.reach(&id, "approval_resolved", "idle").await;
    assert_eq!(last_answer(&events), "answer of small");
    assert_eq!((&asked(2)["model"], &asked(3)["model"]), (&json!("big"), &json!("small")));
    assert!(asked(3)["messages"].to_string().contains("done"), "the tool result reaches the new model");

    // Refused, and nothing changes: a model that does not exist, an unknown profile, nothing chosen.
    for wrong in [json!({"model": "gone"}), json!({"multi_model": "gone"}), json!({"model": " "})] {
        let (code, v) = c.switch(&id, wrong).await;
        assert_eq!(code, 400, "{v}");
    }

    // A profile, from the paired phone, with the current model as its fallback; then one model again.
    let (code, v) = c.phone_switch(&id, json!({"multi_model": "duo"})).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!((&v["session"]["multi_model"]["id"], &v["session"]["model"]), (&json!("duo"), &json!("small")), "{v}");
    let events = c.say(&id, "plan this", "idle").await;
    assert!(events.iter().any(|e| e["type"] == "plan"), "{events:#?}");
    assert_eq!(c.phone_switch(&id, json!({"model": "small"})).await.0, 200);
    let events = c.say(&id, "bye", "idle").await;
    assert_eq!(last_answer(&events), "answer of small");

    // The conversation shows each change once, and the choice is on disk for the next start.
    let changes: Vec<_> = events.iter().filter(|e| e["type"] == "session_updated").map(|e| e["model"].as_str().unwrap()).collect();
    assert_eq!(changes, ["big", "small", "Multi-model · Duo", "small"]);
    let saved: Value = serde_json::from_slice(&std::fs::read(data.join(format!("agent_sessions/{id}.json"))).unwrap()).unwrap();
    assert_eq!((&saved["meta"]["model"], &saved["meta"]["multi_model"]), (&json!("small"), &Value::Null));

    // A model with a smaller context gets the latest part; a larger one then gets everything again.
    for i in 0..4 {
        c.say(&id, &format!("part{i} {}", "word ".repeat(6000)), "idle").await;
    }
    assert_eq!(c.switch(&id, json!({"model": "tiny"})).await.0, 200);
    assert_eq!(last_answer(&c.say(&id, "short question", "idle").await), "answer of tiny");
    let sent = model.0.lock().unwrap().last().unwrap()["messages"].to_string();
    assert!(sent.contains("short question") && sent.contains("left out") && !sent.contains("part0"), "{sent}");
    assert_eq!(c.switch(&id, json!({"model": "big"})).await.0, 200);
    assert_eq!(last_answer(&c.say(&id, "back", "idle").await), "answer of big");
    let sent = model.0.lock().unwrap().last().unwrap()["messages"].to_string();
    assert!(sent.contains("part0") && sent.contains("answer of tiny") && !sent.contains("left out"));
    let _ = std::fs::remove_dir_all(&tmp);
}
