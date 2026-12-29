//! What agents keep between sessions. User preferences in the project folder: what the tools write
//! there, who may use them, and that later sessions get them, as plain text or with embeddings.
//! Memory of the project and of single agents: who gets which, and when it goes away. A scripted
//! model drives sessions on this machine and, when Docker is available, in a container.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const IMAGE: &str = "alpine:3.20";

fn proxy_state(server_uri: &str, port: u16) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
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
    ProxyState::new(
        Arc::new(Mutex::new(test_app_state(proxy_cmd_tx))),
        Arc::new(RwLock::new(client_config.clone())),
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
        let next = self.steps.lock().unwrap().pop_front();
        let message = next.unwrap_or_else(|| json!({"role": "assistant", "content": "done"}));
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "object": "chat.completion", "model": "llama3",
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
        }))
    }
}

/// Stand-in for an embedding model: texts on one topic are close even without a common word.
#[derive(Clone, Default)]
struct Embedder {
    texts: Arc<std::sync::Mutex<Vec<String>>>,
    broken: Arc<AtomicBool>,
}

impl Respond for Embedder {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        if self.broken.load(Ordering::SeqCst) {
            return ResponseTemplate::new(500);
        }
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        let texts: Vec<String> = serde_json::from_value(body["input"].clone()).unwrap();
        let topic = |t: &str, words: &[&str]| if words.iter().any(|w| t.to_lowercase().contains(w)) { 1.0 } else { 0.05 };
        let data: Vec<Value> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| json!({"index": i, "embedding": [
                topic(t, &["tabs", "whitespace"]), topic(t, &["italian", "language"]), topic(t, &["commit"]),
            ]}))
            .collect();
        self.texts.lock().unwrap().extend(texts);
        ResponseTemplate::new(200).set_body_json(json!({"object": "list", "data": data}))
    }
}

struct Client {
    base: String,
    http: reqwest::Client,
    script: Script,
    calls: AtomicUsize,
}

impl Client {
    async fn post(&self, path: &str, body: Value) -> Value {
        let r = self.http.post(format!("{}{path}", self.base)).json(&body).send().await.unwrap();
        let status = r.status();
        let v: Value = r.json().await.unwrap();
        assert!(status.is_success(), "{v}");
        v
    }

    async fn create(&self, body: Value) -> String {
        self.post("/sessions", body).await["session"]["id"].as_str().unwrap().to_string()
    }

    async fn events(&self, id: &str) -> Vec<Value> {
        let r = self.http.get(format!("{}/sessions/{id}/events", self.base)).send().await.unwrap();
        r.json::<Value>().await.unwrap()["events"].as_array().unwrap().clone()
    }

    async fn delete(&self, path: &str) {
        let r = self.http.delete(format!("{}{path}", self.base)).send().await.unwrap();
        assert!(r.status().is_success(), "{path}");
    }

