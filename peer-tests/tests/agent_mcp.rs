//! MCP servers set up once for the peer: used in Chat as the settings say, chosen per project for
//! agents, and asking the user first unless they are told not to. One server is a program (`stdio`),
//! the other a web address.

#![cfg(unix)]

mod common;

use futures_util::StreamExt;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MCP_ECHO: &str = r#"import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    meth = m.get("method")
    if meth == "tools/list":
        r = {"tools": [{"name": "echo", "description": "Echo text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]}
    elif meth == "tools/call":
        r = {"content": [{"type": "text", "text": "echo: " + m["params"]["arguments"].get("text", "")}]}
    else:
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

/// Tool calls the model makes next; without any it answers "done".
#[derive(Clone, Default)]
struct Model {
    steps: Arc<std::sync::Mutex<VecDeque<Vec<(String, Value)>>>>,
    seen: Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Model {
    fn next(&self, calls: &[(&str, Value)]) {
        self.steps.lock().unwrap().push_back(calls.iter().map(|(n, a)| (n.to_string(), a.clone())).collect());
    }

    fn last(&self) -> Value {
        self.seen.lock().unwrap().last().unwrap().clone()
    }

    fn offered(&self) -> Vec<String> {
        let tools = self.last()["tools"].as_array().cloned().unwrap_or_default();
        let names = tools.iter().filter_map(|t| t["function"]["name"].as_str());
        names.filter(|n| n.starts_with("mcp__") && !n.starts_with("mcp__mtrxai__")).map(str::to_string).collect()
    }
}

impl Respond for Model {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let body: Value = req.body_json().unwrap();
        self.seen.lock().unwrap().push(body);
        let calls = self.steps.lock().unwrap().pop_front().unwrap_or_default();
        let text = if calls.is_empty() { "done" } else { "" };
        if req.url.path() == "/api/chat" {
            let calls: Vec<Value> = calls.iter().map(|(n, a)| json!({"function": {"name": n, "arguments": a}})).collect();
            let mut said = json!({"role": "assistant", "content": text});
            if !calls.is_empty() {
                said["tool_calls"] = json!(calls);
            }
            let lines = [json!({"message": said, "done": false}), json!({"message": {"role": "assistant", "content": ""}, "done": true})];
            return ResponseTemplate::new(200)
                .set_body_raw(lines.map(|l| format!("{l}\n")).concat(), "application/x-ndjson");
        }
        let calls: Vec<Value> = calls
            .iter()
            .map(|(n, a)| json!({"id": uuid::Uuid::new_v4().to_string(), "type": "function", "function": {"name": n, "arguments": a.to_string()}}))
            .collect();
        let mut message = json!({"role": "assistant", "content": text});
        if !calls.is_empty() {
            message["tool_calls"] = json!(calls);
        }
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "object": "chat.completion", "model": "llama3",
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
        }))
    }
}

async fn web_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(|r: &Request| {
            let m: Value = r.body_json().unwrap();
            if r.headers.get("authorization").is_none_or(|v| v != "Bearer t0ken") {
                return ResponseTemplate::new(401).set_body_string("who are you?");
            }
            let result = match m["method"].as_str().unwrap() {
                "tools/list" => json!({"tools": [{"name": "lookup", "description": "Look up", "inputSchema": {"type": "object"}}]}),
                "tools/call" => json!({"content": [{"type": "text", "text": "found it"}]}),
                _ => json!({"protocolVersion": "2025-06-18"}),
            };
            ResponseTemplate::new(200).set_body_json(json!({"jsonrpc": "2.0", "id": m["id"], "result": result}))
        })
        .mount(&server)
        .await;
    server
}

struct Client {
    base: String,
    http: reqwest::Client,
    model: Model,
}

/// A reply of the Chat page, read line by line.
struct Reply {
    body: futures_util::stream::BoxStream<'static, reqwest::Result<axum::body::Bytes>>,
    buf: String,
    text: String,
}

