//! Camera and voice on private clusters and swarms: what leaves this peer, where it goes, and
//! what this peer accepts to run for others. The transports are replaced by channels; the harness
//! is process-wide, so everything runs in one test.

mod common;

use common::test_app_state;
use futures_util::StreamExt;
use peer::agent_harness::policy::{self, NetworkRef};
use peer::agent_harness::remote::CONTROL_PATH;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use peer::shared::ProxyRequestCommand;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 1x1 PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

struct Peer {
    state: ProxyState,
    http: reqwest::Client,
    base: String,
    /// Requests that left this peer, by network.
    sent: Arc<Mutex<Vec<ProxyRequestCommandLog>>>,
}

#[derive(Debug, Clone)]
struct ProxyRequestCommandLog {
    net: NetworkRef,
    target: Option<String>,
    model: String,
    path: String,
    body: Value,
}

/// Stand-in for the cluster/swarm transports: a remote peer that answers every task and chat.
fn answer_as_remote_peer(mut rx: mpsc::Receiver<ProxyRequestCommand>, sent: Arc<Mutex<Vec<ProxyRequestCommandLog>>>) {
    tokio::spawn(async move {
        while let Some(cmd) = rx.recv().await {
            let net = match (&cmd.cluster_id, &cmd.swarm_id) {
                (Some(c), None) => NetworkRef::Cluster(c.clone()),
                (None, Some(s)) => NetworkRef::Swarm(s.clone()),
                other => panic!("exactly one network expected: {other:?}"),
            };
            let answer = match cmd.model.as_str() {
                "mtrxai/vision-detect" => {
                    json!({"detections": [], "width": 1, "height": 1, "model": "m", "source": "local", "elapsed_ms": 1})
                }
                "mtrxai/vision-ocr" => {
                    json!({"lines": [], "text": "from a peer", "model": "m", "source": "local", "elapsed_ms": 1})
                }
                "mtrxai/speech-stt" => json!({"text": "hello", "source": "local"}),
                _ => Value::Null,
            };
            let text = if answer.is_null() {
                json!({"choices": [{"message": {"role": "assistant", "content": "remote answer"}}]}).to_string()
            } else {
                json!({"status": 200, "body": answer, "peer_id": "provider-1"}).to_string()
            };
            sent.lock().await.push(ProxyRequestCommandLog {
                net,
                target: cmd.target_peer.clone(),
                model: cmd.model.clone(),
                path: cmd.path.clone(),
                body: cmd.body.clone(),
            });
            let _ = cmd.response_tx.send(Ok(text)).await;
        }
    });
}