    /// Start a scheduled task now and wait for the run to end; returns its session.
    async fn run_schedule(&self, id: &str) -> String {
        let r = self.post(&format!("/schedules/{id}/run"), json!({})).await;
        let session = r["session_id"].as_str().unwrap().to_string();
        for _ in 0..600 {
            if self.events(&session).await.iter().any(|e| e["status"] == "idle") {
                return session;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("run did not finish: {:#?}", self.events(&session).await);
    }

    /// Have the model make these calls; returns their results, giving `approve` to every request.
    async fn run(&self, id: &str, calls: &[(&str, Value)], approve: bool) -> Vec<Value> {
        {
            let mut steps = self.script.steps.lock().unwrap();
            for (name, args) in calls {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                steps.push_back(json!({
                    "role": "assistant", "content": "",
                    "tool_calls": [{"id": format!("c{n}"), "type": "function",
                                    "function": {"name": name, "arguments": args.to_string()}}]
                }));
            }
            steps.push_back(json!({"role": "assistant", "content": "done"}));
        }
        let seq = |e: &Value| e["seq"].as_u64().unwrap();
        let before = self.events(id).await.last().map_or(0, seq);
        self.post(&format!("/sessions/{id}/messages"), json!({"text": "go"})).await;
        let mut answered = before;
        for _ in 0..1200 {
            let new: Vec<Value> = self.events(id).await.into_iter().filter(|e| seq(e) > before).collect();
            if let Some(ask) = new.iter().find(|e| e["type"] == "approval_required" && seq(e) > answered) {
                answered = seq(ask);
                let path = format!("/sessions/{id}/approvals/{}", ask["call_id"].as_str().unwrap());
                self.post(&path, json!({"approve": approve, "challenge": ask["challenge"]})).await;
            }
            if new.iter().any(|e| e["status"] == "idle") {
                let results: Vec<Value> = new.into_iter().filter(|e| e["type"] == "tool_result").collect();
                assert_eq!(results.len(), calls.len(), "{results:#?}");
                return results;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("session did not finish: {:#?}", self.events(id).await);
    }

    fn last_request(&self) -> Value {
        self.script.seen.lock().unwrap().last().unwrap().clone()
    }

    fn system_prompt(&self) -> String {
        self.last_request()["messages"][0]["content"].as_str().unwrap().to_string()
    }
}

fn out(v: &Value) -> &str {
    v["output"].as_str().unwrap()
}

fn read(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn docker_available() -> bool {
    std::process::Command::new("docker").arg("info").output().map(|o| o.status.success()).unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn preferences_stay_in_the_project() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-prefs-{}", uuid::Uuid::new_v4()));
    let (data, app, other) = (tmp.join("data"), tmp.join("projects/app"), tmp.join("projects/other"));
    for d in [&data, &app, &other] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let config = json!({
        "default_execution": "host", "default_model": "llama3", "default_image": IMAGE, "default_network": "none",
        // The protection needs a recent kernel and has its own tests.
        "protect_computer": false,
    });
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();

    let server = MockServer::start().await;
    let (script, embedder) = (Script::default(), Embedder::default());
    let tags = json!({"models": [{"name": "llama3"}, {"name": "nomic-embed-text"}]});
    let tags = ResponseTemplate::new(200).set_body_json(tags);
    Mock::given(method("GET")).and(path("/api/tags")).respond_with(tags).mount(&server).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(script.clone()).mount(&server).await;
    Mock::given(method("POST")).and(path("/v1/embeddings")).respond_with(embedder.clone()).mount(&server).await;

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
        script,
        calls: Default::default(),
    };
    let (texts, vectors) = (app.join(".mtrxai/preferences.json"), app.join(".mtrxai/preferences.vectors.json"));
    let save = |text: &str| ("save_preference", json!({"text": text}));
    let find = |query: &str| ("read_preferences", json!({"query": query}));

    // Saving asks like any other write; declined, nothing is stored.
    let id = c.create(json!({"mounts": [app], "approval_mode": "ask_writes"})).await;
    let r = c.run(&id, &[save("Indent with tabs")], false).await;
    assert!(!r[0]["ok"].as_bool().unwrap() && !texts.exists(), "{r:#?}");

    // Approved: text and vectors are in the project, out of its commits.
    let r = c.run(&id, &[
        save("Indent with\ntabs"),
        save("Answer in Italian"),
        save("One commit per fix"),
        save("indent with TABS"),
        find("tab indentation"),
        find("whitespace style"),
    ], true).await;
    assert!(r.iter().all(|r| r["ok"] == true), "{r:#?}");
    assert!(out(&r[3]).contains("Already saved"), "{r:#?}");
    // Embeddings are off by default: words are compared and no vectors are made or stored.
    assert!(out(&r[4]).contains("similar words"), "{r:#?}");
    assert!(out(&r[4]).lines().nth(1).unwrap().ends_with("Indent with tabs"), "{r:#?}");
    let saved = read(&texts);
    assert_eq!(saved["preferences"].as_array().unwrap().len(), 3, "{saved:#}");
    assert!(!vectors.exists() && embedder.texts.lock().unwrap().is_empty());

    // Switched on: the same texts are found by meaning.
    let url = format!("{}/config", c.base);
    let set = |on: bool| c.http.put(&url).json(&json!({"preference_embeddings": on})).send();
    assert!(set(true).await.unwrap().status().is_success());
    let r = c.run(&id, &[find("whitespace style"), find("whitespace style")], true).await;
    assert!(out(&r[1]).contains("(by meaning)"), "{r:#?}");
    assert!(out(&r[1]).lines().nth(1).unwrap().ends_with("Indent with tabs"), "{r:#?}");
    let index = read(&vectors);
    assert_eq!(index["model"], "nomic-embed-text");
    assert_eq!(index["vectors"].as_object().unwrap().len(), 3, "{index:#}");
    assert_eq!(std::fs::read_to_string(app.join(".mtrxai/.gitignore")).unwrap(), "*\n");
    // Stored vectors are used again.
    let sent = embedder.texts.lock().unwrap().iter().filter(|t| *t == "Answer in Italian").count();
    assert_eq!(sent, 1);

    // A new session of the project knows them; one of another project does not.
    let next = c.create(json!({"mounts": [app], "approval_mode": "auto"})).await;
    c.run(&next, &[], true).await;
    assert!(c.system_prompt().contains("Answer in Italian"), "{}", c.system_prompt());
    let elsewhere = c.create(json!({"mounts": [other], "approval_mode": "auto"})).await;
    c.run(&elsewhere, &[], true).await;
    assert!(!c.system_prompt().contains("Answer in Italian") && !other.join(".mtrxai").exists());

    // Replacing, forgetting, and an entry the user wrote by hand.
    let id_of = |v: &Value, n: usize| v["preferences"][n]["id"].as_str().unwrap().to_string();
    let r = c.run(&next, &[
        ("save_preference", json!({"id": id_of(&saved, 0), "text": "Indent with 2 spaces, no tabs"})),
        ("delete_preference", json!({"id": id_of(&saved, 2)})),
        ("delete_preference", json!({"id": "nope"})),
        save(&"x".repeat(501)),
    ], true).await;
    let ok: Vec<bool> = r.iter().map(|r| r["ok"].as_bool().unwrap()).collect();
    assert_eq!(ok, [true, true, false, false], "{r:#?}");
    let mut edited = read(&texts);
    edited["preferences"].as_array_mut().unwrap().push(json!({"text": "Keep commit titles short"}));
    std::fs::write(&texts, edited.to_string()).unwrap();
    let r = c.run(&next, &[find("commit"), ("read_preferences", json!({}))], true).await;
    assert!(out(&r[0]).lines().nth(1).unwrap().contains("Keep commit titles short"), "{r:#?}");
    assert_eq!(out(&r[1]).lines().count(), 3, "{r:#?}");
    assert_eq!(read(&vectors)["vectors"].as_object().unwrap().len(), 3);

    // The model fails: similar words still work and its vectors are kept.
    embedder.broken.store(true, Ordering::SeqCst);
    let before = read(&vectors);
    let r = c.run(&next, &[find("indentation")], true).await;
    assert!(out(&r[0]).contains("similar words"), "{r:#?}");
    assert!(out(&r[0]).lines().nth(1).unwrap().contains("2 spaces"), "{r:#?}");
    assert_eq!(read(&vectors), before);

    // No embedding model at all: the same.
    state.shared_state.lock().await.local_models_full.retain(|m| m["name"] == "llama3");
    let r = c.run(&next, &[find("indentation")], true).await;
    assert!(out(&r[0]).contains("similar words"), "{r:#?}");
    assert_eq!(read(&vectors), before);
    assert!(set(false).await.unwrap().status().is_success());

    // Many preferences: only those close to the request are given up front.
    let many: Vec<Value> = (0..200)
        .map(|n| json!({"text": format!("Rule {n}: {}", if n == 150 { "go slowly" } else { "something quite unrelated to it" })}))
        .collect();
    std::fs::write(&texts, json!({"preferences": many}).to_string()).unwrap();
    c.run(&next, &[], true).await;
    let prompt = c.system_prompt();
    assert!(prompt.contains("out of 200") && prompt.contains("Rule 150: go slowly"), "{prompt}");
    let r = c.run(&next, &[save("One too many")], true).await;
    assert!(!r[0]["ok"].as_bool().unwrap(), "{r:#?}");

    // A file that cannot be understood is reported and left alone.
    std::fs::write(&texts, "{ my notes").unwrap();
    let r = c.run(&next, &[save("Anything")], true).await;
    assert!(out(&r[0]).contains("not valid"), "{r:#?}");
    assert_eq!(std::fs::read_to_string(&texts).unwrap(), "{ my notes");
    std::fs::write(&texts, json!({"preferences": [{"text": "Answer in Italian"}]}).to_string()).unwrap();

    // Read-only folder or session: preferences are used but cannot be changed.
    let offered = |c: &Client| c.last_request()["tools"].to_string();
    for body in [
        json!({"mounts": [format!("{}:/workspace:ro", app.display())], "approval_mode": "auto"}),
        json!({"mounts": [app], "approval_mode": "read_only"}),
    ] {
        let id = c.create(body).await;
        let r = c.run(&id, &[find("language"), save("No")], true).await;
        assert!(out(&r[0]).contains("Answer in Italian") && r[1]["ok"] == false, "{r:#?}");
        assert!(offered(&c).contains("read_preferences") && !offered(&c).contains("save_preference"));
    }

    // Without a folder there is no project to keep them in.
    let id = c.create(json!({"approval_mode": "auto"})).await;
    let r = c.run(&id, &[save("Lost")], true).await;
    assert!(out(&r[0]).contains("no folder"), "{r:#?}");
    assert!(!offered(&c).contains("read_preferences"));

    if docker_available() {
        let id = c.create(json!({"mounts": [app], "execution": "container", "approval_mode": "auto"})).await;
        let r = c.run(&id, &[save("Explain briefly"), find("brief")], true).await;
        assert!(out(&r[1]).lines().nth(1).unwrap().contains("Explain briefly"), "{r:#?}");
        assert_eq!(read(&texts)["preferences"].as_array().unwrap().len(), 2);
        c.http.delete(format!("{}/sessions/{id}", c.base)).send().await.unwrap();
    } else {
        eprintln!("skipping the container part: docker not available");
    }
    memory_of_projects_and_agents(&c, &app, &other, &data).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn memory_of_projects_and_agents(c: &Client, app: &Path, other: &Path, data: &Path) {
    let save = |scope: &str, text: &str| ("save_memory", json!({"scope": scope, "text": text}));
    let project_file = app.join(".mtrxai/memory.json");
    let agent_file = |id: &str| data.join(format!("agent_memory/{id}.json"));

    // Declined: the project's memory stays as it was. The agent's own needs no approval.
    let first = c.create(json!({"mounts": [app], "approval_mode": "ask_writes"})).await;
    let r = c.run(&first, &[save("project", "Staging uses port 5433"), save("agent", "Migrated 3 of 7 tables")], false).await;
    assert!(r[0]["ok"] == false && !project_file.exists(), "{r:#?}");
    assert!(r[1]["ok"] == true && agent_file(&first).exists(), "{r:#?}");
    let r = c.run(&first, &[save("project", "Staging uses port 5433"), save("everyone", "No")], true).await;
    assert!(r[0]["ok"] == true && r[1]["ok"] == false, "{r:#?}");
    assert_eq!(read(&project_file)["memories"].as_array().unwrap().len(), 1);

    // The same agent gets both back, another one of the project only the shared one, and an agent
    // elsewhere neither.
    let knows = |c: &Client| (c.system_prompt().contains("port 5433"), c.system_prompt().contains("3 of 7 tables"));
    c.run(&first, &[], true).await;
    assert_eq!(knows(c), (true, true), "{}", c.system_prompt());
    let second = c.create(json!({"mounts": [app], "approval_mode": "auto"})).await;
    let r = c.run(&second, &[("read_memory", json!({"query": "staging port"}))], true).await;
    assert_eq!(knows(c), (true, false), "{}", c.system_prompt());
    assert!(out(&r[0]).contains("port 5433") && out(&r[0]).contains("Your own memory: empty"), "{r:#?}");
    let elsewhere = c.create(json!({"mounts": [other], "approval_mode": "auto"})).await;
    c.run(&elsewhere, &[], true).await;
    assert_eq!(knows(c), (false, false), "{}", c.system_prompt());

    // Sessions at work at the same time: what one adds reaches the other before its next step.
    c.script.steps.lock().unwrap().push_back(json!({
        "role": "assistant", "content": "",
        "tool_calls": [{"id": "slow", "type": "function", "function": {"name": "bash", "arguments": "{\"command\": \"sleep 3\"}"}}]
    }));
    c.post(&format!("/sessions/{second}/messages"), json!({"text": "wait"})).await;
    for _ in 0..100 {
        if c.events(&second).await.iter().any(|e| e["type"] == "tool_call" && e["call_id"] == "slow") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    c.run(&first, &[save("project", "Releases happen on Friday")], true).await;
    let done = |e: &Value| e["type"] == "tool_result" && e["call_id"] == "slow";
    for _ in 0..200 {
        if c.events(&second).await.iter().skip_while(|e| !done(e)).any(|e| e["status"] == "idle") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let waited = c.last_request()["messages"].to_string();
    assert!(waited.contains("sleep 3") && c.system_prompt().contains("Releases happen on Friday"), "{waited}");

    // Replacing and forgetting stay within one level.
    let note = read(&agent_file(&first))["memories"][0]["id"].as_str().unwrap().to_string();
    let r = c.run(&first, &[
        ("save_memory", json!({"scope": "agent", "id": note, "text": "Migrated 5 of 7 tables"})),
        ("delete_memory", json!({"scope": "project", "id": note})),
        ("delete_memory", json!({"scope": "agent", "id": note})),
    ], true).await;
    let ok: Vec<bool> = r.iter().map(|r| r["ok"].as_bool().unwrap()).collect();
    assert_eq!(ok, [true, false, true], "{r:#?}");
    assert!(out(&r[2]).contains("5 of 7"), "{r:#?}");

    // Read-only and folderless sessions still have a memory of their own.
    for body in [json!({"mounts": [app], "approval_mode": "read_only"}), json!({"approval_mode": "auto"})] {
        let id = c.create(body).await;
        let r = c.run(&id, &[save("project", "No"), save("agent", "Yes")], true).await;
        assert!(r[0]["ok"] == false && r[1]["ok"] == true, "{r:#?}");
        c.delete(&format!("/sessions/{id}")).await;
        assert!(!agent_file(&id).exists());
    }
    assert_eq!(read(&project_file)["memories"].as_array().unwrap().len(), 2);

    // A container session shares the same project memory as those on the computer.
    if docker_available() {
        let id = c.create(json!({"mounts": [app], "execution": "container", "approval_mode": "auto"})).await;
        let r = c.run(&id, &[save("project", "CI needs Node 22")], true).await;
        assert!(r[0]["ok"] == true && c.system_prompt().contains("port 5433"), "{r:#?}");
        assert_eq!(read(&project_file)["memories"].as_array().unwrap().len(), 3);
        c.delete(&format!("/sessions/{id}")).await;
    }

    // All runs of a scheduled task are one agent, until the task and its sessions are gone.
    let task = json!({"prompt": "Check for news", "mounts": [app], "approval_mode": "read_only",
                      "schedule": {"kind": "daily", "time": "03:00"}});
    let task = c.post("/schedules", task).await["schedule"]["id"].as_str().unwrap().to_string();
    let run1 = c.run_schedule(&task).await;
    c.run(&run1, &[save("agent", "Last seen version 1.4")], true).await;
    c.delete(&format!("/sessions/{run1}")).await;
    let run2 = c.run_schedule(&task).await;
    assert!(run1 != run2 && c.system_prompt().contains("Last seen version 1.4"), "{}", c.system_prompt());
    c.delete(&format!("/schedules/{task}")).await;
    assert!(agent_file(&task).exists());
    c.delete(&format!("/sessions/{run2}")).await;
    assert!(!agent_file(&task).exists());
}
