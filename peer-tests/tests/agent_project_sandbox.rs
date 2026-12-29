//! The sessions of a project share one container (Docker), and the default image is Debian with the
//! tools agents need. A mock LLM (wiremock) runs what the user writes as a shell command.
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
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const IMAGE: &str = "debian:bookworm-slim";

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

/// Runs what the user writes as a shell command, then ends the turn with the system prompt it got.
struct Shell;

impl Respond for Shell {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let v: Value = serde_json::from_slice(&req.body).unwrap();
        let messages = v["messages"].as_array().unwrap();
        let last = messages.last().unwrap();
        ResponseTemplate::new(200).set_body_json(if last["role"] == "user" {
            tool_call_reply(&uuid::Uuid::new_v4().to_string(), "bash", json!({"command": last["content"]}))
        } else {
            text_reply(messages[0]["content"].as_str().unwrap())
        })
    }
}

fn docker_available() -> bool {
    let out = std::process::Command::new("docker").args(["version", "--format", "{{.Server.Version}}"]).output();
    out.is_ok_and(|o| o.status.success())
}

struct Client {
    http: reqwest::Client,
    base: String,
}

impl Client {
    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let url = format!("{}/api/client/agent/{path}", self.base);
        let mut r = self.http.request(method.parse().unwrap(), url);
        if !body.is_null() {
            r = r.json(&body);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), serde_json::from_str(&r.text().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn create(&self, body: Value) -> Result<String, String> {
        let (status, v) = self.call("POST", "sessions", body).await;
        if status == 200 { Ok(v["session"]["id"].as_str().unwrap().to_string()) } else { Err(v.to_string()) }
    }

    /// Have the agent run `command`; returns its output and the system prompt.
    async fn run(&self, id: &str, command: &str) -> (String, String) {
        let (_, before) = self.call("GET", &format!("sessions/{id}"), Value::Null).await;
        let after = before["last_seq"].as_u64().unwrap();
        let (status, v) = self.call("POST", &format!("sessions/{id}/messages"), json!({"text": command})).await;
        assert_eq!(status, 200, "{v}");
        for _ in 0..240 {
            let (_, v) = self.call("GET", &format!("sessions/{id}/events?after={after}"), Value::Null).await;
            let events = v["events"].as_array().unwrap();
            let last = |kind: &str| events.iter().rev().find(|e| e["type"] == kind);
            if let Some(e) = last("error") {
                return (e["message"].as_str().unwrap().into(), String::new());
            }
            if let (Some(r), Some(m), "idle") = (last("tool_result"), last("assistant_message"), v["status"].as_str().unwrap()) {
                return (r["output"].as_str().unwrap().into(), m["text"].as_str().unwrap().into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!("the session did not settle");
    }
}


fn containers(names: &str) -> Vec<String> {
    let out = std::process::Command::new("docker")
        .args(["ps", "-a", "--filter", &format!("name={names}"), "--format", "{{.Names}}"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
}

async fn start() -> (Client, std::path::PathBuf) {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-project-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    for d in ["data", "app", "docs", "private"] {
        std::fs::create_dir_all(tmp.join(d)).unwrap();
    }
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    // A file saved by 0.7.0 or before, with the default image of that time.
    let settings = json!({"default_image": "node:22-bookworm", "default_approval": "auto", "memory_limit": "1g", "cpu_limit": "2"});
    std::fs::write(data.join("agent_harness.json"), settings.to_string()).unwrap();

    let server = Box::leak(Box::new(MockServer::start().await));
    let tags = ResponseTemplate::new(200).set_body_json(common::ollama_tags_response());
    Mock::given(method("GET")).and(path("/api/tags")).respond_with(tags).mount(server).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(Shell).mount(server).await;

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
    (Client { http: reqwest::Client::new(), base: format!("http://127.0.0.1:{port}") }, tmp)
}

impl Client {
    async fn session(&self, id: &str) -> Value {
        self.call("GET", &format!("sessions/{id}"), Value::Null).await.1["session"].clone()
    }

    async fn delete(&self, id: &str) {
        assert_eq!(self.call("DELETE", &format!("sessions/{id}"), Value::Null).await.0, 200);
    }
}

// One test: the harness is one per process.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sessions_of_a_project_share_a_sandbox() {
    if !docker_available() {
        eprintln!("skipping: docker not available");
        return;
    }
    let (c, tmp) = start().await;
    let (_, info) = c.call("GET", "info", Value::Null).await;
    assert_eq!((&info["default_image"], &info["project_sandbox"]), (&json!("debian:13"), &json!(true)));

    one_container(&c, &tmp).await;
    without_a_project(&c, &tmp).await;
    if std::net::ToSocketAddrs::to_socket_addrs("deb.debian.org:80").is_ok() {
        default_image(&c).await;
    } else {
        eprintln!("skipping the default image: Debian's packages are not reachable from here");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn one_container(c: &Client, tmp: &std::path::Path) {
    let folder = |name: &str| format!("{}:/workspace", tmp.join(name).display());
    let body = |title: &str, extra: Value| {
        let mut b = json!({"title": title, "model": "llama3", "execution": "container", "image": IMAGE, "project": "p1", "mounts": [folder("app")]});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b
    };
    assert!(c.create(body("bad", json!({"project": "../x"}))).await.unwrap_err().contains("project id"));

    // Created and started at the same moment, still one container.
    let (a, b) = tokio::join!(c.create(body("a", json!({}))), c.create(body("b", json!({}))));
    let (a, b) = (a.unwrap(), b.unwrap());
    let name = c.session(&a).await["container"].as_str().unwrap().to_string();
    assert_eq!(c.session(&b).await["container"], name.as_str());
    let ((out_a, prompt), (out_b, _)) = tokio::join!(c.run(&a, "echo from-a > /root/note; hostname"), c.run(&b, "echo started"));
    assert!(out_a.contains("mtrxai-agent") && out_b.contains("started"), "{out_a}\n{out_b}");
    assert!(prompt.contains("other sessions of this project"), "{prompt}");
    assert_eq!(containers(&name), [name.clone()]);

    // Files and running programs of one are there for the other.
    c.run(&a, "nohup sleep 987 > /dev/null 2>&1 &").await;
    let (out, _) = c.run(&b, "cat /root/note; cat /proc/[0-9]*/cmdline | tr '\\0' ' '").await;
    assert!(out.contains("from-a") && out.contains("sleep 987"), "{out}");

    // Another one gets what the project has, whatever it asks for.
    let d = c.create(body("d", json!({"mounts": [folder("docs")], "network": "none", "image": "python:3.12"}))).await.unwrap();
    let (md, ma) = (c.session(&d).await, c.session(&a).await);
    for key in ["container", "mounts", "network", "image", "workdir"] {
        assert_eq!(md[key], ma[key], "{key}");
    }
    c.delete(&d).await;
    assert_eq!(containers(&name).len(), 1, "others still use it");

    // While one works the container is not replaced under it.
    std::fs::write(tmp.join("docs/d.txt"), "docs").unwrap();
    let change = json!({"mounts": [folder("app"), format!("{}:/docs:ro", tmp.join("docs").display())], "image": IMAGE, "network": "bridge"});
    let (status, _) = c.call("POST", &format!("sessions/{a}/messages"), json!({"text": "sleep 6; echo survived"})).await;
    assert_eq!(status, 200);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (status, v) = c.call("PUT", "projects/p1/sandbox", change.clone()).await;
    assert!(status == 400 && v.to_string().contains("is working"), "{status} {v}");
    let (status, v) = c.call("POST", &format!("sessions/{b}/stop"), Value::Null).await;
    assert!(status >= 400 && v.to_string().contains("is working"), "{status} {v}");
    for _ in 0..60 {
        if c.session(&a).await["status"] == "idle" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // Then the new folders are there for both, and so is what was in the container.
    let (status, v) = c.call("PUT", "projects/p1/sandbox", change).await;
    assert_eq!(status, 200, "{v}");
    for id in [&a, &b] {
        let (out, _) = c.run(id, "cat /docs/d.txt /root/note").await;
        assert!(out.contains("docs") && out.contains("from-a"), "{out}");
    }
    assert_eq!(containers(&name).len(), 1);
    let (_, v) = c.call("PUT", "projects/none-yet/sandbox", json!({"image": IMAGE})).await;
    assert_eq!(v["session"], Value::Null);

    // The files attached to one are not mixed with those of the other.
    for (id, text) in [(&a, "one"), (&b, "two")] {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(text);
        let (status, v) = c.call("POST", &format!("sessions/{id}/uploads"), json!({"name": "f.txt", "data_b64": data, "done": true})).await;
        assert_eq!(status, 200, "{v}");
    }
    for (id, text) in [(&a, "one"), (&b, "two")] {
        let (out, _) = c.run(id, &format!("cat /tmp/uploads/{id}/f.txt")).await;
        assert!(out.contains(text), "{out}");
    }

    c.delete(&a).await;
    let (out, _) = c.run(&b, "ls /tmp/uploads; cat /root/note").await;
    assert!(out.contains("from-a") && !out.contains(&a), "{out}");
    c.delete(&b).await;
    assert!(containers(&name).is_empty(), "the last session takes it away");
}

async fn without_a_project(c: &Client, tmp: &std::path::Path) {
    let body = |folder: &str, network: &str| {
        json!({"model": "llama3", "execution": "container", "image": IMAGE, "network": network, "mounts": [format!("{}:/workspace", tmp.join(folder).display())]})
    };
    let mut ids = Vec::new();
    let mut names = Vec::new();
    // The same folders share; another folder or network does not, nor do sessions without folders.
    for b in [body("app", "bridge"), body("app", "bridge"), body("app", "none"), body("private", "bridge"),
        json!({"model": "llama3", "execution": "container", "image": IMAGE}), json!({"model": "llama3", "execution": "container", "image": IMAGE})] {
        let id = c.create(b).await.unwrap();
        names.push(c.session(&id).await["container"].as_str().unwrap().to_string());
        ids.push(id);
    }
    assert_eq!(names[0], names[1]);
    let mut different = names[1..].to_vec();
    different.sort();
    different.dedup();
    assert_eq!(different.len(), 5, "{names:?}");
    for id in ids {
        c.delete(&id).await;
    }
}

async fn default_image(c: &Client) {
    let id = c.create(json!({"model": "llama3", "execution": "container", "project": "p2"})).await.unwrap();
    assert_eq!(c.session(&id).await["image"], "debian:13");
    let (_, v) = c.call("POST", &format!("sessions/{id}/messages"), json!({"text": "cat /etc/debian_version; for p in git curl python3 node npm gcc rg; do command -v $p; done"})).await;
    assert!(v["error"].is_null(), "{v}");
    let mut out = String::new();
    // Packages are installed first.
    for _ in 0..600 {
        let (_, v) = c.call("GET", &format!("sessions/{id}/events?after=0"), Value::Null).await;
        let events = v["events"].as_array().unwrap();
        if let Some(e) = events.iter().find(|e| e["type"] == "error" || e["type"] == "tool_result") {
            out = e.to_string();
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(out.contains("13."), "{out}");
    for p in ["git", "curl", "python3", "node", "npm", "gcc", "rg"] {
        assert!(out.contains(&format!("/{p}")), "{p}: {out}");
    }
    c.delete(&id).await;
}
