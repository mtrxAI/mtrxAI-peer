//! End-to-end agent harness test: mock LLM (wiremock) drives tool calls that run inside a real
//! Docker sandbox with rw and ro bind mounts. Skipped when Docker is unavailable.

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

const IMAGE: &str = "debian:bookworm-slim";

fn docker_available() -> bool {
    std::process::Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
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

/// First model call of a session whose system prompt contains `0` (and no tool results yet).
struct FirstCallWith(&'static str);

impl Match for FirstCallWith {
    fn matches(&self, req: &Request) -> bool {
        let Ok(v) = serde_json::from_slice::<Value>(&req.body) else {
            return false;
        };
        let msgs = v["messages"].as_array().cloned().unwrap_or_default();
        let sys = msgs.first().and_then(|m| m["content"].as_str()).unwrap_or("").to_string();
        sys.contains(self.0) && msgs.last().map(|m| m["role"] == "user").unwrap_or(false)
    }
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
            .get(format!("{base}/api/client/agent/sessions/{id}/events?after={after}&wait=2"))
            .send().await.unwrap().json().await.unwrap();
        for e in v["events"].as_array().unwrap() {
            after = e["seq"].as_u64().unwrap();
            all.push(e.clone());
        }
        let status = v["status"].as_str().unwrap_or("");
        if status == "idle" || status == "error" || status == "waiting_approval" {
            if all.iter().any(|e| e["type"] == "status" && e["status"] != "starting") {
                return all;
            }
        }
    }
    panic!("session did not settle: {all:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_runs_tools_in_docker_with_ro_and_rw_mounts() {
    if !docker_available() {
        eprintln!("skipping: docker not available");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-e2e-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    let rw = tmp.join("projects/app");
    let ro = tmp.join("projects/docs");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&rw).unwrap();
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::write(ro.join("README.md"), "reference docs\n").unwrap();
    std::fs::write(rw.join("main.txt"), "hello old world\n").unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    std::fs::write(
        data.join("agent_harness.json"),
        json!({
            "default_image": IMAGE,
            "default_network": "none",
            "default_approval": "auto",
            "allowed_mount_roots": [tmp.join("projects")],
            "memory_limit": "512m",
            "cpu_limit": "1",
        })
        .to_string(),
    )
    .unwrap();

    // Mock model: a scripted sequence of tool calls keyed on the previous call id.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json({
            let mut tags = common::ollama_tags_response();
            for m in ["planner-m", "coder-small", "coder-big", "reviewer-m"] {
                tags["models"].as_array_mut().unwrap().push(json!({"name": m, "modified_at": "2024-01-01T00:00:00Z"}));
            }
            tags
        }))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tool_call_reply(
            "c1", "read_file", json!({"path": "/ref/README.md"}),
        )))
        .with_priority(5)
        .mount(&server)
        .await;
    mount_step(&server, "c1", tool_call_reply(
        "c2", "edit_file", json!({"path": "main.txt", "old_string": "old", "new_string": "new"}),
    )).await;
    mount_step(&server, "c2", tool_call_reply(
        "c3", "write_file", json!({"path": "/ref/hack.txt", "content": "nope"}),
    )).await;
    mount_step(&server, "c3", tool_call_reply(
        "c4", "bash", json!({"command": "echo built > out.txt && cat main.txt && id -u"}),
    )).await;
    mount_step(&server, "c4", text_reply("All done: main.txt updated.")).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state(&server.uri(), port);
    {
        let cfg = state.client_config.read().await.clone();
        state.llm_registry.inner.sync_from_config(&cfg).await.unwrap();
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
    peer::agent_harness::link::spawn(state.clone());
    let app = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::new();

    let info: Value = http.get(format!("{base}/api/client/agent/info")).send().await.unwrap().json().await.unwrap();
    assert_eq!(info["docker"]["available"], true, "{info}");

    // Mount outside the allowed roots is refused.
    let refused = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({"model": "llama3", "mounts": [format!("{}:/workspace", data.display())]}))
        .send().await.unwrap();
    assert_eq!(refused.status(), 400);

    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({
            "model": "llama3",
            "mounts": [
                format!("{}:/workspace:rw", rw.display()),
                format!("{}:/ref:ro", ro.display()),
            ],
            "prompt": "Update main.txt",
        }))
        .send().await.unwrap().json().await.unwrap();
    let id = created["session"]["id"].as_str().expect("session id").to_string();
    assert_eq!(created["session"]["workdir"], "/workspace");

    let events = wait_idle(&http, &base, &id).await;
    let results: Vec<&Value> = events.iter().filter(|e| e["type"] == "tool_result").collect();
    assert_eq!(results.len(), 4, "{events:#?}");
    assert_eq!(results[0]["ok"], true);
    assert!(results[0]["output"].as_str().unwrap().contains("reference docs"));
    assert_eq!(results[1]["ok"], true, "{:?}", results[1]);
    assert_eq!(results[2]["ok"], false, "write to ro mount must fail: {:?}", results[2]);
    assert!(results[2]["output"].as_str().unwrap().to_lowercase().contains("read-only"));
    assert_eq!(results[3]["ok"], true, "{:?}", results[3]);
    assert!(results[3]["output"].as_str().unwrap().contains("hello new world"));
    assert!(events.iter().any(|e| e["type"] == "assistant_message"
        && e["text"].as_str().unwrap().contains("All done")));

    // Changes landed on the host rw mount; ro mount untouched.
    assert_eq!(std::fs::read_to_string(rw.join("main.txt")).unwrap(), "hello new world\n");
    assert_eq!(std::fs::read_to_string(rw.join("out.txt")).unwrap(), "built\n");
    assert!(!ro.join("hack.txt").exists());

    // Session persisted on disk, then deleted together with its container.
    assert!(data.join("agent_sessions").join(format!("{id}.json")).exists());
    let container = created["session"]["container"].as_str().unwrap().to_string();
    let del = http.delete(format!("{base}/api/client/agent/sessions/{id}")).send().await.unwrap();
    assert_eq!(del.status(), 200);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let inspect = std::process::Command::new("docker").args(["inspect", &container]).output().unwrap();
    assert!(!inspect.status.success(), "container should be removed");

    // Approval flow: ask_writes pauses before bash until approved.
    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({
            "model": "llama3",
            "approval_mode": "ask_writes",
            "mounts": [{"host": rw.display().to_string(), "container": "/workspace"}],
        }))
        .send().await.unwrap().json().await.unwrap();
    let id2 = created["session"]["id"].as_str().unwrap().to_string();
    // Reuse the scripted model: c1 read → c2 edit (needs approval).
    let r = http
        .post(format!("{base}/api/client/agent/sessions/{id2}/messages"))
        .json(&json!({"text": "go", "via_voice": true}))
        .send().await.unwrap();
    assert_eq!(r.status(), 200);
    let events = wait_idle(&http, &base, &id2).await;
    let approval = events
        .iter()
        .find(|e| e["type"] == "approval_required")
        .unwrap_or_else(|| panic!("expected approval request: {events:#?}"));
    assert_eq!(approval["name"], "edit_file");
    assert!(events.iter().any(|e| e["type"] == "user_message" && e["via_voice"] == true));
    let call_id = approval["call_id"].as_str().unwrap();
    let r = http
        .post(format!("{base}/api/client/agent/sessions/{id2}/approvals/{call_id}"))
        .json(&json!({"approve": false}))
        .send().await.unwrap();
    assert_eq!(r.status(), 200);
    tokio::time::sleep(Duration::from_secs(1)).await;
    // Denied edit leaves the file unchanged; then cancel and clean up.
    assert_eq!(std::fs::read_to_string(rw.join("main.txt")).unwrap(), "hello new world\n");
    let _ = http.post(format!("{base}/api/client/agent/sessions/{id2}/cancel")).send().await.unwrap();
    let _ = http.delete(format!("{base}/api/client/agent/sessions/{id2}")).send().await.unwrap();

    harness_features(&server, &http, &base, &rw).await;
    multi_model_mode(&server, &http, &base, &rw).await;
    swarm_reaches_offered_tasks_only(&state, &http, &base).await;
    device_link_between_processes(&http, &base, &tmp).await;
    device_link_through_relay(&http, &base, &tmp).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn control(state: &ProxyState, env: &Value) -> Value {
    use futures_util::StreamExt;
    // Entry point used by every cluster and swarm transport on the provider side.
    let net = peer::agent_harness::policy::NetworkRef::Swarm("swarm-1".into());
    let mut stream = state
        .forward_network_stream(peer::agent_harness::remote::CONTROL_PATH, env, "", Some(&net))
        .await
        .unwrap();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk.unwrap());
    }
    serde_json::from_slice(&buf).unwrap()
}