impl Peer {
    async fn put_config(&self, body: Value) -> Value {
        let r = self
            .http
            .put(format!("{}/api/client/agent/config", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        let st = r.status();
        let v: Value = r.json().await.unwrap();
        assert!(st.is_success(), "{v}");
        v
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        let st = r.status().as_u16();
        let text = r.text().await.unwrap();
        (st, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn taken(&self) -> Vec<ProxyRequestCommandLog> {
        std::mem::take(&mut *self.sent.lock().await)
    }

    /// What a member of `net` gets when it asks this peer.
    async fn ask_as_member(&self, net: &NetworkRef, path: &str, body: Value) -> Value {
        let env = json!({
            "v": 1, "ts": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
            "nonce": uuid::Uuid::new_v4().to_string(), "method": "POST", "path": path, "body": body.to_string(),
            // A member may claim anything; none of it counts.
            "device_id": "someone", "sig": "00", "ceiling": "own,peers,cloud",
        });
        let mut stream = self
            .state
            .forward_network_stream(CONTROL_PATH, &env, "", Some(net))
            .await
            .unwrap();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk.unwrap());
        }
        serde_json::from_slice(&buf).unwrap()
    }
}

async fn start(server: &MockServer) -> Peer {
    let (cluster_tx, cluster_rx) = mpsc::channel(8);
    let (swarm_tx, swarm_rx) = mpsc::channel(8);
    let sent = Arc::new(Mutex::new(Vec::new()));
    answer_as_remote_peer(cluster_rx, sent.clone());
    answer_as_remote_peer(swarm_rx, sent.clone());

    let everywhere = json!([{"cluster_id": "world", "peer_count": 9}, {"cluster_id": "home", "peer_count": 1}]);
    let mut app = test_app_state(cluster_tx);
    app.swarm_proxy_request_tx = swarm_tx;
    app.peer_id = "me".into();
    app.network_tasks = policy::Task::ALL
        .iter()
        .map(|t| json!({"name": t.model(), "_clusters": everywhere, "_swarms": [{"swarm_id": "friends"}]}))
        .collect();
    app.network_models = vec![
        json!({"name": "big-vision", "vision": true, "_cluster_id": "world", "_clusters": everywhere}),
        json!({"name": "hosted-vision", "vision": true, "details": {"format": "hosted"},
               "_clusters": [{"cluster_id": "home", "peer_count": 1}]}),
    ];

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut config: ClientConfig = serde_json::from_value(json!({
        "clusters": [
            {"cluster_id": "home", "name": "Home", "visibility": "private"},
            {"cluster_id": "world", "name": "World", "visibility": "public"},
        ],
        "swarms": [{"swarm_id": "friends", "name": "Friends", "p2p_token": "t"}],
    }))
    .unwrap();
    config.setup_complete = true;
    config.peer_id = Some("me".into());
    config.p2p_mode = peer::shared::NetworkMode::Both;
    config.llm_servers = vec![LlmServerEntry {
        id: "ollama".into(),
        kind: "ollama".into(),
        url: server.uri(),
        label: None,
        attached: true,
        order: 0,
        source: "test".into(),
        api_type: None,
        models: Vec::new(),
        advertise_to_cluster: true,
    }];
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let state = ProxyState::new(
        Arc::new(Mutex::new(app)),
        Arc::new(RwLock::new(config.clone())),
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
        &config,
    );
    let router = peer::api::router(state.clone())
        .merge(peer::agent_harness::api::router(state.clone()))
        .merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Peer {
        state,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap(),
        base: format!("http://127.0.0.1:{port}"),
        sent,
    }
}

fn private_policy() -> Value {
    json!({"inference": {
        "camera": {"private_peers": true},
        "voice": {"private_peers": true},
        "trusted_networks": [{"kind": "cluster", "id": "home"}, {"kind": "cluster", "id": "world"}],
    }})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn camera_and_voice_only_go_where_allowed() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-network-tasks-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &tmp);
    std::env::set_var("MTRXAI_CONFIG_PATH", tmp.join("client_config.json"));
    // No engines on this peer.
    std::fs::write(
        tmp.join("agent_harness.json"),
        json!({"vision": {"enabled": false}}).to_string(),
    )
    .unwrap();

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text": "local words"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/vision/ocr"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"lines": [], "text": "local ocr", "model": "m", "source": "x", "elapsed_ms": 1})),
        )
        .mount(&server)
        .await;
    let p = start(&server).await;

    consumer(&p).await;
    chat(&p).await;
    provider(&p, &server).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn consumer(p: &Peer) {
    let image = json!({"image_b64": PNG, "mime": "image/png"});
    let voice = json!({"audio_b64": "AAEC"});

    // Default: peers offer everything, nothing leaves.
    for (path, body) in [
        ("/api/client/vision/detect", &image),
        ("/api/client/vision/ocr", &image),
        ("/api/client/speech/transcribe", &voice),
    ] {
        let (st, v) = p.post(path, body.clone()).await;
        assert_eq!(st, 502, "{v}");
        assert!(v["error"].as_str().unwrap().contains("Where it runs"), "{v}");
    }
    assert!(p.taken().await.is_empty());

    // Opted in: only the private cluster, even though a public one was ticked and has more peers.
    let saved = p.put_config(private_policy()).await;
    assert_eq!(
        saved["inference"]["trusted_networks"],
        json!([{"kind": "cluster", "id": "home"}])
    );
    let (st, v) = p.post("/api/client/vision/detect", image.clone()).await;
    assert_eq!((st, v["source"].as_str()), (200, Some("cluster:Home (local)")), "{v}");
    let (st, v) = p.post("/api/client/vision/detect", image.clone()).await;
    assert_eq!(st, 200, "{v}");
    let (st, v) = p.post("/api/client/speech/transcribe", voice.clone()).await;
    assert_eq!((st, v["text"].as_str()), (200, Some("hello")), "{v}");
    let sent = p.taken().await;
    assert_eq!(sent.len(), 3);
    assert!(
        sent.iter()
            .all(|c| c.net == NetworkRef::Cluster("home".into()) && c.path == CONTROL_PATH),
        "{sent:?}"
    );
    // Providers compare this with the model of the approved connection.
    assert!(sent.iter().all(|c| c.body["model"] == c.model.as_str()));
    // The next frame goes to the peer that answered the first one.
    assert_eq!(
        (sent[0].target.as_deref(), sent[1].target.as_deref()),
        (None, Some("provider-1"))
    );

    // Analysis: OCR on a peer, then the model restricted to the same cluster.
    let mut ask = image.clone();
    ask["mode"] = json!("ocr_llm");
    let (st, v) = p.post("/api/client/vision/analyze", ask.clone()).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(
        (v["model"].as_str(), v["answer"].as_str()),
        (Some("big-vision"), Some("remote answer")),
        "{v}"
    );
    let sent = p.taken().await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent.iter().all(|c| c.net == NetworkRef::Cluster("home".into())),
        "{sent:?}"
    );

    // A model that a peer serves through a cloud API needs the cloud permission too.
    ask["model"] = json!("hosted-vision");
    let (st, v) = p.post("/api/client/vision/analyze", ask).await;
    assert!(st >= 400 && v["error"].as_str().unwrap().contains("cloud"), "{v}");

    // Cloud endpoints are a separate choice, with no silent fallback to them.
    p.put_config(json!({"speech": {"stt": {"url": "https://speech.example.com", "model": "x"}}, "inference": {}}))
        .await;
    let (st, v) = p.post("/api/client/speech/transcribe", voice).await;
    assert!(
        st == 502 && v["error"].as_str().unwrap().contains("cloud service"),
        "{v}"
    );
    assert!(p.taken().await.is_empty());
    p.put_config(json!({"speech": {}})).await;
}

