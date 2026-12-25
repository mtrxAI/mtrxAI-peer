//! Agents asking for changes to their own configuration (the built-in `mtrxai` MCP server): what is
//! asked, who may approve it (this computer, or a paired phone over signed calls), and that an
//! approved change works in the same run. A scripted model
//! drives sessions on this machine and, when Docker is available, in a container.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::agent_harness::harness;
use peer::agent_harness::remote::{handle_control, ControlEnvelope, Transport};
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const IMAGE: &str = "alpine:3.20";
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

/// Prompt of the session an agent starts by itself. It runs alongside the scripted one, so it
/// gets its own answer: otherwise it could take a step meant for the other.
const HELPER_PROMPT: &str = "count files";

/// Answers with the next scripted message and keeps the requests.
#[derive(Clone, Default)]
struct Script {
    steps: Arc<std::sync::Mutex<VecDeque<Value>>>,
    seen: Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Respond for Script {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        let helper = body["messages"]
            .as_array()
            .is_some_and(|m| m.iter().any(|m| m["role"] == "user" && m["content"].to_string().contains(HELPER_PROMPT)));
        let message = if helper {
            json!({"role": "assistant", "content": "helper done"})
        } else {
            self.seen.lock().unwrap().push(body);
            let next = self.steps.lock().unwrap().pop_front();
            next.unwrap_or_else(|| json!({"role": "assistant", "content": "script is over"}))
        };
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "object": "chat.completion", "model": "llama3",
            "choices": [{"index": 0, "finish_reason": "stop", "message": message}]
        }))
    }
}

fn approval_path(session: &str, ask: &Value) -> String {
    format!("/sessions/{session}/approvals/{}", ask["call_id"].as_str().unwrap())
}

/// An unsigned call of the paired phone.
fn envelope(path: &str, body: &Value) -> ControlEnvelope {
    ControlEnvelope {
        v: 1,
        device_id: Some("phone-1".into()),
        ts: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        nonce: uuid::Uuid::new_v4().to_string(),
        method: "POST".into(),
        path: format!("/api/client/agent{path}"),
        body: body.to_string(),
        sig: None,
        ceiling: None,
    }
}

struct Client {
    state: ProxyState,
    base: String,
    http: reqwest::Client,
    script: Script,
    calls: std::sync::atomic::AtomicUsize,
    /// Event number of the last approval request `asked` returned, per session.
    last_asked: std::sync::Mutex<HashMap<String, u64>>,
}