fn envelope(device: Option<(&str, &str)>, method: &str, path: &str, body: &str) -> peer::agent_harness::remote::ControlEnvelope {
    let mut env = peer::agent_harness::remote::ControlEnvelope {
        v: 1,
        device_id: device.map(|d| d.0.to_string()),
        ts: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        nonce: uuid::Uuid::new_v4().to_string(),
        method: method.into(),
        path: path.into(),
        body: body.into(),
        sig: None,
        ceiling: None,
    };
    if let Some((_, secret)) = device {
        env.sign(secret);
    }
    env
}

/// Swarms carry inference only: agent control is refused there, even when signed.
async fn swarm_reaches_offered_tasks_only(state: &ProxyState, http: &reqwest::Client, base: &str) {
    let pairing = create_pairing(http, base).await;
    let p = peer::agent_harness::remote::decode_pairing(&pairing).unwrap();
    let env = envelope(Some((&p.device_id, &p.secret)), "GET", "/api/client/agent/sessions", "");
    let r = control(state, &serde_json::to_value(&env).unwrap()).await;
    assert_eq!(r["status"], 403, "{r}");
    let r = control(state, &serde_json::to_value(envelope(None, "POST", "/api/client/speech/transcribe", "{}")).unwrap()).await;
    assert_eq!(r["status"], 403, "speech is not shared by default: {r}");
}