async fn chat(p: &Peer) {
    let ask = json!({"model": "big-vision", "messages": [{"role": "user", "content": "hi"}], "stream": false});
    // Unrestricted by default, as before (the public cluster has more peers).
    let (st, v) = p.post("/v1/chat/completions", ask.clone()).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(p.taken().await[0].net, NetworkRef::Cluster("world".into()));

    p.put_config(json!({"inference": {"text": {"public_peers": false}}}))
        .await;
    let (st, _) = p.post("/v1/chat/completions", ask.clone()).await;
    assert_eq!(st, 200);
    assert_eq!(p.taken().await[0].net, NetworkRef::Cluster("home".into()));

    p.put_config(json!({"inference": {"text": {"private_peers": false, "public_peers": false, "cloud": false}}}))
        .await;
    for path in ["/v1/chat/completions", "/api/chat", "/v1/responses"] {
        let (st, v) = p.post(path, ask.clone()).await;
        assert_eq!(st, 403, "{path}: {v}");
    }
    assert!(p.taken().await.is_empty());
    let models: Value = p
        .http
        .get(format!("{}/api/client/chat/models", p.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["models"], json!([]), "the picker only offers usable models");
}

async fn provider(p: &Peer, server: &MockServer) {
    let (home, world) = (NetworkRef::Cluster("home".into()), NetworkRef::Cluster("world".into()));
    let friends = NetworkRef::Swarm("friends".into());
    let (stt, ocr) = ("/api/client/speech/transcribe", "/api/client/vision/ocr");
    let voice = json!({"audio_b64": "AAEC"});
    let image = json!({"image_b64": PNG});
    let own = json!({
        "speech": {"stt": {"url": server.uri(), "model": "w"}},
        "vision": {"enabled": false, "endpoint": {"url": format!("{}/vision", server.uri())}},
        "inference": {},
    });

    // Nothing is offered by default, even with engines available.
    p.put_config(own.clone()).await;
    assert!(policy::advertised_tasks(&p.state, &home).await.is_empty());
    assert_eq!(p.ask_as_member(&home, stt, voice.clone()).await["status"], 403);

    let share = json!({"speech_stt": true, "vision_ocr": true, "speech_tts": true,
                       "networks": [{"kind": "cluster", "id": "home"}, {"kind": "cluster", "id": "world"}]});
    p.put_config(json!({"inference": {"share": share.clone()}})).await;
    let names = |v: Vec<Value>| {
        v.iter()
            .map(|m| m["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    // TTS is shared but there is no TTS server here.
    assert_eq!(
        names(policy::advertised_tasks(&p.state, &home).await),
        ["mtrxai/vision-ocr", "mtrxai/speech-stt"]
    );
    assert!(policy::advertised_tasks(&p.state, &world).await.is_empty());
    assert!(policy::advertised_tasks(&p.state, &friends).await.is_empty());

    let r = p.ask_as_member(&home, stt, voice.clone()).await;
    assert_eq!(
        (r["status"].as_u64(), r["body"]["text"].as_str()),
        (Some(200), Some("local words")),
        "{r}"
    );
    assert_eq!(r["peer_id"], "me");
    let r = p.ask_as_member(&home, ocr, image.clone()).await;
    assert_eq!(r["body"]["text"], "local ocr", "{r}");
    for (net, path) in [
        (&world, stt),
        (&friends, stt),
        (&home, "/api/client/vision/detect"),
        (&home, "/api/client/vision/analyze"),
        (&home, "/api/client/agent/sessions"),
        (&home, "/api/client/agent/config"),
    ] {
        let r = p.ask_as_member(net, path, voice.clone()).await;
        assert_eq!(r["status"], 403, "{net:?} {path}: {r}");
    }

    // Backed by a cloud service: neither offered nor served, whatever this user allows for
    // themselves. And a member's request is never passed on to other peers.
    let mut cloud = own;
    cloud["speech"]["stt"]["url"] = json!("https://speech.example.com");
    cloud["vision"]["endpoint"]["url"] = json!("https://vision.example.com");
    cloud["inference"] = json!({
        "camera": {"private_peers": true, "cloud": true}, "voice": {"private_peers": true, "cloud": true},
        "trusted_networks": [{"kind": "cluster", "id": "home"}], "share": share,
    });
    p.put_config(cloud).await;
    p.taken().await;
    assert!(policy::advertised_tasks(&p.state, &home).await.is_empty());
    assert_eq!(p.ask_as_member(&home, stt, voice).await["status"], 503);
    assert_eq!(p.ask_as_member(&home, ocr, image).await["status"], 503);
    assert!(p.taken().await.is_empty());

    // Tasks are not chat models.
    let r = p
        .state
        .forward_network_stream("/v1/chat/completions", &json!({}), "mtrxai/vision-ocr", Some(&home))
        .await;
    assert!(r.is_err());
}