fn seq(event: &Value) -> u64 {
    event["seq"].as_u64().unwrap()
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
        if device {
            let mut call = envelope(path, &body);
            call.sign(PHONE_SECRET);
            return self.control(&call, "phone-link").await;
        }
        let r = self.http.post(format!("{}{path}", self.base)).json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    /// What this computer answers to a call that arrived over the device link from `peer`.
    async fn control(&self, call: &ControlEnvelope, peer: &str) -> (u16, Value) {
        let text = handle_control(&self.state, call, Transport::DeviceLink { peer: peer.into() }).await;
        let v: Value = serde_json::from_str(&text).unwrap();
        (v["status"].as_u64().unwrap() as u16, v["body"].clone())
    }

    async fn set_pin(&self, device: &str, pin: Value) -> u16 {
        let url = format!("{}/devices/{device}/approval-pin", self.base);
        self.http.put(url).json(&json!({"pin": pin})).send().await.unwrap().status().as_u16()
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

    /// Wait for the next approval request, until the session waits for its answer. An answered
    /// request stays the latest one for a moment, so requests already returned are skipped.
    async fn asked(&self, id: &str) -> Value {
        let seen = self.last_asked.lock().unwrap().get(id).copied().unwrap_or(0);
        for _ in 0..600 {
            let ev = self.events(id).await;
            if let Some(a) = ev.iter().rev().find(|e| e["type"] == "approval_required" && seq(e) > seen) {
                if ev.iter().any(|e| e["status"] == "waiting_approval" && seq(e) > seq(a)) {
                    self.last_asked.lock().unwrap().insert(id.to_string(), seq(a));
                    return a.clone();
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("no approval asked: {:#?}", self.events(id).await);
    }

    async fn answer(&self, id: &str, ask: &Value, mut body: Value, device: bool) -> (u16, Value) {
        body["challenge"] = ask["challenge"].clone();
        self.post(&approval_path(id, ask), body, device).await
    }

    /// Wait until the run is over; returns the results of its `n` last tool calls.
    async fn results(&self, id: &str, n: usize) -> Vec<Value> {
        for _ in 0..1800 {
            // Still idle right after a message: the run counts once it went idle after it.
            let ev = self.events(id).await;
            let sent = ev.iter().rev().find(|e| e["type"] == "user_message").map(seq).unwrap_or(0);
            if ev.iter().any(|e| e["status"] == "idle" && seq(e) > sent) {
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
        "paired_devices": [{"device_id": "phone-1", "name": "My phone", "secret": PHONE_SECRET, "created_at": 1,
                            "claimed": true, "link_peer_id": "phone-link"}],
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
        state: state.clone(),
        base: format!("http://127.0.0.1:{port}/api/client/agent"),
        http: reqwest::Client::new(),
        script: script.clone(),
        calls: Default::default(),
        last_asked: Default::default(),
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

    // Approved: usable at once. "Allow all" does not extend to it, and a paired phone
    // may not hand out this folder by itself.
    c.say(&id, &[
        ("mcp__mtrxai__add_folder", json!({"path": docs})),
        ("read_file", json!({"path": docs.join("guide.txt")})),
    ]).await;
    let ask = c.asked(&id).await;
    assert_eq!(ask["change"]["owner_only"], true, "{ask:#}");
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

    // Unattended sessions run commands freely but still ask for changes. A phone without an
    // approval PIN cannot approve peer-wide settings.
    let auto = c.create(json!({"mounts": [app], "approval_mode": "auto"})).await;
    c.say(&auto, &[
        ("bash", json!({"command": "echo free"})),
        ("mcp__mtrxai__update_settings", json!({"settings": {"max_steps": 60, "default_approval": "auto"}})),
        ("mcp__mtrxai__save_skill", json!({"name": "greet", "description": "Greeting", "instructions": "Say hello"})),
        ("load_skill", json!({"name": "greet"})),
        ("mcp__mtrxai__update_session", json!({"title": "Renamed", "approval_mode": "read_only"})),
    ]).await;
    let ask = c.asked(&auto).await;
    assert_eq!(ask["change"]["owner_only"], true, "{ask:#}");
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
    c.next_calls(&[("mcp__mtrxai__start_session", json!({"prompt": HELPER_PROMPT, "title": "Helper"}))]);
    let (status, _) = c.post(&format!("/sessions/{id}/messages"), json!({"text": "go"}), false).await;
    assert_eq!(status, 200);
    let ask = c.asked(&id).await;
    c.answer(&id, &ask, yes.clone(), false).await;
    assert!(c.results(&id, 1).await[0]["ok"].as_bool().unwrap());
    let helper = h.list_sessions().await.into_iter().find(|s| s.title == "Helper").expect("helper session");
    assert_eq!(helper.mounts.len(), 2);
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
    phone_approvals(&c, &app, &docs).await;
    phone_session(&c, &yes, &data).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A paired phone approves everything an agent asks for on this computer, and nobody else can.
async fn phone_approvals(c: &Client, app: &std::path::Path, docs: &std::path::Path) {
    let h = harness(&c.state);
    let settings = |n: u32| ("mcp__mtrxai__update_settings", json!({"settings": {"max_steps": n}}));
    let id = c.create(json!({"mounts": [app], "approval_mode": "ask_writes"})).await;

    // An ordinary command. Refused: unsigned, wrongly signed, changed after signing, sent by another
    // device, by an unpaired one, too old, without the link, and without this request's code.
    c.say(&id, &[("bash", json!({"command": "echo one"}))]).await;
    let ask = c.asked(&id).await;
    let path = approval_path(&id, &ask);
    let yes = json!({"approve": true, "challenge": ask["challenge"]});
    let unsigned = envelope(&path, &yes);
    let mut good = unsigned.clone();
    good.sign(PHONE_SECRET);
    let mut forged = unsigned.clone();
    forged.sign(&PHONE_SECRET.replace('0', "1"));
    let mut changed = unsigned.clone();
    changed.body = json!({"approve": false, "challenge": ask["challenge"]}).to_string();
    changed.sign(PHONE_SECRET);
    changed.body = yes.to_string();
    let mut unknown = unsigned.clone();
    unknown.device_id = Some("phone-2".into());
    unknown.sign(PHONE_SECRET);
    let mut old = unsigned.clone();
    old.ts -= 3600;
    old.sign(PHONE_SECRET);
    for (what, call, peer) in [
        ("unsigned", &unsigned, "phone-link"),
        ("forged", &forged, "phone-link"),
        ("changed", &changed, "phone-link"),
        ("other device", &good, "other-link"),
        ("unpaired", &unknown, "phone-link"),
        ("old", &old, "phone-link"),
    ] {
        assert_eq!(c.control(call, peer).await.0, 401, "{what}");
    }
    for proof in ["", "guess"] {
        let r = c.http.post(format!("{}{path}", c.base)).json(&yes);
        let r = r.header("x-mtrxai-remote-device", "phone-1").header("x-mtrxai-link-proof", proof).send().await.unwrap();
        assert_eq!(r.status(), 401);
    }
    assert_eq!(c.post(&path, json!({"approve": true}), true).await.0, 400);
    assert_eq!(c.post(&path, json!({"approve": true, "challenge": "0"}), true).await.0, 400);
    assert_eq!(c.session(&id).await["status"], "waiting_approval");
    assert_eq!(c.control(&good, "phone-link").await.0, 200);
    assert!(out(&c.results(&id, 1).await[0]).contains("one"));
    let resolved = c.events(&id).await.into_iter().rev().find(|e| e["type"] == "approval_resolved").unwrap();
    assert_eq!(resolved["by_device"], "My phone", "{resolved:#}");

    // The same call again is a replay, and its code does not fit the next request, even though a
    // model may use the same call id again.
    c.calls.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    c.say(&id, &[("bash", json!({"command": "echo two"}))]).await;
    let again = c.asked(&id).await;
    assert_eq!(again["call_id"], ask["call_id"]);
    assert_eq!(c.control(&good, "phone-link").await.0, 401);
    assert_eq!(c.post(&path, yes, true).await.0, 400);
    assert_eq!(c.session(&id).await["status"], "waiting_approval");
    assert_eq!(c.answer(&id, &again, json!({"approve": false}), true).await.0, 200);
    c.results(&id, 1).await;

    // Peer-wide settings: only with the PIN the owner set on this computer.
    c.say(&id, &[settings(70)]).await;
    let ask = c.asked(&id).await;
    let (_, info) = c.answer(&id, &ask, json!({"approve": true, "pin": "482913"}), true).await;
    assert!(info["error"].as_str().unwrap().contains("set an approval PIN"), "{info}");
    assert_eq!(c.set_pin("phone-1", json!("123")).await, 400);
    assert_eq!(c.set_pin("nobody", json!("482913")).await, 400);
    let mut own = envelope("/devices/phone-1/approval-pin", &json!({"pin": "482913"}));
    own.method = "PUT".into();
    own.sign(PHONE_SECRET);
    assert_eq!(c.control(&own, "phone-link").await.0, 403);
    assert_eq!(c.set_pin("phone-1", json!("482913")).await, 200);
    let devices = c.http.get(format!("{}/devices", c.base)).send().await.unwrap().text().await.unwrap();
    assert!(devices.contains("\"approvals\":\"on\"") && !devices.contains("hash"), "{devices}");
    assert_eq!(c.answer(&id, &ask, json!({"approve": true}), true).await.0, 400);
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "pin": "482914"}), true).await.0, 400);
    assert_ne!(h.config.read().await.max_steps, 70);
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "pin": "482913"}), true).await.0, 200);
    c.results(&id, 1).await;
    assert_eq!(h.config.read().await.max_steps, 70);

    // Also a folder, in a session the phone started, while none are offered to paired devices.
    let mut cfg = h.config.read().await.clone();
    cfg.allow_host_for_remote = true;
    h.save_config(cfg).await.unwrap();
    let (status, v) = c.post("/sessions", json!({}), true).await;
    assert_eq!(status, 200, "{v}");
    let own = v["session"]["id"].as_str().unwrap().to_string();
    c.say(&own, &[("mcp__mtrxai__add_folder", json!({"path": docs}))]).await;
    let ask = c.asked(&own).await;
    assert_eq!(ask["change"]["owner_only"], true, "{ask:#}");
    assert_eq!(c.answer(&own, &ask, json!({"approve": true}), true).await.0, 400);
    assert_eq!(c.answer(&own, &ask, json!({"approve": true, "pin": "482913"}), true).await.0, 200);
    let r = c.results(&own, 1).await;
    assert!(r[0]["ok"] == true, "{r:#?}");

    // Wrong tries block the PIN, also when sent together, until it is set again on the computer.
    c.say(&id, &[settings(80)]).await;
    let ask = c.asked(&id).await;
    let wrong = |_| c.answer(&id, &ask, json!({"approve": true, "pin": "000001"}), true);
    let tries = futures_util::future::join_all((0..8).map(wrong)).await;
    assert!(tries.iter().all(|t| t.0 == 400), "{tries:?}");
    assert_eq!(tries.iter().filter(|t| t.1["error"].as_str().unwrap().contains("wrong approval PIN")).count(), 4);
    assert!(serde_json::to_string(&h.config.read().await.paired_devices).unwrap().contains("\"locked\":true"));
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "pin": "482913"}), true).await.0, 400);
    assert_eq!(c.set_pin("phone-1", json!("719204")).await, 200);
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "pin": "482913"}), true).await.0, 400);
    // Unpaired in the meantime: nothing works any more.
    let r = c.http.delete(format!("{}/devices/phone-1", c.base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(c.answer(&id, &ask, json!({"approve": true, "pin": "719204"}), true).await.0, 401);
    assert_eq!(c.answer(&id, &ask, json!({"approve": false}), false).await.0, 200);
    c.results(&id, 1).await;
    assert_eq!(h.config.read().await.max_steps, 70);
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