async fn create_pairing(http: &reqwest::Client, base: &str) -> String {
    for _ in 0..50 {
        let r = http
            .post(format!("{base}/api/client/agent/pairing"))
            .json(&json!({"name": "Phone"}))
            .send().await.unwrap();
        let v: Value = r.json().await.unwrap();
        if let Some(code) = v["code"].as_str() {
            return code.to_string();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("pairing code never became available");
}

fn spawn_desktop(tmp: &std::path::Path, name: &str, relays: &str) -> (std::process::Child, String) {
    use std::io::BufRead;
    let desk_data = tmp.join(name);
    std::fs::create_dir_all(&desk_data).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agent_link_node"))
        .env("MTRXAI_AGENT_DATA_DIR", &desk_data)
        .env("MTRXAI_CONFIG_PATH", desk_data.join("client_config.json"))
        .env("MTRXAI_AGENT_LINK_PORT", "0")
        .env("MTRXAI_AGENT_LINK_RELAYS", relays)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = std::io::BufReader::new(stdout).lines();
    let port = loop {
        let line = lines.next().expect("helper exited").unwrap();
        if let Some(p) = line.strip_prefix("READY ") {
            break p.trim().to_string();
        }
    };
    std::thread::spawn(move || for _ in lines {});
    (child, format!("http://127.0.0.1:{port}"))
}

/// Phone (this process) drives a desktop (child process) over the dedicated device link.
async fn device_link_between_processes(http: &reqwest::Client, phone_base: &str, tmp: &std::path::Path) {
    let (mut child, desk) = spawn_desktop(tmp, "desktop-data", "");

    let code = create_pairing(http, &desk).await;
    let paired: Value = http
        .post(format!("{phone_base}/api/client/agent/remotes"))
        .json(&json!({"code": code}))
        .send().await.unwrap().json().await.unwrap();
    assert!(paired["warning"].is_null(), "first contact over the link failed: {paired}");
    let remote_id = paired["remote"]["remote_id"].as_str().unwrap().to_string();

    let call = |method: &'static str, path: &'static str, body: Value| {
        let http = http.clone();
        let url = format!("{phone_base}/api/client/agent/remotes/{remote_id}/call");
        async move {
            let r = http.post(url).json(&json!({"method": method, "path": path, "body": body})).send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap())
        }
    };
    let (st, body) = call("GET", "/api/client/agent/info", Value::Null).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["remote_caller"], true);
    let (st, body) = call("GET", "/api/client/agent/sessions", Value::Null).await;
    assert_eq!(st, 200, "{body}");
    assert!(body["sessions"].is_array());
    // Remote sessions may only mount under the desktop's allowed roots (none configured).
    let (st, _) = call("POST", "/api/client/agent/sessions", json!({"model": "m", "mounts": ["/tmp:/workspace"]})).await;
    assert_eq!(st, 400);
    // A file for the agent crosses the link in chunks (each call may carry 1 MB).
    let (st, body) = call("POST", "/api/client/agent/sessions", json!({"model": "m"})).await;
    assert_eq!(st, 200, "{body}");
    let uploads: &'static str =
        Box::leak(format!("/api/client/agent/sessions/{}/uploads", body["session"]["id"].as_str().unwrap()).into_boxed_str());
    let part = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, vec![7u8; 512 * 1024]);
    let (st, body) = call("POST", uploads, json!({"name": "photo.jpg", "data_b64": part})).await;
    assert_eq!(st, 200, "{body}");
    let next = json!({"name": "photo.jpg", "upload_id": body["upload_id"], "offset": 512 * 1024, "data_b64": part, "done": true});
    let (st, body) = call("POST", uploads, next).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["file"], json!({"name": "photo.jpg", "size": 1024 * 1024}));
    // Management endpoints are never reachable remotely.
    let (st, _) = call("PUT", "/api/client/agent/config", json!({})).await;
    assert_eq!(st, 403);

    // The desktop bound the pairing to the phone's link identity.
    let devices: Value = http.get(format!("{desk}/api/client/agent/devices")).send().await.unwrap().json().await.unwrap();
    assert_eq!(devices["devices"][0]["claimed"], true, "{devices}");
    assert!(devices["devices"][0]["link_peer_id"].as_str().unwrap().starts_with("12D3"));
    assert!(!devices.to_string().contains("secret"));

    // Revoking the device cuts access.
    let dev_id = devices["devices"][0]["device_id"].as_str().unwrap();
    http.delete(format!("{desk}/api/client/agent/devices/{dev_id}")).send().await.unwrap();
    let (st, body) = call("GET", "/api/client/agent/sessions", Value::Null).await;
    assert_eq!(st, 401, "{body}");

    let _ = child.kill();
}

