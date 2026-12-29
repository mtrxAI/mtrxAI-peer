//! Files attached to agent sessions: uploaded in chunks, readable by the agent's tools on the host
//! (confined where the system can) and in Docker when available, pictures shown to the model, and
//! nothing left behind when the session is deleted.

mod common;

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Match, Mock, MockServer, Request, ResponseTemplate};

/// Matches when the last transcript message is the tool result for `0`.
struct LastToolResult(&'static str);

impl Match for LastToolResult {
    fn matches(&self, req: &Request) -> bool {
        let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
            return false;
        };
        v["messages"]
            .as_array()
            .and_then(|m| m.last())
            .map(|m| m["role"] == "tool" && m["tool_call_id"] == self.0)
            .unwrap_or(false)
    }
}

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

/// Responds to the step that follows the tool result for `prev_call`.
async fn mount_step(server: &MockServer, prev_call: &'static str, reply: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(LastToolResult(prev_call))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply))
        .with_priority(1)
        .mount(server)
        .await;
}

async fn wait_idle(http: &reqwest::Client, base: &str, id: &str) -> Vec<Value> {
    let mut all = Vec::new();
    let mut after = 0u64;
    for _ in 0..120 {
        let v: Value = http
            .get(format!(
                "{base}/api/client/agent/sessions/{id}/events?after={after}&wait=2"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        for e in v["events"].as_array().unwrap() {
            after = e["seq"].as_u64().unwrap();
            all.push(e.clone());
        }
        let status = v["status"].as_str().unwrap_or("");
        if status == "idle" || status == "error" || status == "waiting_approval" {
            if all
                .iter()
                .any(|e| e["type"] == "status" && e["status"] != "starting")
            {
                return all;
            }
        }
    }
    panic!("session did not settle: {all:#?}");
}

async fn upload(http: &reqwest::Client, base: &str, id: &str, name: &str, data: &[u8]) -> String {
    let url = format!("{base}/api/client/agent/sessions/{id}/uploads");
    let half = data.len() / 2;
    let chunk = |upload_id: Value, offset: usize, part: &[u8], done: bool| {
        json!({"name": name, "upload_id": upload_id, "offset": offset, "data_b64": B64.encode(part), "done": done})
    };
    let first: Value = http.post(&url).json(&chunk(Value::Null, 0, &data[..half], false)).send().await.unwrap().json().await.unwrap();
    let last: Value =
        http.post(&url).json(&chunk(first["upload_id"].clone(), half, &data[half..], true)).send().await.unwrap().json().await.unwrap();
    assert_eq!(last["file"]["size"], data.len(), "{last}");
    last["file"]["name"].as_str().unwrap().to_string()
}

/// Requests the mock model got since `from`.
async fn model_calls(server: &MockServer, from: usize) -> Vec<Value> {
    let all = server.received_requests().await.unwrap();
    let calls = all.iter().skip(from).filter(|r| r.url.path() == "/v1/chat/completions");
    calls.map(|r| serde_json::from_slice(&r.body).unwrap()).collect()
}

async fn session_with_files(server: &MockServer, http: &reqwest::Client, base: &str, data: &std::path::Path, extra: Value) {
    let mut body = json!({"model": "llama3", "approval_mode": "auto"});
    body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let created: Value = http.post(format!("{base}/api/client/agent/sessions")).json(&body).send().await.unwrap().json().await.unwrap();
    let id = created["session"]["id"].as_str().unwrap_or_else(|| panic!("{created}")).to_string();

    let notes = upload(http, base, &id, "../my notes.txt", b"the word is PINEAPPLE\n").await;
    assert_eq!(notes, "my notes.txt");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(40, 20, image::Rgb([200, 0, 0])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let shot = upload(http, base, &id, "shot.png", png.get_ref()).await;

    let send = |body: Value| http.post(format!("{base}/api/client/agent/sessions/{id}/messages")).json(&body).send();
    let missing = send(json!({"text": "x", "attachments": [{"name": "other.txt"}]})).await.unwrap();
    assert_eq!(missing.status(), 400);

    let before = server.received_requests().await.unwrap().len();
    // Files alone are enough.
    let sent = send(json!({"text": "", "attachments": [{"name": notes}, {"name": shot}]})).await.unwrap();
    assert_eq!(sent.status(), 200, "{}", sent.text().await.unwrap());
    let events = wait_idle(http, base, &id).await;
    let user = events.iter().find(|e| e["type"] == "user_message").unwrap();
    assert_eq!(user["attachments"][0], json!({"name": "my notes.txt", "size": 22}));
    let results: Vec<&Value> = events.iter().filter(|e| e["type"] == "tool_result").collect();
    assert_eq!(results.len(), 1, "{events:#?}");
    assert!(results[0]["output"].as_str().unwrap().contains("PINEAPPLE"), "{events:#?}");

    let calls = model_calls(server, before).await;
    let shown = |c: &Value| c["messages"].to_string().contains("data:image/jpeg;base64,");
    // The first call shows the picture; this model refuses it, so the rest go without.
    assert!(shown(&calls[0]), "{:#}", calls[0]);
    assert!(calls.len() >= 3 && calls[1..].iter().all(|c| !shown(c)), "{}", calls.len());
    assert!(calls.iter().all(|c| c["messages"].as_array().unwrap().iter().all(|m| m.get("attachments").is_none())));

    let kept = data.join("agent_uploads").join(&id);
    assert!(kept.join("shot.png").is_file());
    http.delete(format!("{base}/api/client/agent/sessions/{id}")).send().await.unwrap();
    assert!(!kept.exists());
}

/// A call with a picture in it.
struct WithPicture;

impl Match for WithPicture {
    fn matches(&self, req: &Request) -> bool {
        String::from_utf8_lossy(&req.body).contains("\"image_url\"")
    }
}

/// Reads the first attached file, wherever the message says it is.
struct ReadAttached;

impl wiremock::Respond for ReadAttached {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let v: Value = serde_json::from_slice(&req.body).unwrap();
        let text = v["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
        let line = text.lines().find_map(|l| l.strip_prefix("- ")).unwrap();
        let file = line.rsplit_once(" (").unwrap().0;
        ResponseTemplate::new(200).set_body_json(tool_call_reply("u1", "read_file", json!({"path": file})))
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_read_attached_files() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-uploads-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    let project = tmp.join("project");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(WithPicture)
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "no images here"})))
        .with_priority(1)
        .mount(&server)
        .await;
    // The model server restarts in the middle of the run: the agent asks again.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(LastToolResult("u1"))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({"error": "the inference engine is restarting"})))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    mount_step(&server, "u1", text_reply("Read it.")).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(ReadAttached).with_priority(5).mount(&server).await;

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
    let app = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::new();

    let info: Value = http.get(format!("{base}/api/client/agent/info")).send().await.unwrap().json().await.unwrap();
    let mounts = json!([project.display().to_string()]);
    if info["execution"]["host_available"] == true {
        println!("on this computer, protection: {}", info["execution"]["host_protection"]);
        session_with_files(&server, &http, &base, &data, json!({"execution": "host", "mounts": mounts})).await;
    }
    session_with_files(&server, &http, &base, &data, json!({"execution": "host", "mounts": mounts, "unprotected": true})).await;
    if info["docker"]["available"] == true {
        println!("in {}", info["docker"]["engine"]);
        let docker = json!({"execution": "container", "image": "debian:bookworm-slim", "network": "none", "mounts": mounts});
        session_with_files(&server, &http, &base, &data, docker).await;
    }
    assert_eq!(std::fs::read_dir(&project).unwrap().count(), 0, "uploads stay out of the project");
    let _ = std::fs::remove_dir_all(&tmp);
}
