//! End-to-end test of host execution: a mock LLM (wiremock) drives tool calls that run directly
//! on this machine (no container), in the folder the session was created with. Unix only (Windows
//! needs Git for Windows' sh).

mod common;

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

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_runs_tools_directly_on_host() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-host-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    let project = tmp.join("projects/app");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("main.txt"), "hello old world\n").unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    // A container engine that cannot exist: host sessions must not need one.
    std::fs::write(
        data.join("agent_harness.json"),
        json!({
            "docker_bin": "/nonexistent/docker",
            "default_execution": "host",
            "default_approval": "auto",
        })
        .to_string(),
    )
    .unwrap();

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tool_call_reply(
            "h1",
            "read_file",
            json!({"path": "main.txt"}),
        )))
        .with_priority(5)
        .mount(&server)
        .await;
    mount_step(
        &server,
        "h1",
        tool_call_reply(
            "h2",
            "edit_file",
            json!({"path": "main.txt", "old_string": "old", "new_string": "new"}),
        ),
    )
    .await;
    mount_step(
        &server,
        "h2",
        tool_call_reply(
            "h3",
            "bash",
            json!({"command": "echo built > out.txt && pwd && cat main.txt && echo $MTRXAI_AGENT"}),
        ),
    )
    .await;
    mount_step(
        &server,
        "h3",
        tool_call_reply("h4", "find_files", json!({"pattern": "*.txt"})),
    )
    .await;
    mount_step(&server, "h4", text_reply("All done on the host.")).await;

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

    let info: Value = http
        .get(format!("{base}/api/client/agent/info"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["docker"]["available"], false, "{info}");
    assert!(
        info["docker"]["error"]
            .as_str()
            .unwrap()
            .contains("/nonexistent/docker"),
        "{info}"
    );
    assert_eq!(info["execution"]["default"], "host", "{info}");
    assert_eq!(info["execution"]["host_available"], true, "{info}");

    // An explicit container session fails cleanly when no engine is there.
    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({"model": "llama3", "execution": "container", "prompt": "hi"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cid = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    let events = wait_idle(&http, &base, &cid).await;
    assert!(
        events.iter().any(|e| e["type"] == "error"
            && e["message"]
                .as_str()
                .unwrap_or("")
                .contains("Sandbox failed to start")),
        "{events:#?}"
    );

    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({
            "model": "llama3",
            "mounts": [project.display().to_string()],
            "prompt": "Update main.txt",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    assert_eq!(created["session"]["execution"], "host");
    assert_eq!(created["session"]["network"], "host");

    let events = wait_idle(&http, &base, &id).await;
    let results: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "tool_result")
        .collect();
    assert_eq!(results.len(), 4, "{events:#?}");
    assert_eq!(results[0]["ok"], true, "{:?}", results[0]);
    assert!(results[0]["output"]
        .as_str()
        .unwrap()
        .contains("hello old world"));
    assert_eq!(results[1]["ok"], true, "{:?}", results[1]);
    assert_eq!(results[2]["ok"], true, "{:?}", results[2]);
    let bash_out = results[2]["output"].as_str().unwrap();
    let canon = std::fs::canonicalize(&project).unwrap();
    assert!(
        bash_out.contains(&canon.display().to_string()),
        "runs in the project folder: {bash_out}"
    );
    assert!(bash_out.contains("hello new world"));
    assert!(
        bash_out.contains("\n1\n"),
        "MTRXAI_AGENT is set: {bash_out}"
    );
    assert!(results[3]["output"].as_str().unwrap().contains("out.txt"));
    assert_eq!(
        std::fs::read_to_string(project.join("main.txt")).unwrap(),
        "hello new world\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("out.txt")).unwrap(),
        "built\n"
    );

    // Deleting a host session leaves the user's folder alone.
    let del = http
        .delete(format!("{base}/api/client/agent/sessions/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 200);
    assert!(project.join("main.txt").exists());

    // Paired devices cannot start host sessions unless the desktop allows it.
    let h = peer::agent_harness::harness(&state);
    let err = h
        .create_session(
            serde_json::from_value(json!({"model": "llama3", "execution": "host"})).unwrap(),
            Some("phone-1".into()),
        )
        .await
        .unwrap_err();
    assert!(err.contains("paired devices"), "{err}");
    let mut cfg = h.config.read().await.clone();
    cfg.allow_host_for_remote = true;
    h.save_config(cfg).await.unwrap();
    let meta = h
        .create_session(
            serde_json::from_value(json!({"model": "llama3", "execution": "host"})).unwrap(),
            Some("phone-1".into()),
        )
        .await
        .unwrap();
    let _ = h.delete(&meta.id).await;

    let _ = std::fs::remove_dir_all(&tmp);
}
