//! Agents asking for changes to their own configuration (the built-in `mtrxai` MCP server): what is
//! asked, who may approve it, and that an approved change works in the same run. A scripted model
//! drives sessions on this machine and, when Docker is available, in a container.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::agent_harness::harness;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const IMAGE: &str = "alpine:3.20";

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

/// Answers with the next scripted message and keeps the requests.
#[derive(Clone, Default)]
struct Script {
    steps: Arc<std::sync::Mutex<VecDeque<Value>>>,
    seen: Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Respond for Script {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        self.seen.lock().unwrap().push(serde_json::from_slice(&req.body).unwrap());
        let message = self
            .steps
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| json!({"role": "assistant", "content": "script is over"}));
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "object": "chat.completion", "model": "llama3",
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
        }))
    }
}

struct Client {
    base: String,
    http: reqwest::Client,
    script: Script,
    calls: std::sync::atomic::AtomicUsize,
}

impl Client {
    /// Script one tool call followed by a final answer.
    fn next_calls(&self, calls: &[(&str, Value)]) {
        let mut steps = self.script.steps.lock().unwrap();
        for (name, args) in calls {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            steps.push_back(json!({
                "role": "assistant", "content": "",
                "tool_calls": [{"id": format!("c{n}"), "type": "function",
                                "function": {"name": name, "arguments": args.to_string()}}]
            }));
        }
        steps.push_back(json!({"role": "assistant", "content": "done"}));
    }