impl Reply {
    /// Next `mcp` line; `None` at the end.
    async fn event(&mut self) -> Option<Value> {
        loop {
            while let Some(i) = self.buf.find('\n') {
                let v: Value = serde_json::from_str(&self.buf[..i]).unwrap();
                self.buf.drain(..=i);
                assert!(v.get("error").is_none(), "{v}");
                self.text.push_str(v["message"]["content"].as_str().unwrap_or(""));
                if let Some(e) = v.get("mcp") {
                    return Some(e.clone());
                }
            }
            let chunk = tokio::time::timeout(Duration::from_secs(30), self.body.next()).await.expect("the reply hangs")?;
            self.buf.push_str(std::str::from_utf8(&chunk.unwrap()).unwrap());
        }
    }

    async fn states(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(e) = self.event().await {
            out.push(e["state"].as_str().unwrap().to_string());
        }
        out
    }
}

impl Client {
    async fn call(&self, verb: &str, at: &str, body: Value) -> (u16, Value) {
        let r = self.http.request(verb.parse().unwrap(), format!("{}{at}", self.base)).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    async fn ok(&self, verb: &str, at: &str, body: Value) -> Value {
        let (status, v) = self.call(verb, at, body).await;
        assert_eq!(status, 200, "{verb} {at}: {v}");
        v
    }

    async fn servers(&self, list: Value) {
        self.ok("PUT", "/agent/config", json!({"mcp_servers": list})).await;
    }

    async fn chat(&self) -> Reply {
        let body = json!({"model": "llama3", "stream": true, "mcp": true, "messages": [{"role": "user", "content": "go"}]});
        let r = self.http.post(format!("{}/chat", self.base)).json(&body).send().await.unwrap();
        assert_eq!(r.status(), 200);
        Reply { body: r.bytes_stream().boxed(), buf: String::new(), text: String::new() }
    }

    /// Start a session, send "go" and return its id.
    async fn session(&self, mut body: Value) -> String {
        body["prompt"] = json!("go");
        self.ok("POST", "/agent/sessions", body).await["session"]["id"].as_str().unwrap().to_string()
    }

    /// Wait until the run asks (then the request) or ends (then null).
    async fn asked_or_done(&self, id: &str, after: u64) -> Value {
        for _ in 0..300 {
            let v = self.ok("GET", &format!("/agent/sessions/{id}/events?after={after}"), json!({})).await;
            let ev = v["events"].as_array().unwrap();
            if let Some(a) = ev.iter().find(|e| e["type"] == "approval_required") {
                if v["status"] == "waiting_approval" {
                    return a.clone();
                }
            }
            if ev.iter().any(|e| e["status"] == "idle") {
                return Value::Null;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the session hangs");
    }

    async fn answer(&self, id: &str, ask: &Value, body: Value) {
        self.ok("POST", &format!("/agent/sessions/{id}/approvals/{}", ask["call_id"].as_str().unwrap()), body).await;
    }
}

async fn start(data: &std::path::Path, llm: &MockServer, model: Model) -> Client {
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let config = json!({"default_execution": "host", "default_model": "llama3"});
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(llm)
        .await;
    Mock::given(method("POST")).respond_with(model.clone()).mount(llm).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (cmd, _) = mpsc::channel(1);
    let (events, rooms, swarms) = common::test_notify_channels();
    let config = ClientConfig {
        setup_complete: true,
        llm_servers: vec![LlmServerEntry {
            id: "s1".into(),
            kind: "ollama".into(),
            url: llm.uri(),
            label: None,
            attached: true,
            order: 0,
            source: "test".into(),
            api_type: None,
            models: Vec::new(),
            advertise_to_cluster: true,
        }],
        ..Default::default()
    };
    let state = ProxyState::new(
        Arc::new(Mutex::new(common::test_app_state(cmd))),
        Arc::new(RwLock::new(config.clone())),
        "127.0.0.1:8080".into(),
        port,
        "127.0.0.1".into(),
        events,
        rooms,
        swarms,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &config,
    );
    state.llm_registry.inner.sync_from_config(&config).await.unwrap();
    let catalog = state.llm_registry.inner.rebuild_catalog(peer::ollama_client::gpu_probe_mode()).await.unwrap();
    {
        let mut app = state.shared_state.lock().await;
        app.local_models = catalog.model_names.clone();
        app.local_models_full = catalog.models.clone();
    }
    let routes = peer::api::router(state.clone())
        .merge(peer::agent_harness::api::router(state.clone()))
        .merge(proxy_router(state));
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    Client {
        base: format!("http://127.0.0.1:{port}/api/client"),
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
        model,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn servers_are_global_in_chat_and_chosen_in_projects() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-mcp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(tmp.join("app")).unwrap();
    let data = std::fs::canonicalize(&tmp).unwrap();
    let llm = MockServer::start().await;
    let web = web_server().await;
    let c = start(&data, &llm, Model::default()).await;

    let echo = json!({"name": "echo", "transport": "stdio", "command": "python3", "args": ["-c", MCP_ECHO]});
    let docs = json!({"name": "docs", "transport": "http", "url": format!("{}/mcp", web.uri()), "headers": {"Authorization": "Bearer t0ken"}});
    let with = |s: &Value, k: &str, v: Value| {
        let mut s = s.clone();
        s[k] = v;
        s
    };

    // The "Test" button lists the tools, or says what is wrong, without saving anything.
    let v = c.ok("POST", "/agent/mcp/test", echo.clone()).await;
    assert_eq!(v["tools"], json!([{"name": "echo", "description": "Echo text"}]));
    let (status, v) = c.call("POST", "/agent/mcp/test", with(&docs, "headers", json!({}))).await;
    assert!(status == 400 && v["error"].as_str().unwrap().contains("401"), "{v}");
    c.chat().await.states().await;
    assert!(c.model.offered().is_empty());

    in_chat(&c, &echo, &docs, &with).await;
    in_projects(&c, &data, &echo, &docs, &with).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn in_chat(c: &Client, echo: &Value, docs: &Value, with: &impl Fn(&Value, &str, Value) -> Value) {
    let ping = ("mcp__echo__echo", json!({"text": "ping"}));
    let trusted_docs = with(docs, "trusted", json!(true));
    c.servers(json!([echo, trusted_docs])).await;

    // A server that asks waits for the answer; one that does not runs at once.
    c.model.next(&[ping.clone(), ("mcp__docs__lookup", json!({}))]);
    let mut r = c.chat().await;
    let ask = r.event().await.unwrap();
    assert_eq!((&ask["state"], &ask["server"], &ask["tool"], &ask["arguments"]), (&json!("approval"), &json!("echo"), &json!("echo"), &json!({"text": "ping"})));
    assert_eq!(c.model.offered(), ["mcp__echo__echo", "mcp__docs__lookup"]);
    let at = format!("/chat/approvals/{}", ask["approval"].as_str().unwrap());
    c.ok("POST", &at, json!({"approve": true})).await;
    assert_eq!(r.event().await.unwrap()["state"], "running");
    let done = r.event().await.unwrap();
    assert_eq!((&done["state"], &done["output"]), (&json!("done"), &json!("echo: ping")));
    assert_eq!(r.states().await, ["running", "done"]);
    assert_eq!(r.text, "done");
    let sent = c.model.last();
    let msgs = sent["messages"].as_array().unwrap();
    assert_eq!(msgs[msgs.len() - 2]["content"], "echo: ping");
    assert_eq!(msgs[msgs.len() - 1]["content"], "found it");
    assert_eq!(c.call("POST", &at, json!({"approve": true})).await.0, 404, "answered once");

    // Declined: the server gets nothing.
    c.model.next(&[ping.clone()]);
    let mut r = c.chat().await;
    let ask = r.event().await.unwrap();
    c.ok("POST", &format!("/chat/approvals/{}", ask["approval"].as_str().unwrap()), json!({"approve": false})).await;
    assert_eq!(r.states().await, ["declined"]);
    assert!(c.model.last()["messages"].to_string().contains("declined"));

    // "Allow for this reply" lasts one reply.
    c.model.next(&[ping.clone()]);
    c.model.next(&[ping.clone()]);
    c.model.next(&[]);
    c.model.next(&[ping.clone()]);
    let mut r = c.chat().await;
    let ask = r.event().await.unwrap();
    c.ok("POST", &format!("/chat/approvals/{}", ask["approval"].as_str().unwrap()), json!({"approve": true, "always": true})).await;
    assert_eq!(r.states().await, ["running", "done", "running", "done"]);
    let mut r = c.chat().await;
    let ask = r.event().await.unwrap();
    assert_eq!(ask["state"], "approval");

    // Stopping the reply takes the question back.
    drop(r);
    let at = format!("/chat/approvals/{}", ask["approval"].as_str().unwrap());
    let mut gone = false;
    for _ in 0..50 {
        gone = c.call("POST", &at, json!({"approve": false})).await.0 == 404;
        if gone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone);

    // Switched off, or unreachable: the rest works and the page is told.
    c.servers(json!([with(echo, "enabled", json!(false)), with(&trusted_docs, "headers", json!({}))])).await;
    let mut r = c.chat().await;
    let e = r.event().await.unwrap();
    assert_eq!((&e["state"], &e["server"]), (&json!("unavailable"), &json!("docs")));
    assert_eq!(r.states().await, Vec::<String>::new());
    assert_eq!(r.text, "done");
    assert!(c.model.offered().is_empty());
}

async fn in_projects(c: &Client, data: &std::path::Path, echo: &Value, docs: &Value, with: &impl Fn(&Value, &str, Value) -> Value) {
    let ping = ("mcp__echo__echo", json!({"text": "ping"}));
    let mounts = json!([{"host": data.join("app"), "container": "/workspace", "mode": "rw"}]);
    c.servers(json!([echo, with(docs, "trusted", json!(true))])).await;
    let project = |servers: Value| json!({"name": "P", "mounts": mounts, "approval_mode": "auto", "mcp_servers": servers});
    let session = json!({"mounts": mounts, "approval_mode": "auto", "project": "p1"});

    // A project without a choice uses all of them, then only those it names.
    c.ok("PUT", "/agent/projects/p1", project(Value::Null)).await;
    let id = c.session(session.clone()).await;
    assert!(c.asked_or_done(&id, 0).await.is_null());
    assert_eq!(c.model.offered(), ["mcp__echo__echo", "mcp__docs__lookup"]);
    let v = c.ok("PUT", "/agent/projects/p1", project(json!(["echo"]))).await;
    assert_eq!(v["projects"][0]["mcp_servers"], json!(["echo"]));
    c.model.next(&[ping.clone(), ping.clone()]);
    c.model.next(&[]);
    let id = c.session(session.clone()).await;

    // It asks also where everything else runs without asking, once for the session if so answered.
    let ask = c.asked_or_done(&id, 0).await;
    assert_eq!(ask["name"], "mcp__echo__echo", "{ask}");
    assert_eq!(c.model.offered(), ["mcp__echo__echo"]);
    c.answer(&id, &ask, json!({"approve": true, "always": true})).await;
    assert!(c.asked_or_done(&id, ask["seq"].as_u64().unwrap()).await.is_null());
    assert!(c.model.last()["messages"].to_string().contains("echo: ping"));

    // For the MCP server only: the session's own approvals stay as they were.
    c.ok("PUT", "/agent/projects/p2", json!({"name": "None", "mounts": mounts, "mcp_servers": []})).await;
    let id = c.session(json!({"mounts": mounts, "approval_mode": "ask_writes", "project": "p2"})).await;
    assert!(c.asked_or_done(&id, 0).await.is_null());
    assert!(c.model.offered().is_empty());
    c.model.next(&[ping.clone()]);
    let id = c.session(json!({"mounts": mounts, "approval_mode": "ask_writes", "project": "p1"})).await;
    let ask = c.asked_or_done(&id, 0).await;
    c.answer(&id, &ask, json!({"approve": true, "always": true})).await;
    assert!(c.asked_or_done(&id, ask["seq"].as_u64().unwrap()).await.is_null());
    assert_eq!(c.ok("GET", &format!("/agent/sessions/{id}"), json!({})).await["session"]["approval_mode"], "ask_writes");

    // The flag of the settings counts at once, also for a session that is connected already.
    c.model.next(&[]);
    let id = c.session(session).await;
    c.asked_or_done(&id, 0).await;
    let seq = c.ok("GET", &format!("/agent/sessions/{id}"), json!({})).await["last_seq"].as_u64().unwrap();
    c.servers(json!([with(echo, "trusted", json!(true))])).await;
    c.model.next(&[ping]);
    c.ok("POST", &format!("/agent/sessions/{id}/messages"), json!({"text": "again"})).await;
    assert!(c.asked_or_done(&id, seq).await.is_null());
    assert!(c.model.last()["messages"].to_string().contains("echo: ping"));
}
