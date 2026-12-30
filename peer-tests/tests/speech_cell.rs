//! Speech-to-text on an inference cell, over HTTPS with the certificate the cell makes for itself.
//! The harness is process-wide, so everything runs in one test.

mod common;

use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// HTTPS with a self-signed certificate in front of `server`, as a cell has it.
async fn https_front(server: &MockServer) -> String {
    let made = rcgen::generate_simple_self_signed(vec!["llama-inference.local".to_string()]).unwrap();
    let key = tokio_rustls::rustls::pki_types::PrivateKeyDer::Pkcs8(made.key_pair.serialize_der().into());
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = tokio_rustls::rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let upstream = *server.address();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(conn).await else { return };
                let mut plain = TcpStream::connect(upstream).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut plain).await;
            });
        }
    });
    format!("https://127.0.0.1:{port}")
}

struct Peer {
    state: ProxyState,
    http: reqwest::Client,
    base: String,
}

impl Peer {
    async fn start(cell_url: &str) -> Self {
        let (proxy_tx, _) = mpsc::channel(1);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = ClientConfig {
            setup_complete: true,
            llm_servers: vec![LlmServerEntry {
                id: "cell".into(),
                kind: "inference-cell".into(),
                url: cell_url.into(),
                label: Some("icell".into()),
                attached: true,
                order: 0,
                source: "test".into(),
                api_type: None,
                models: Vec::new(),
                advertise_to_cluster: true,
            }],
            ..Default::default()
        };
        let (events, rooms, swarms) = common::test_notify_channels();
        let store = common::test_tx_store();
        store.put_server_api_key("cell", "cell-token", None, None).await.unwrap();
        let state = ProxyState::new(
            Arc::new(Mutex::new(common::test_app_state(proxy_tx))),
            Arc::new(RwLock::new(config.clone())),
            "127.0.0.1:8080".to_string(),
            port,
            "127.0.0.1".to_string(),
            events,
            rooms,
            swarms,
            true,
            store,
            common::test_peer_stats(),
            common::test_peer_registry(),
            common::test_moderation_channel(),
            &config,
        );
        state.llm_registry.inner.sync_from_config(&config).await.unwrap();
        let router = peer::agent_harness::api::router(state.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let peer = Self {
            state,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            base: format!("http://127.0.0.1:{port}"),
        };
        peer.reload().await;
        peer
    }

    async fn reload(&self) {
        let probe = peer::ollama_client::gpu_probe_mode();
        self.state.llm_registry.inner.rebuild_catalog(probe).await.unwrap();
    }

    async fn status(&self) -> Value {
        let url = format!("{}/api/client/speech/status", self.base);
        self.http.get(url).send().await.unwrap().json().await.unwrap()
    }

    async fn voice_server(&self, stt: Value) {
        let r = self
            .http
            .put(format!("{}/api/client/agent/config", self.base))
            .json(&json!({"speech": {"stt": stt}}))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    }

    async fn transcribe(&self) -> (u16, Value) {
        let r = self
            .http
            .post(format!("{}/api/client/speech/transcribe", self.base))
            .json(&json!({"audio_b64": "UklGRg==", "mime": "audio/wav"}))
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }
}

async fn mount_models(cell: &MockServer, models: Value) {
    cell.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": models })))
        .mount(cell)
        .await;
}

async fn mount_speech(cell: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .and(header("authorization", "Bearer cell-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text": "ciao"})))
        .mount(cell)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voice_uses_the_cell() {
    let data = std::env::temp_dir().join(format!("mtrxai-speech-cell-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));

    let cell = MockServer::start().await;
    let text = json!({"id": "text.gguf", "_status": {"loaded": true}});
    mount_models(&cell, json!([text])).await;
    let url = https_front(&cell).await;
    let p = Peer::start(&url).await;

    // No model for speech: say what to do instead of asking a model that cannot listen.
    let s = p.status().await;
    assert_eq!((&s["stt_local"], &s["cell_lacks_speech_model"]), (&json!(false), &json!(true)), "{s}");
    let (status, body) = p.transcribe().await;
    assert!(status == 502 && body.to_string().contains("no model that understands speech"), "{body}");

    // With one, the cell is the default: nothing to set.
    let speech = json!({"id": "asr.gguf", "_status": {"loaded": false}, "audio": true});
    mount_models(&cell, json!([text, speech])).await;
    mount_speech(&cell).await;
    p.reload().await;
    let s = p.status().await;
    assert_eq!(s["stt"], json!({"server": "icell", "url": url, "model": "asr.gguf", "automatic": true}));
    let (status, body) = p.transcribe().await;
    assert_eq!((status, &body["text"], &body["source"]), (200, &json!("ciao"), &json!("local")), "{body}");
    let sent = cell.received_requests().await.unwrap().pop().unwrap();
    assert!(String::from_utf8_lossy(&sent.body).contains("asr.gguf"));

    // The address of the cell typed in the voice settings works too, under any name of this
    // computer, with the token and the model the peer knows.
    p.voice_server(json!({"url": url.replace("127.0.0.1", "localhost"), "model": ""})).await;
    let s = p.status().await;
    assert_eq!((&s["stt"]["automatic"], &s["stt"]["model"]), (&json!(false), &json!("asr.gguf")), "{s}");
    let (status, body) = p.transcribe().await;
    assert_eq!((status, &body["text"]), (200, &json!("ciao")), "{body}");

    // A cell from before 0.7.1 has no such route.
    mount_models(&cell, json!([text, speech])).await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": "route not available on a sealed inference cell"})))
        .mount(&cell)
        .await;
    let (_, body) = p.transcribe().await;
    assert!(body.to_string().contains("0.7.1"), "{body}");

    // Self-signed certificates are refused when the user says so.
    p.voice_server(json!({"url": "", "model": ""})).await;
    p.state.client_config.write().await.ollama_tls_insecure = false;
    if std::env::var("MTRXAI_OLLAMA_TLS_INSECURE").is_err() {
        p.state.refresh_ollama_tls_client().await.unwrap();
        let (_, body) = p.transcribe().await;
        assert!(body.to_string().contains("certificate"), "{body}");
    }
    let _ = std::fs::remove_dir_all(&data);
}
