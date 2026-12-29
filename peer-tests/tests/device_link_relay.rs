//! A phone reaches its paired computer from another network through the lobby's relay, with nothing
//! to configure on either side. Phone and computer are separate processes; no Docker needed.

use axum::{routing::get, Json, Router};
use libp2p::futures::StreamExt;
use libp2p::swarm::{NetworkBehaviour, SwarmEvent};
use libp2p::{identify, identity, noise, ping, relay, tcp, yamux};
use peer::agent_harness::remote::{decode_pairing, encode_pairing};
use serde_json::{json, Value};
use std::io::BufRead;
use std::time::Duration;

/// What the server bootnode runs, on a given port and identity so that it can come back.
#[derive(NetworkBehaviour)]
struct RelayBehaviour {
    relay: relay::Behaviour,
    identify: identify::Behaviour,
    ping: ping::Behaviour,
}

async fn start_relay(key: &identity::Keypair, port: u16) -> (String, tokio::task::JoinHandle<()>) {
    let mut swarm = libp2p::SwarmBuilder::with_existing_identity(key.clone())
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
    swarm.listen_on(format!("/ip4/127.0.0.1/tcp/{port}").parse().unwrap()).unwrap();
    let addr = loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm.select_next_some().await {
            break address;
        }
    };
    swarm.add_external_address(addr.clone());
    let full = format!("{addr}/p2p/{}", swarm.local_peer_id());
    (full, tokio::spawn(async move { while swarm.next().await.is_some() {} }))
}

/// The public lobby endpoint that names the relay.
async fn start_lobby(relay: String) -> String {
    let app = Router::new().route(
        "/api/public/p2p/bootnodes",
        get(move || {
            let relay = relay.clone();
            async move { Json(json!({"bootnodes": [relay]})) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    host
}

struct Node {
    child: std::process::Child,
    base: String,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_node(dir: &std::path::Path, name: &str, lobby: &str) -> Node {
    let data = dir.join(name);
    std::fs::create_dir_all(&data).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agent_link_node"))
        .env("MTRXAI_AGENT_DATA_DIR", &data)
        .env("MTRXAI_CONFIG_PATH", data.join("client_config.json"))
        .env("MTRXAI_AGENT_LINK_PORT", "0")
        .env("TEST_LOBBY_HOST", lobby)
        .env_remove("MTRXAI_AGENT_LINK_RELAYS")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let port = loop {
        let line = lines.next().expect("helper exited").unwrap();
        if let Some(p) = line.strip_prefix("READY ") {
            break p.trim().to_string();
        }
    };
    std::thread::spawn(move || for _ in lines {});
    Node { child, base: format!("http://127.0.0.1:{port}") }
}

async fn send(req: reqwest::RequestBuilder) -> Value {
    req.send().await.unwrap().json().await.unwrap()
}

async fn wait_relay(http: &reqwest::Client, node: &Node, want: &str) {
    for _ in 0..200 {
        let v = send(http.get(format!("{}/api/client/agent/devices", node.base))).await;
        if v["relay"] == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("relay status never became {want}");
}

/// Pair with a code whose only address does not answer, like a home address seen from outside.
async fn pair_from_outside(http: &reqwest::Client, desk: &Node, phone: &Node) -> Value {
    let v = send(http.post(format!("{}/api/client/agent/pairing", desk.base)).json(&json!({}))).await;
    let mut p = decode_pairing(v["code"].as_str().unwrap_or_else(|| panic!("no code: {v}"))).unwrap();
    assert!(p.addrs.iter().any(|a| a.contains("/p2p-circuit")), "{:?}", p.addrs);
    p.addrs = vec![format!("/ip4/127.0.0.1/tcp/1/p2p/{}", p.link_peer_id)];
    wait_relay(http, desk, "ready").await;
    send(http.post(format!("{}/api/client/agent/remotes", phone.base)).json(&json!({"code": encode_pairing(&p)}))).await
}

#[tokio::test(flavor = "multi_thread")]
async fn phone_reaches_the_computer_through_the_lobby_relay() {
    let dir = std::env::temp_dir().join(format!("mtrxai-link-relay-{}", uuid::Uuid::new_v4()));
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(60)).build().unwrap();
    let key = identity::Keypair::generate_ed25519();
    let (addr, relay) = start_relay(&key, 0).await;
    let port: u16 = addr.split('/').nth(4).unwrap().parse().unwrap();
    let lobby = start_lobby(addr).await;

    let desk = spawn_node(&dir, "desk", &lobby);
    // Nothing is paired: the relay is not contacted.
    let v = send(http.get(format!("{}/api/client/agent/devices", desk.base))).await;
    assert_eq!(v["relay"], "off", "{v}");

    let phone = spawn_node(&dir, "phone", &lobby);
    let paired = pair_from_outside(&http, &desk, &phone).await;
    assert!(paired["warning"].is_null(), "{paired}");

    // The relay restarts: the computer takes its place on it again by itself.
    relay.abort();
    let _ = relay.await;
    wait_relay(&http, &desk, "connecting").await;
    let (_, _relay) = start_relay(&key, port).await;
    wait_relay(&http, &desk, "ready").await;
    let other = spawn_node(&dir, "other-phone", &lobby);
    let paired = pair_from_outside(&http, &desk, &other).await;
    assert!(paired["warning"].is_null(), "{paired}");

    // Turned off in the settings: no relay is used, without a restart.
    let r = http
        .put(format!("{}/api/client/agent/config", desk.base))
        .json(&json!({"lobby_relay": false}))
        .send().await.unwrap();
    assert!(r.status().is_success());
    wait_relay(&http, &desk, "off").await;
    drop((desk, phone, other));
    let _ = std::fs::remove_dir_all(&dir);
}
