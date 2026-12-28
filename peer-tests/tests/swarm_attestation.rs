//! Attestation inside swarms, with real libp2p connections between peers of this process and a
//! stand-in lobby that says which of them run an attested build.

mod common;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use peer::client_config::{create_swarm_membership, ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use peer::p2p_manager::P2pManager;
use peer::shared::ProxyRequestCommand;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Default)]
struct Lobby {
    /// Peer id → what the lobby knows about it.
    peers: HashMap<String, Value>,
    /// Token → announced peers.
    presence: HashMap<String, HashMap<String, Value>>,
}
type SharedLobby = Arc<Mutex<Lobby>>;

async fn start_lobby(lobby: SharedLobby) -> String {
    let app = Router::new()
        .route(
            "/api/p2p/swarm/presence",
            post(|State(l): State<SharedLobby>, Json(b): Json<Value>| async move {
                let (token, id) = (b["p2p_token"].as_str().unwrap(), b["peer_id"].as_str().unwrap());
                l.lock()
                    .await
                    .presence
                    .entry(token.to_string())
                    .or_default()
                    .insert(id.to_string(), json!({"peer_id": id, "listen_addrs": b["listen_addrs"]}));
            }),
        )
        .route(
            "/api/public/p2p/swarm/peers",
            get(
                |State(l): State<SharedLobby>, Query(q): Query<HashMap<String, String>>| async move {
                    let l = l.lock().await;
                    let peers: Vec<Value> = l
                        .presence
                        .get(&q["p2p_token"])
                        .map(|m| m.values().cloned().collect())
                        .unwrap_or_default();
                    Json(json!({ "peers": peers }))
                },
            ),
        )
        .route(
            "/api/public/peers/attestation",
            get(
                |State(l): State<SharedLobby>, Query(q): Query<HashMap<String, String>>| async move {
                    let l = l.lock().await;
                    let known: Vec<Value> = q["ids"]
                        .split(',')
                        .filter_map(|id| l.peers.get(id).cloned())
                        .collect();
                    Json(json!(known))
                },
            ),
        )
        .with_state(lobby);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr.to_string()
}

struct Node {
    id: String,
    state: ProxyState,
    models: Arc<Mutex<HashMap<String, Vec<Value>>>>,
    swarms: HashMap<String, mpsc::Sender<ProxyRequestCommand>>,
    _keep: Vec<Box<dyn std::any::Any + Send>>,
}

