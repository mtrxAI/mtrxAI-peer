//! Ports of agent sessions: a mock LLM (wiremock) starts real TCP and UDP servers in a container and
//! directly on this computer, and the test connects to them from outside. The container part is
//! skipped without Docker.
#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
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

/// A command that answers `text` on a TCP and on a UDP port, in the background.
fn servers(address: &str, tcp: u16, udp: u16, text: &str) -> String {
    let start = |code: &str| format!("nohup perl -MIO::Socket::INET -e '{code}' > ${{TMPDIR:-/tmp}}/server.log 2>&1 &\n");
    start(&format!(
        r#"$s = IO::Socket::INET->new(LocalAddr => "{address}", LocalPort => {tcp}, Listen => 5, ReuseAddr => 1) or die $!; while ($c = $s->accept) {{ print $c "{text}"; close $c }}"#
    )) + &start(&format!(
        r#"$s = IO::Socket::INET->new(LocalAddr => "{address}", LocalPort => {udp}, Proto => "udp") or die $!; while ($s->recv($m, 99)) {{ $s->send("{text}") }}"#
    ))
}

fn ask_tcp(address: &str, port: u16) -> Option<String> {
    use std::io::Read;
    let address = format!("{address}:{port}").parse().unwrap();
    let mut s = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out).filter(|o| !o.is_empty())
}

fn ask_udp(port: u16) -> Option<String> {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    s.send_to(b"hi", ("127.0.0.1", port)).ok()?;
    let mut buf = [0; 99];
    let n = s.recv(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf[..n]).to_string())
}

/// The answer, once the server is up.
fn wait_for(ask: impl Fn() -> Option<String>) -> String {
    for _ in 0..40 {
        if let Some(a) = ask() {
            return a;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!("no answer");
}

fn free_ports<const N: usize>() -> [u16; N] {
    let held = [(); N].map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    held.map(|l| l.local_addr().unwrap().port())
}

/// Address of this computer on its network, if it has one.
fn own_address() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn programs_of_an_agent_answer_on_its_ports() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-ports-{}", uuid::Uuid::new_v4()));
    let (data, project) = (tmp.join("data"), tmp.join("app"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    let settings = json!({"default_image": IMAGE, "default_approval": "auto", "memory_limit": "512m", "cpu_limit": "1"});
    std::fs::write(data.join("agent_harness.json"), settings.to_string()).unwrap();

    let server = MockServer::start().await;
    let tags = ResponseTemplate::new(200).set_body_json(common::ollama_tags_response());
    Mock::given(method("GET")).and(path("/api/tags")).respond_with(tags).mount(&server).await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(Shell).mount(&server).await;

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
    let c = Client { http: reqwest::Client::new(), base: format!("http://127.0.0.1:{port}") };

    on_the_computer(&c, &project, port).await;
    if docker_available() {
        in_a_container(&c, port).await;
    } else {
        eprintln!("skipping the container part: docker not available");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn on_the_computer(c: &Client, project: &std::path::Path, peer_port: u16) {
    let [tcp, udp] = free_ports();
    let session = |ports: Value| json!({"model": "llama3", "execution": "host", "mounts": [format!("{}:/workspace", project.display())], "ports": ports});
    assert!(c.create(session(json!([peer_port.to_string()]))).await.unwrap_err().contains("mtrxAI itself"));

    let (_, info) = c.call("GET", "info", Value::Null).await;
    assert_eq!(info["ports"], true);
    let ports = json!([tcp.to_string(), format!("{udp}/udp")]);
    if info["execution"]["host_protection"]["listen"] != true {
        eprintln!("skipping the protected session: this system cannot run it with network access");
        assert!(c.create(session(ports)).await.is_err());
        return;
    }
    let id = c.create(session(ports)).await.unwrap();
    let (out, prompt) = c.run(&id, &servers("127.0.0.1", tcp, udp, "computer")).await;
    assert!(prompt.contains(&format!("listen on 127.0.0.1:{tcp}")), "{out}\n{prompt}");
    assert_eq!(wait_for(|| ask_tcp("127.0.0.1", tcp)), "computer");
    assert_eq!(wait_for(|| ask_udp(udp)), "computer");

    // A program left in the background without redirecting its output does not hold the agent up.
    let started = Instant::now();
    let (out, _) = c.run(&id, "sleep 45 & echo started").await;
    assert!(out.contains("started") && started.elapsed() < Duration::from_secs(30), "{out}");
    // Protected, the agent cannot stop what an earlier command of its own started.
    for port in [tcp, udp] {
        let _ = std::process::Command::new("pkill").args(["-f", &format!("LocalPort => {port},")]).status();
    }
    c.call("DELETE", &format!("sessions/{id}"), Value::Null).await;
}

async fn in_a_container(c: &Client, peer_port: u16) {
    let [tcp, udp, moved] = free_ports();
    let session = |network: &str, ports: Value| json!({"title": "first", "model": "llama3", "execution": "container", "network": network, "ports": ports});
    let ports = json!([format!("{tcp}:3000"), format!("{udp}:5353/udp")]);
    for (body, why) in [
        (session("none", ports.clone()), "network access"),
        (session("bridge", json!([format!("{peer_port}:80")])), "mtrxAI itself"),
        (session("bridge", json!(["3000", "3000:80"])), "twice"),
        (session("bridge", json!(["0.0.0.0:80:80"])), ""),
    ] {
        assert!(c.create(body).await.unwrap_err().contains(why), "{why}");
    }

    let id = c.create(session("bridge", ports)).await.unwrap();
    let server = servers("0.0.0.0", 3000, 5353, "container");
    let (out, prompt) = c.run(&id, &server).await;
    assert!(prompt.contains(&format!("the user opens localhost:{tcp}")), "{out}\n{prompt}");
    assert_eq!(wait_for(|| ask_tcp("127.0.0.1", tcp)), "container");
    assert_eq!(wait_for(|| ask_udp(udp)), "container");
    if let Some(a) = own_address() {
        assert_eq!(ask_tcp(&a, tcp), None, "other devices must not get in");
    }

    // One session at a time has a port, and the message says which.
    let taken = c.create(session("bridge", json!([format!("{tcp}:80")]))).await.unwrap_err();
    assert!(taken.contains("the session 'first'"), "{taken}");

    // Moving the server to another port keeps the container's own files.
    c.run(&id, "echo kept > /tmp/note").await;
    let (status, v) = c.call("PUT", &format!("sessions/{id}/ports"), json!({"ports": [format!("{moved}:3000")]})).await;
    assert_eq!((status, &v["session"]["ports"]), (200, &json!([format!("{moved}:3000/tcp")])), "{v}");
    let (out, _) = c.run(&id, &format!("cat /tmp/note\n{server}")).await;
    assert!(out.contains("kept"), "{out}");
    assert_eq!(wait_for(|| ask_tcp("127.0.0.1", moved)), "container");
    assert_eq!(ask_tcp("127.0.0.1", tcp), None);

    // Stopped, it loses the port to another program: it says so and nothing in it is lost.
    c.call("POST", &format!("sessions/{id}/stop"), Value::Null).await;
    let other = std::net::TcpListener::bind(("127.0.0.1", moved)).unwrap();
    let (out, _) = c.run(&id, "cat /tmp/note").await;
    assert!(out.contains("a port of this session is used"), "{out}");
    drop(other);
    let (out, _) = c.run(&id, "cat /tmp/note").await;
    assert!(out.contains("kept"), "{out}");

    let (status, _) = c.call("DELETE", &format!("sessions/{id}"), Value::Null).await;
    assert_eq!(status, 200);
}