    async fn post(&self, path: &str, body: Value, device: bool) -> (u16, Value) {
        let mut r = self.http.post(format!("{}{path}", self.base)).json(&body);
        if device {
            r = r.header("x-mtrxai-remote-device", "phone-1");
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    async fn create(&self, body: Value) -> String {
        let (status, v) = self.post("/sessions", body, false).await;
        assert_eq!(status, 200, "{v}");
        v["session"]["id"].as_str().unwrap().to_string()
    }

    async fn say(&self, id: &str, calls: &[(&str, Value)]) {
        self.next_calls(calls);
        let (status, v) = self.post(&format!("/sessions/{id}/messages"), json!({"text": "go"}), false).await;
        assert_eq!(status, 200, "{v}");
    }

    async fn session(&self, id: &str) -> Value {
        let v: Value = self.http.get(format!("{}/sessions/{id}", self.base)).send().await.unwrap().json().await.unwrap();
        v["session"].clone()
    }

    async fn events(&self, id: &str) -> Vec<Value> {
        let v: Value =
            self.http.get(format!("{}/sessions/{id}/events", self.base)).send().await.unwrap().json().await.unwrap();
        v["events"].as_array().unwrap().clone()
    }

    /// Wait for the next approval request that is still open.
    async fn asked(&self, id: &str) -> Value {
        for _ in 0..600 {
            let ev = self.events(id).await;
            if let Some(a) = ev.iter().rev().find(|e| e["type"] == "approval_required") {
                if !ev.iter().any(|e| e["type"] == "approval_resolved" && e["seq"].as_u64() > a["seq"].as_u64()) {
                    return a.clone();
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("no approval asked: {:#?}", self.events(id).await);
    }

    async fn answer(&self, id: &str, ask: &Value, body: Value, device: bool) -> (u16, Value) {
        self.post(&format!("/sessions/{id}/approvals/{}", ask["call_id"].as_str().unwrap()), body, device).await
    }

    /// Wait until the run is over; returns the results of its `n` last tool calls.
    async fn results(&self, id: &str, n: usize) -> Vec<Value> {
        for _ in 0..1800 {
            if self.session(id).await["status"] == "idle" {
                let ev = self.events(id).await;
                let r: Vec<Value> = ev.iter().filter(|e| e["type"] == "tool_result").cloned().collect();
                assert!(r.len() >= n, "{ev:#?}");
                return r[r.len() - n..].to_vec();
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("session did not finish: {:#?}", self.events(id).await);
    }
}

fn docker_available() -> bool {
    std::process::Command::new("docker").arg("info").output().map(|o| o.status.success()).unwrap_or(false)
}

fn out(v: &Value) -> &str {
    v["output"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_change_their_configuration_with_approval() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-self-{}", uuid::Uuid::new_v4()));
    let (data, app, docs) = (tmp.join("data"), tmp.join("projects/app"), tmp.join("docs"));
    for d in [&data, &app, &docs] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(docs.join("guide.txt"), "the guide\n").unwrap();
    let docs = std::fs::canonicalize(&docs).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let config = json!({
        "default_execution": "host", "default_model": "llama3", "default_image": IMAGE, "default_network": "none",
        "memory_limit": "512m", "cpu_limit": "1",
        "speech": {"stt": {"url": "http://127.0.0.1:1", "api_key": "topsecret"}},
    });
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();

    let server = MockServer::start().await;
    let script = Script::default();
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&server)
        .await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(script.clone()).mount(&server).await;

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
    let c = Client {
        base: format!("http://127.0.0.1:{port}/api/client/agent"),
        http: reqwest::Client::new(),
        script: script.clone(),
        calls: Default::default(),
    };
    let h = harness(&state);
    let yes = json!({"approve": true});

    // Reading needs no approval and shows no secret.
    let id = c.create(json!({"mounts": [app], "approval_mode": "ask_writes"})).await;
    c.say(&id, &[
        ("mcp__mtrxai__get_configuration", json!({})),
        ("mcp__mtrxai__get_configuration", json!({"section": "settings"})),
    ]).await;
    let r = c.results(&id, 2).await;
    assert!(out(&r[0]).contains("projects/app"), "{r:#?}");
    assert!(out(&r[1]).contains("\"max_steps\": 40") && !out(&r[1]).contains("topsecret"), "{r:#?}");
    let offered = script.seen.lock().unwrap()[0]["tools"].to_string();
    assert!(offered.contains("mcp__mtrxai__add_folder"), "{offered}");

    // The user sees the real folder behind a link; declining changes nothing.
    std::os::unix::fs::symlink(&docs, app.join("link")).unwrap();
    let link = json!({"path": app.join("link"), "reason": "to read the guide"});
    c.say(&id, &[("mcp__mtrxai__add_folder", link)]).await;
    let ask = c.asked(&id).await;
    assert_eq!(ask["change"]["changes"][0], json!({"label": "Folder", "to": docs}), "{ask:#}");
    assert_eq!(ask["change"]["changes"][1]["to"], "read-only", "{ask:#}");
    assert_eq!(c.answer(&id, &ask, json!({"approve": false}), false).await.0, 200);
    assert!(!c.results(&id, 1).await[0]["ok"].as_bool().unwrap());
    assert_eq!(c.session(&id).await["mounts"].as_array().unwrap().len(), 1);

    // Approved: usable at once. "Allow all" does not extend to it, and this folder is not one a
    // paired phone may hand out.
    c.say(&id, &[
        ("mcp__mtrxai__add_folder", json!({"path": docs})),
        ("read_file", json!({"path": docs.join("guide.txt")})),
    ]).await;
    let ask = c.asked(&id).await;
    assert_eq!(ask["change"]["computer_only"], true, "{ask:#}");
    assert_eq!(c.answer(&id, &ask, yes.clone(), true).await.0, 400);
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "always": true}), false).await.0, 200);
    let r = c.results(&id, 2).await;
    assert!(out(&r[0]).contains(&*docs.to_string_lossy()), "{r:#?}");
    assert!(out(&r[1]).contains("the guide"), "{r:#?}");
    let s = c.session(&id).await;
    assert_eq!(s["approval_mode"], "ask_writes");
    assert_eq!(s["mounts"][1], json!({"host": docs, "container": "/mnt/docs", "mode": "ro"}), "{s:#}");
    assert!(c.events(&id).await.iter().any(|e| e["type"] == "session_updated"));

    // Mistakes are answered without bothering the user, and so is a change that is none.
    c.say(&id, &[
        ("mcp__mtrxai__add_folder", json!({"path": "/etc"})),
        ("mcp__mtrxai__add_folder", json!({"path": docs})),
        ("mcp__mtrxai__update_session", json!({"model": "no-such-model"})),
        ("mcp__mtrxai__update_settings", json!({"settings": {"mcp_servers": []}})),
    ]).await;
    let r = c.results(&id, 4).await;
    assert!(out(&r[0]).contains("protected"), "{r:#?}");
    assert!(out(&r[1]).contains("Nothing to change"), "{r:#?}");
    assert!(out(&r[2]).contains("llama3"), "{r:#?}");
    assert!(!r[3]["ok"].as_bool().unwrap(), "{r:#?}");

    // Unattended sessions run commands freely but still ask for changes. Peer-wide settings are
    // approved on the computer only.
    let auto = c.create(json!({"mounts": [app], "approval_mode": "auto"})).await;
    c.say(&auto, &[
        ("bash", json!({"command": "echo free"})),
        ("mcp__mtrxai__update_settings", json!({"settings": {"max_steps": 60, "default_approval": "auto"}})),
        ("mcp__mtrxai__save_skill", json!({"name": "greet", "description": "Greeting", "instructions": "Say hello"})),
        ("load_skill", json!({"name": "greet"})),
        ("mcp__mtrxai__update_session", json!({"title": "Renamed", "approval_mode": "read_only"})),
    ]).await;
    let ask = c.asked(&auto).await;
    assert_eq!(ask["change"]["computer_only"], true, "{ask:#}");
    assert_eq!(ask["change"]["warnings"].as_array().unwrap().len(), 1, "{ask:#}");
    assert_eq!(c.answer(&auto, &ask, yes.clone(), true).await.0, 400);
    assert_eq!(h.config.read().await.max_steps, 40);
    assert_eq!(c.answer(&auto, &ask, yes.clone(), false).await.0, 200);
    let ask = c.asked(&auto).await;
    assert_eq!(h.config.read().await.max_steps, 60);
    assert_eq!(c.answer(&auto, &ask, yes.clone(), false).await.0, 200);
    let ask = c.asked(&auto).await;
    // A paired phone may change the session itself.
    assert_eq!(c.answer(&auto, &ask, yes.clone(), true).await.0, 200);
    let r = c.results(&auto, 5).await;
    assert!(r.iter().all(|r| r["ok"] == true), "{r:#?}");
    assert!(out(&r[3]).contains("Say hello"), "{r:#?}");
    let s = c.session(&auto).await;
    assert_eq!((&s["title"], &s["approval_mode"]), (&json!("Renamed"), &json!("read_only")));

    // Another session, started and then deleted by this one.
    c.next_calls(&[("mcp__mtrxai__start_session", json!({"prompt": "count files", "title": "Helper"}))]);
    let (status, _) = c.post(&format!("/sessions/{id}/messages"), json!({"text": "go"}), false).await;
    assert_eq!(status, 200);
    let ask = c.asked(&id).await;
    c.answer(&id, &ask, yes.clone(), false).await;
    assert!(c.results(&id, 1).await[0]["ok"].as_bool().unwrap());
    let helper = h.list_sessions().await.into_iter().find(|s| s.title == "Helper").expect("helper session");
    assert_eq!(helper.mounts.len(), 2);
    script.steps.lock().unwrap().clear();
    c.say(&id, &[("mcp__mtrxai__remove", json!({"kind": "session", "id": helper.id}))]).await;
    let ask = c.asked(&id).await;
    c.answer(&id, &ask, yes.clone(), false).await;
    c.results(&id, 1).await;
    assert!(h.get(&helper.id).await.is_none());

    // Turned off: neither offered nor accepted.
    let mut cfg = h.config.read().await.clone();
    cfg.self_configuration = false;
    h.save_config(cfg.clone()).await.unwrap();
    c.say(&id, &[("mcp__mtrxai__remove_folder", json!({"path": docs}))]).await;
    assert!(!c.results(&id, 1).await[0]["ok"].as_bool().unwrap());
    assert!(!script.seen.lock().unwrap().last().unwrap()["tools"].to_string().contains("mcp__mtrxai__"));
    cfg.self_configuration = true;
    h.save_config(cfg).await.unwrap();

    if docker_available() {
        container_session(&c, &yes, &app, &docs).await;
    } else {
        eprintln!("skipping the container part: docker not available");
    }
    phone_session(&c, &yes, &data).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

/// On a phone folders are names inside the app's own folder, created once the user agreed.
async fn phone_session(c: &Client, yes: &Value, data: &std::path::Path) {
    std::env::set_var("MTRXAI_AGENT_CONTAINERS", "off");
    let id = c.create(json!({"mounts": [{"host": "work"}]})).await;
    let root = std::fs::canonicalize(data.join("agent_workspaces")).unwrap();
    let photos = root.join("photos");
    c.say(&id, &[
        ("list_dir", json!({"path": photos})),
        ("mcp__mtrxai__add_folder", json!({"path": "../agent_sessions"})),
        ("mcp__mtrxai__add_folder", json!({"path": "photos", "mode": "rw"})),
        ("list_dir", json!({"path": photos})),
    ]).await;
    let ask = c.asked(&id).await;
    assert_eq!(ask["change"]["changes"][0]["to"], json!(photos), "{ask:#}");
    assert!(!photos.exists());
    c.answer(&id, &ask, yes.clone(), false).await;
    let r = c.results(&id, 4).await;
    let ok: Vec<bool> = r.iter().map(|r| r["ok"].as_bool().unwrap()).collect();
    assert_eq!(ok, [false, false, true, true], "{r:#?}");
    std::env::remove_var("MTRXAI_AGENT_CONTAINERS");
}

/// A container cannot get new mounts: it is replaced, and what the agent did in it is kept.
async fn container_session(c: &Client, yes: &Value, app: &std::path::Path, docs: &std::path::Path) {
    let id = c.create(json!({"execution": "container", "approval_mode": "auto", "mounts": [app]})).await;
    c.say(&id, &[
        ("bash", json!({"command": "echo kept > /tmp/agent-home/state"})),
        ("mcp__mtrxai__add_folder", json!({"path": docs})),
        ("bash", json!({"command": "cat /tmp/agent-home/state /mnt/docs/guide.txt; touch /mnt/docs/x || echo refused"})),
        ("mcp__mtrxai__add_folder", json!({"path": docs, "mode": "rw"})),
        ("bash", json!({"command": "cat /tmp/agent-home/state && touch /mnt/docs/x && echo written"})),
        ("mcp__mtrxai__remove_folder", json!({"path": "/mnt/docs"})),
        ("bash", json!({"command": "cat /tmp/agent-home/state; ls /mnt/docs"})),
        ("mcp__mtrxai__update_session", json!({"image": "mtrxai.invalid/none:1"})),
        ("bash", json!({"command": "cat /tmp/agent-home/state"})),
    ]).await;
    for _ in 0..4 {
        let ask = c.asked(&id).await;
        assert_eq!(c.answer(&id, &ask, yes.clone(), false).await.0, 200, "{ask:#}");
    }
    let r = c.results(&id, 9).await;
    assert!(out(&r[1]).contains("/mnt/docs"), "{r:#?}");
    assert!(out(&r[2]).contains("kept\nthe guide") && out(&r[2]).contains("refused"), "{r:#?}");
    assert!(out(&r[4]).contains("written"), "{r:#?}");
    assert!(out(&r[6]).contains("kept") && !out(&r[6]).contains("guide.txt"), "{r:#?}");
    // An image that cannot start is undone.
    assert!(r[7]["ok"] == false && out(&r[7]).contains("undone"), "{r:#?}");
    assert!(out(&r[8]).contains("kept"), "{r:#?}");
    let s = c.session(&id).await;
    assert_eq!(s["image"], IMAGE);
    let saved = s["saved_image"].as_str().unwrap().to_string();
    assert_eq!(c.http.delete(format!("{}/sessions/{id}", c.base)).send().await.unwrap().status(), 200);
    let left = std::process::Command::new("docker").args(["image", "inspect", &saved]).output().unwrap();
    assert!(!left.status.success(), "the saved image is deleted with the session");
}