impl Node {
    /// A peer that serves `model` and joins every token.
    async fn start(lobby: &SharedLobby, host: &str, model: &str, attested: bool, allow: bool, tokens: &[String]) -> Self {
        let llm = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [{"name": model}]})))
            .mount(&llm)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/ps"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [{"name": model, "model": model, "size": 1, "size_vram": 0}]})))
            .mount(&llm)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{"message": {"role": "assistant", "content": format!("from {model}")}}]
            })))
            .mount(&llm)
            .await;

        let id = uuid::Uuid::new_v4().to_string();
        let store = common::test_tx_store();
        lobby.lock().await.peers.insert(
            id.clone(),
            json!({
                "peer_id": id,
                "public_key": peer::security::peer_public_key_hex(&store).unwrap(),
                "attestation_flags": u64::from(attested),
            }),
        );
        let config = ClientConfig {
            setup_complete: true,
            peer_id: Some(id.clone()),
            allow_unattested_peers: allow,
            llm_servers: vec![LlmServerEntry {
                id: "s1".into(),
                kind: "ollama".into(),
                url: llm.uri(),
                label: None,
                attached: true,
                order: 0,
                source: "test".into(),
                api_type: None,
                models: vec![],
                advertise_to_cluster: true,
            }],
            swarms: tokens
                .iter()
                .map(|t| {
                    let mut s = create_swarm_membership(None, Some(t.clone()), 0);
                    s.swarm_id = t.clone();
                    s
                })
                .collect(),
            ..Default::default()
        };
        let (cmd_tx, _) = mpsc::channel(1);
        let mut app = common::test_app_state(cmd_tx);
        app.peer_id = id.clone();
        let shared = Arc::new(Mutex::new(app));
        let (events, clusters, swarms) = common::test_notify_channels();
        let registry = common::test_peer_registry();
        let state = ProxyState::new(
            shared.clone(),
            Arc::new(RwLock::new(config.clone())),
            host.to_string(),
            0,
            "127.0.0.1".into(),
            events,
            clusters,
            swarms,
            true,
            store,
            common::test_peer_stats(),
            registry.clone(),
            common::test_moderation_channel(),
            &config,
        );
        state.llm_registry.inner.sync_from_config(&config).await.unwrap();

        let models = Arc::new(Mutex::new(HashMap::new()));
        let mut txs = HashMap::new();
        let mut keep: Vec<Box<dyn std::any::Any + Send>> = vec![Box::new(llm)];
        for membership in config.swarms.clone() {
            let (tx, rx) = mpsc::channel(8);
            let (start_tx, start_rx) = mpsc::channel(1);
            let (mod_tx, mod_rx) = mpsc::channel(1);
            keep.push(Box::new((start_tx, mod_tx)));
            txs.insert(membership.swarm_id.clone(), tx);
            let manager = P2pManager::new(
                id.clone(),
                membership,
                vec![],
                shared.clone(),
                rx,
                start_rx,
                mod_rx,
                Arc::new(state.clone()),
                registry.clone(),
                models.clone(),
                Arc::default(),
                Arc::default(),
            );
            tokio::spawn(async move { manager.run().await.unwrap() });
        }
        Node { id, state, models, swarms: txs, _keep: keep }
    }

    async fn sees(&self, swarm: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .models
            .lock()
            .await
            .get(swarm)
            .into_iter()
            .flatten()
            .map(|m| m["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    async fn wait_for(&self, swarm: &str, expected: &[&str]) {
        for _ in 0..200 {
            if self.sees(swarm).await == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("{swarm}: expected {expected:?}, saw {:?}", self.sees(swarm).await);
    }

    async fn ask(&self, swarm: &str, model: &str, target: Option<&str>) -> Result<String, String> {
        let (response_tx, mut rx) = mpsc::channel(16);
        self.swarms[swarm]
            .send(ProxyRequestCommand {
                target_peer: target.map(str::to_string),
                model: model.into(),
                path: "/v1/chat/completions".into(),
                body: json!({"model": model, "messages": [{"role": "user", "content": "hi"}]}),
                response_tx,
                cluster_id: None,
                swarm_id: Some(swarm.into()),
            })
            .await
            .unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(20), async {
            let mut text = String::new();
            while let Some(part) = rx.recv().await {
                text.push_str(&part?);
            }
            Ok(text)
        });
        answer.await.expect("an answer")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn swarms_only_use_and_serve_attested_peers() {
    std::env::set_var("MTRXAI_P2P_ANNOUNCE_HOST", "127.0.0.1");
    let open = "open-swarm".to_string();
    let forced = peer::attestation_rules::token_with_flags("forced-swarm", 1);
    let cell = peer::attestation_rules::token_with_flags("cell-swarm", 3);
    let tokens = [open.clone(), forced.clone(), cell.clone()];

    let lobby = SharedLobby::default();
    let host = start_lobby(lobby.clone()).await;
    let strict = Node::start(&lobby, &host, "strict", true, false, &tokens).await;
    let lenient = Node::start(&lobby, &host, "lenient", true, true, &tokens).await;
    let unattested = Node::start(&lobby, &host, "unattested", false, true, &tokens).await;

    // Nothing required: the user's own setting decides.
    lenient.wait_for(&open, &["lenient", "strict", "unattested"]).await;
    strict.wait_for(&open, &["lenient", "strict"]).await;
    // Required by the swarm: "allow unattested" does not loosen it.
    lenient.wait_for(&forced, &["lenient", "strict"]).await;
    strict.wait_for(&forced, &["lenient", "strict"]).await;
    // Attested icells required: these peers only have a plain Ollama.
    strict.wait_for(&cell, &["strict"]).await;

    let answer = strict.ask(&open, "lenient", None).await.unwrap();
    assert!(answer.contains("from lenient"), "{answer}");
    let answer = lenient.ask(&open, "unattested", None).await.unwrap();
    assert!(answer.contains("from unattested"), "{answer}");
    lenient.ask(&forced, "strict", None).await.unwrap();

    let refused = |r: Result<String, String>| r.unwrap_err();
    // Peers only learn about a refused one with its catalog, which may still be on its way.
    for (node, swarm) in [(&strict, &open), (&strict, &forced), (&lenient, &forced)] {
        for _ in 0..200 {
            if !refused(node.ask(swarm, "unattested", None).await).starts_with("No swarm peers") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    // As a consumer: neither picked nor reached by name.
    for (node, swarm) in [(&strict, &open), (&strict, &forced), (&lenient, &forced)] {
        let e = refused(node.ask(swarm, "unattested", None).await);
        assert!(e.contains("attestation"), "{e}");
        let e = refused(node.ask(swarm, "unattested", Some(&unattested.id)).await);
        assert!(e.contains("attestation"), "{e}");
    }
    let e = refused(strict.ask(&cell, "lenient", Some(&lenient.id)).await);
    assert!(e.contains("attestation"), "{e}");
    // As a provider: the unattested peer is not served.
    let e = refused(unattested.ask(&open, "strict", None).await);
    assert!(e.contains("attested"), "{e}");
    let e = refused(unattested.ask(&forced, "lenient", None).await);
    assert!(e.contains("attested"), "{e}");
    unattested.ask(&open, "lenient", None).await.unwrap();

    // The dashboard shows who is attested, while they are connected.
    for _ in 0..50 {
        strict.ask(&open, "lenient", None).await.unwrap();
        let registry = strict.state.peer_registry.lock().await;
        if registry.values().any(|p| p.peer_id == lenient.id && p.attestation_flags == 1) {
            return;
        }
        drop(registry);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the attested peer was never shown as attested");
}