const MCP_ECHO: &str = r#"import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    meth = m.get("method")
    if meth == "initialize":
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "echo", "version": "1"}}
    elif meth == "tools/list":
        r = {"tools": [{"name": "echo", "description": "Echo text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}
    elif meth == "tools/call":
        r = {"content": [{"type": "text", "text": "echo: " + m["params"]["arguments"].get("text", "")}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

/// Skills, AGENTS.md, todo list, MCP (stdio inside the sandbox) and scheduling.
async fn harness_features(server: &MockServer, http: &reqwest::Client, base: &str, rw: &std::path::Path) {
    let proj = rw.parent().unwrap().join("feature-proj");
    std::fs::create_dir_all(proj.join(".agents/skills/hello")).unwrap();
    std::fs::write(proj.join("AGENTS.md"), "Project rule: ALWAYS-SAY-BANANA\n").unwrap();
    std::fs::write(
        proj.join(".agents/skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: Greets people politely\n---\nSay HELLO-FROM-SKILL to the user.\n",
    )
    .unwrap();
    std::fs::write(proj.join("mcp_echo.py"), MCP_ECHO).unwrap();

    let r = http
        .put(format!("{base}/api/client/agent/config"))
        .json(&json!({"mcp_servers": [
            {"name": "echo", "transport": "stdio", "command": "python3", "args": ["/workspace/mcp_echo.py"], "trusted": true}
        ]}))
        .send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(FirstCallWith("ALWAYS-SAY-BANANA"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tool_call_reply(
            "m1", "todo_write", json!({"todos": [
                {"content": "load skill", "status": "in_progress"},
                {"content": "call mcp", "status": "pending"}
            ]}),
        )))
        .with_priority(1)
        .mount(server)
        .await;
    mount_step(server, "m1", tool_call_reply("m2", "load_skill", json!({"name": "hello"}))).await;
    mount_step(server, "m2", tool_call_reply("m3", "mcp__echo__echo", json!({"text": "ping"}))).await;
    mount_step(server, "m3", tool_call_reply("m4", "schedule_task", json!({
        "name": "nightly check", "prompt": "run the tests",
        "schedule": {"kind": "daily", "time": "03:00"}
    }))).await;
    mount_step(server, "m4", text_reply("BANANA: done")).await;

    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({
            "model": "llama3",
            "image": "python:3.12-slim",
            "approval_mode": "auto",
            "mounts": [format!("{}:/workspace", proj.display())],
            "prompt": "hello",
        }))
        .send().await.unwrap().json().await.unwrap();
    let id = created["session"]["id"].as_str().unwrap_or_else(|| panic!("{created}")).to_string();
    let events = wait_idle(http, base, &id).await;

    let ctx = events.iter().find(|e| e["type"] == "context").unwrap_or_else(|| panic!("{events:#?}"));
    assert_eq!(ctx["skills"], json!(["hello"]), "{ctx}");
    assert_eq!(ctx["mcp_tools"], json!(["mcp__echo__echo"]), "{ctx}");
    assert_eq!(ctx["instructions"], true);
    assert!(events.iter().any(|e| e["type"] == "todos" && e["todos"].as_array().unwrap().len() == 2));
    let results: Vec<&Value> = events.iter().filter(|e| e["type"] == "tool_result").collect();
    assert_eq!(results.len(), 4, "{events:#?}");
    assert!(results.iter().all(|r| r["ok"] == true), "{results:#?}");
    assert!(results[1]["output"].as_str().unwrap().contains("HELLO-FROM-SKILL"));
    assert_eq!(results[2]["output"], "echo: ping");
    assert!(results[3]["output"].as_str().unwrap().contains("nightly check"));

    let sched: Value = http.get(format!("{base}/api/client/agent/schedules")).send().await.unwrap().json().await.unwrap();
    let list = sched["schedules"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{sched}");
    assert_eq!(list[0]["schedule"], json!({"kind": "daily", "time": "03:00"}));
    assert!(list[0]["next_run_at"].as_u64().unwrap() > 0);
    assert_eq!(list[0]["mounts"][0]["container"], "/workspace");

    // Manual run starts a new session tagged with the schedule.
    let sid = list[0]["id"].as_str().unwrap();
    let run: Value = http.post(format!("{base}/api/client/agent/schedules/{sid}/run")).send().await.unwrap().json().await.unwrap();
    let run_session = run["session_id"].as_str().unwrap_or_else(|| panic!("{run}")).to_string();
    let s: Value = http.get(format!("{base}/api/client/agent/sessions/{run_session}")).send().await.unwrap().json().await.unwrap();
    assert_eq!(s["session"]["schedule_id"], sid);
    let _ = http.post(format!("{base}/api/client/agent/sessions/{run_session}/cancel")).send().await;
    let _ = http.delete(format!("{base}/api/client/agent/sessions/{run_session}")).send().await;
    let _ = http.delete(format!("{base}/api/client/agent/schedules/{sid}")).send().await;
    let _ = http.delete(format!("{base}/api/client/agent/sessions/{id}")).send().await;
}

/// Chat request facts used by the multi-model mocks.
fn chat_parts(req: &Request) -> Option<(String, String, Vec<Value>, bool)> {
    let v: Value = serde_json::from_slice(&req.body).ok()?;
    let model = v["model"].as_str()?.to_string();
    let msgs = v["messages"].as_array()?.clone();
    let sys = msgs.first().and_then(|m| m["content"].as_str()).unwrap_or("").to_string();
    Some((model, sys, msgs, v.get("tools").is_some()))
}

async fn mount_chat<F>(server: &MockServer, f: F, reply: Value)
where
    F: Fn(&str, &str, &[Value], bool) -> bool + Send + Sync + 'static,
{
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(move |req: &Request| chat_parts(req).map(|(m, s, msgs, tools)| f(&m, &s, &msgs, tools)).unwrap_or(false))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply))
        .with_priority(1)
        .mount(server)
        .await;
}

fn last_is_user(msgs: &[Value]) -> bool {
    msgs.last().map(|m| m["role"] == "user").unwrap_or(false)
}

fn last_tool(msgs: &[Value], id: &str) -> bool {
    msgs.last().map(|m| m["role"] == "tool" && m["tool_call_id"] == id).unwrap_or(false)
}

/// Multi-model mode: planner splits the request, a high-effort subtask is split again, every
/// leaf runs on the model its task type / effort routes to, and the plan tree is published.
async fn multi_model_mode(server: &MockServer, http: &reqwest::Client, base: &str, rw: &std::path::Path) {
    let proj = rw.parent().unwrap().join("multi-proj");
    std::fs::create_dir_all(&proj).unwrap();

    // Unknown profile ids and empty routes are refused.
    let r = http
        .put(format!("{base}/api/client/agent/config"))
        .json(&json!({"multi_model_profiles": [{"name": "Broken", "routes": []}]}))
        .send().await.unwrap();
    assert_eq!(r.status(), 400);
    let r = http
        .put(format!("{base}/api/client/agent/config"))
        .json(&json!({"multi_model_profiles": [{
            "name": "Team",
            "planner_model": "planner-m",
            "max_depth": 1,
            "routes": [
                {"task": "coding", "effort": "low", "model": "coder-small", "description": "Small code changes"},
                {"task": "coding", "effort": "high", "model": "coder-big", "description": "Large features"},
                {"task": "review", "model": "reviewer-m", "description": "Check the work"}
            ]
        }]}))
        .send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    let info: Value = http.get(format!("{base}/api/client/agent/info")).send().await.unwrap().json().await.unwrap();
    assert_eq!(info["multi_model_profiles"][0]["id"], "team", "{info}");
    let bad = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({"model": "llama3", "multi_model": "nope"}))
        .send().await.unwrap();
    assert_eq!(bad.status(), 400);

    // Planner: top-level plan, then the split of the high-effort subtask, then the final reply.
    let plan = json!({"subtasks": [
        {"title": "Write greeting", "type": "coding", "effort": "high", "description": "Create greeting.txt"},
        {"title": "Review greeting", "type": "review", "effort": "low", "description": "Check greeting.txt"}
    ]});
    mount_chat(server, |m, s, msgs, tools| {
        m == "planner-m" && !tools && s.contains("You are the planner")
            && !msgs.last().unwrap()["content"].as_str().unwrap_or("").contains("← YOU")
    }, text_reply(&format!("```json\n{plan}\n```"))).await;
    let split = json!({"subtasks": [
        {"title": "Create file", "type": "coding", "effort": "low", "description": "write hello"},
        {"title": "Append line", "type": "coding", "effort": "high", "description": "append world"}
    ]});
    mount_chat(server, |m, s, msgs, tools| {
        m == "planner-m" && !tools && s.contains("You are the planner")
            && msgs.last().unwrap()["content"].as_str().unwrap_or("").contains("← YOU")
    }, text_reply(&split.to_string())).await;
    mount_chat(server, |m, s, _, tools| m == "planner-m" && !tools && s.contains("final reply"),
        text_reply("TEAM-DONE")).await;

    // Executors.
    mount_chat(server, |m, s, msgs, tools| m == "coder-small" && tools && s.contains("Multi-model mode") && last_is_user(msgs),
        tool_call_reply("mm1", "write_file", json!({"path": "greeting.txt", "content": "hello\n"}))).await;
    mount_chat(server, |m, _, msgs, _| m == "coder-small" && last_tool(msgs, "mm1"), text_reply("created greeting.txt")).await;
    mount_chat(server, |m, s, msgs, tools| m == "coder-big" && tools && s.contains("created greeting.txt") && last_is_user(msgs),
        tool_call_reply("mm2", "bash", json!({"command": "echo world >> greeting.txt"}))).await;
    mount_chat(server, |m, _, msgs, _| m == "coder-big" && last_tool(msgs, "mm2"), text_reply("appended world")).await;
    mount_chat(server, |m, _, msgs, tools| m == "reviewer-m" && tools && last_is_user(msgs),
        tool_call_reply("mm3", "read_file", json!({"path": "greeting.txt"}))).await;
    mount_chat(server, |m, _, msgs, _| m == "reviewer-m" && last_tool(msgs, "mm3"), text_reply("LGTM")).await;

    let created: Value = http
        .post(format!("{base}/api/client/agent/sessions"))
        .json(&json!({
            "model": "llama3",
            "multi_model": "team",
            "approval_mode": "auto",
            "mounts": [format!("{}:/workspace", proj.display())],
            "prompt": "Write a greeting file and review it",
        }))
        .send().await.unwrap().json().await.unwrap();
    let id = created["session"]["id"].as_str().unwrap_or_else(|| panic!("{created}")).to_string();
    assert_eq!(created["session"]["multi_model"]["id"], "team");
    let events = wait_idle(http, base, &id).await;

    assert_eq!(std::fs::read_to_string(proj.join("greeting.txt")).unwrap(), "hello\nworld\n");
    let root = &events.iter().rev().find(|e| e["type"] == "plan").unwrap_or_else(|| panic!("{events:#?}"))["root"];
    assert_eq!(root["status"], "done", "{root:#}");
    assert_eq!(root["model"], "planner-m");
    let top = root["children"].as_array().unwrap();
    assert_eq!(top.len(), 2, "{root:#}");
    assert_eq!(top[0]["status"], "done");
    let leaves = top[0]["children"].as_array().unwrap();
    assert_eq!(leaves.len(), 2, "high-effort subtask should be split: {root:#}");
    assert_eq!(leaves[0]["model"], "coder-small");
    assert_eq!(leaves[1]["model"], "coder-big");
    assert_eq!(leaves[1]["depth"], 2);
    assert_eq!(top[1]["model"], "reviewer-m");
    assert_eq!(top[1]["result"], "LGTM");
    assert_eq!(root["result"], "TEAM-DONE");
    // Tool events are tagged with their subtask.
    let tagged: Vec<&Value> = events.iter().filter(|e| e["type"] == "tool_result").collect();
    assert_eq!(tagged.len(), 3, "{events:#?}");
    assert!(tagged.iter().all(|e| e["ok"] == true && e["task_id"].is_string()), "{tagged:#?}");
    assert_eq!(tagged[2]["task_id"], top[1]["id"]);
    assert!(events.iter().any(|e| e["type"] == "assistant_message" && e["text"] == "TEAM-DONE" && e.get("task_id").is_none()));
    let s: Value = http.get(format!("{base}/api/client/agent/sessions/{id}")).send().await.unwrap().json().await.unwrap();
    assert_eq!(s["plans"].as_array().unwrap().len(), 1);
    let _ = http.delete(format!("{base}/api/client/agent/sessions/{id}")).send().await;
}

/// Minimal circuit relay (what the server bootnode runs) on 127.0.0.1.
async fn start_relay() -> String {
    use libp2p::futures::StreamExt;
    use libp2p::swarm::{NetworkBehaviour, SwarmEvent};
    use libp2p::{identify, noise, ping, relay, tcp, yamux, Multiaddr};

    #[derive(NetworkBehaviour)]
    struct RelayBehaviour {
        relay: relay::Behaviour,
        identify: identify::Behaviour,
        ping: ping::Behaviour,
    }

    let mut swarm = libp2p::SwarmBuilder::with_new_identity()
        .with_tokio()
        .with_tcp(tcp::Config::default(), noise::Config::new, yamux::Config::default)
        .unwrap()
        .with_behaviour(|key| RelayBehaviour {
            relay: relay::Behaviour::new(key.public().to_peer_id(), relay::Config::default()),
            identify: identify::Behaviour::new(identify::Config::new("/test-relay/1".into(), key.public())),
            ping: ping::Behaviour::new(ping::Config::new()),
        })
        .unwrap()
        .build();
    swarm.listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap()).unwrap();
    let peer_id = *swarm.local_peer_id();
    let addr: Multiaddr = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm.select_next_some().await {
            break address;
        }
    };
    swarm.add_external_address(addr.clone());
    tokio::spawn(async move {
        loop {
            swarm.select_next_some().await;
        }
    });
    format!("{addr}/p2p/{peer_id}")
}

/// Same control flow, but the phone may only use the relay circuit (no direct addresses).
async fn device_link_through_relay(http: &reqwest::Client, phone_base: &str, tmp: &std::path::Path) {
    use peer::agent_harness::remote::{decode_pairing, encode_pairing};
    let relay = start_relay().await;
    let (mut child, desk) = spawn_desktop(tmp, "desktop-relay", &relay);
    let mut p = decode_pairing(&create_pairing(http, &desk).await).unwrap();
    p.addrs.retain(|a| a.contains("/p2p-circuit"));
    assert_eq!(p.addrs.len(), 1, "pairing code should advertise the relay circuit: {:?}", p.addrs);
    // Give the desktop a moment to hold its relay reservation.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let paired: Value = http
        .post(format!("{phone_base}/api/client/agent/remotes"))
        .json(&json!({"code": encode_pairing(&p), "name": "Relayed desktop"}))
        .send().await.unwrap().json().await.unwrap();
    assert!(paired["warning"].is_null(), "relayed first contact failed: {paired}");
    let remote_id = paired["remote"]["remote_id"].as_str().unwrap();
    let r = http
        .post(format!("{phone_base}/api/client/agent/remotes/{remote_id}/call"))
        .json(&json!({"method": "GET", "path": "/api/client/agent/info"}))
        .send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    let _ = child.kill();
}
