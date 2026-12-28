//! End-to-end camera vision test: a "phone" (child process, no vision engines) sends camera
//! frames to its paired "desktop" (this process) over the real device link. The desktop runs
//! detection/OCR (real ONNX engines when `MTRXAI_VISION_TEST_DIR` points at a vision folder,
//! otherwise a mock vision endpoint) and the LLM step through its own proxy to a mock Ollama.

mod common;

use base64::Engine;
use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const SAMPLE: &[u8] = include_bytes!("../../peer/src/agent_harness/vision/testdata/ocr_sample.png");

fn proxy_state(server_uri: &str, port: u16) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(test_app_state(proxy_cmd_tx)));
    let client_config = ClientConfig {
        setup_complete: true,
        peer_id: Some("desk-peer".to_string()),
        service_name: Some("Desk".into()),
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

/// Mock chat model: answers with what it received (model, whether an image was attached, the
/// user text), so the test can check how each analyze mode composed the request.
fn echo_chat(req: &Request) -> ResponseTemplate {
    let v: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let user = v["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or(Value::Null);
    let (text, image) = match &user["content"] {
        Value::String(s) => (s.clone(), false),
        Value::Array(parts) => (
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join(""),
            parts.iter().any(|p| {
                p["type"] == "image_url"
                    && p["image_url"]["url"]
                        .as_str()
                        .map(|u| u.starts_with("data:image/png;base64,"))
                        .unwrap_or(false)
            }),
        ),
        _ => (String::new(), false),
    };
    let answer = format!(
        "model={} image={} text={}",
        v["model"].as_str().unwrap_or(""),
        image,
        text
    );
    ResponseTemplate::new(200).set_body_json(json!({
        "id": "v", "object": "chat.completion", "model": v["model"],
        "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": answer}}]
    }))
}

fn spawn_phone(tmp: &std::path::Path) -> (std::process::Child, String) {
    use std::io::BufRead;
    let data = tmp.join("phone");
    std::fs::create_dir_all(&data).unwrap();
    // The phone has no engines: everything must go to the paired desktop.
    std::fs::write(
        data.join("agent_harness.json"),
        json!({"vision": {"enabled": false}}).to_string(),
    )
    .unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agent_link_node"))
        .env("MTRXAI_AGENT_DATA_DIR", &data)
        .env("MTRXAI_CONFIG_PATH", data.join("client_config.json"))
        .env("MTRXAI_AGENT_LINK_PORT", "0")
        .env("MTRXAI_AGENT_LINK_RELAYS", "")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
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
    (child, format!("http://127.0.0.1:{port}"))
}

async fn post(http: &reqwest::Client, url: String, body: Value) -> (u16, Value) {
    let r = http.post(url).json(&body).send().await.unwrap();
    let st = r.status().as_u16();
    (st, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phone_uses_desktop_for_detection_ocr_and_llm() {
    let real = std::env::var("MTRXAI_VISION_TEST_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty());
    let tmp = std::env::temp_dir().join(format!("mtrxai-vision-e2e-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("desktop");
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [
            {"name": "llama3", "modified_at": "2024-01-01T00:00:00Z"},
            {"name": "llava", "modified_at": "2024-01-01T00:00:00Z"},
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(echo_chat)
        .mount(&server)
        .await;
    // Mock vision endpoint (used when no real models are available).
    Mock::given(method("POST"))
        .and(path("/vision/detect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "detections": [{"label": "book", "score": 0.9, "box": [0.05, 0.1, 0.9, 0.8]}],
            "width": 640, "height": 360, "model": "mock", "source": "x", "elapsed_ms": 1
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/vision/ocr"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "lines": [{"text": "Order #4021 - total 12.50 EUR", "score": 0.99,
                       "polygon": [[0.06, 0.54], [0.88, 0.54], [0.88, 0.63], [0.06, 0.63]]}],
            "text": "Order #4021 - total 12.50 EUR", "model": "mock", "source": "x", "elapsed_ms": 1
        })))
        .mount(&server)
        .await;

    let vision = match &real {
        Some(dir) => json!({"models_dir": dir, "auto_download": false, "text_model": "llama3"}),
        None => json!({"endpoint": {"url": format!("{}/vision", server.uri())}, "text_model": "llama3"}),
    };
    std::fs::write(data.join("agent_harness.json"), json!({"vision": vision}).to_string()).unwrap();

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
        // Ollama reports vision support in `capabilities` (from /api/show).
        for m in app.local_models_full.iter_mut() {
            if m["name"] == "llava" {
                m["capabilities"] = json!(["completion", "vision"]);
            }
        }
    }
    peer::agent_harness::link::spawn(state.clone());
    let app = peer::api::router(state.clone())
        .merge(peer::agent_harness::api::router(state.clone()))
        .merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let desk = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap();

    // The desktop's model list marks the vision model.
    let models: Value = http
        .get(format!("{desk}/api/client/chat/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let llava = models["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "llava")
        .cloned()
        .unwrap();
    assert_eq!(llava["vision"], true, "{models}");

    // Pair the phone with the desktop.
    let (mut child, phone) = spawn_phone(&tmp);
    let mut code = String::new();
    for _ in 0..50 {
        let (_, v) = post(
            &http,
            format!("{desk}/api/client/agent/pairing"),
            json!({"name": "Phone"}),
        )
        .await;
        if let Some(c) = v["code"].as_str() {
            code = c.to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(!code.is_empty(), "no pairing code");
    let (st, paired) = post(
        &http,
        format!("{phone}/api/client/agent/remotes"),
        json!({"code": code}),
    )
    .await;
    assert_eq!(st, 200, "{paired}");
    assert!(
        paired["warning"].is_null(),
        "first contact over the link failed: {paired}"
    );

    let status: Value = http
        .get(format!("{phone}/api/client/vision/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["local_available"], false, "{status}");
    assert_eq!(status["paired_remotes"].as_array().unwrap().len(), 1);

    let b64 = base64::engine::general_purpose::STANDARD.encode(SAMPLE);
    let img = |extra: Value| {
        let mut v = json!({"image_b64": b64, "mime": "image/png"});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };

    // Detection from the phone runs on the desktop.
    let (st, det) = post(
        &http,
        format!("{phone}/api/client/vision/detect"),
        img(json!({"score_threshold": 0.05})),
    )
    .await;
    assert_eq!(st, 200, "{det}");
    assert!(det["source"].as_str().unwrap().starts_with("peer:"), "{det}");
    assert_eq!(det["width"], 640);
    for d in det["detections"].as_array().unwrap() {
        assert!(
            d["box"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| (0.0..=1.0).contains(&v.as_f64().unwrap())),
            "{d}"
        );
    }

    // OCR from the phone.
    let (st, ocr) = post(&http, format!("{phone}/api/client/vision/ocr"), img(json!({}))).await;
    assert_eq!(st, 200, "{ocr}");
    assert!(
        ocr["text"].as_str().unwrap().contains("Order #4021 - total 12.50 EUR"),
        "{ocr}"
    );
    assert!(ocr["source"].as_str().unwrap().starts_with("peer:"));

    let analyze = |mode: &'static str, extra: Value| {
        let http = http.clone();
        let url = format!("{phone}/api/client/vision/analyze");
        let mut body = img(json!({"mode": mode, "label": "book"}));
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        async move { post(&http, url, body).await }
    };

    // 1. OCR only: no LLM call.
    let (st, r) = analyze("ocr", json!({})).await;
    assert_eq!(st, 200, "{r}");
    assert!(
        r["answer"].is_null() && r["ocr"]["text"].as_str().unwrap().contains("12.50"),
        "{r}"
    );

    // 2. LLM only: the vision model sees the image, no OCR.
    let (st, r) = analyze("llm", json!({"prompt": "What is this?"})).await;
    assert_eq!(st, 200, "{r}");
    let a = r["answer"].as_str().unwrap();
    assert!(
        a.starts_with("model=llava image=true") && a.contains("What is this?") && a.contains("\"book\""),
        "{a}"
    );
    assert!(r["ocr"].is_null());
    assert_eq!(r["model"], "llava");

    // 3. OCR + vision LLM: image and recognized text.
    let (st, r) = analyze("ocr_llm", json!({})).await;
    assert_eq!(st, 200, "{r}");
    let a = r["answer"].as_str().unwrap();
    assert!(
        a.starts_with("model=llava image=true") && a.contains("Order #4021 - total 12.50 EUR"),
        "{a}"
    );
    assert!(r["ocr"]["text"].as_str().unwrap().contains("12.50"));

    // 4. OCR text to a text model: no image.
    let (st, r) = analyze("ocr_text_llm", json!({"prompt": "What is the total?"})).await;
    assert_eq!(st, 200, "{r}");
    let a = r["answer"].as_str().unwrap();
    assert!(
        a.starts_with("model=llama3 image=false") && a.contains("What is the total?") && a.contains("12.50"),
        "{a}"
    );
    assert!(r["source"].as_str().unwrap().starts_with("peer:"));

    // An explicit non-vision model for an image mode is honoured (the user chose it).
    let (st, r) = analyze("llm", json!({"model": "llama3"})).await;
    assert_eq!(st, 200, "{r}");
    assert!(r["answer"].as_str().unwrap().starts_with("model=llama3 image=true"));

    // The phone can be told to use one device only.
    let get = |url: String| {
        let http = http.clone();
        async move { http.get(url).send().await.unwrap().json::<Value>().await.unwrap() }
    };
    let set_vision = |change: Value| {
        let http = http.clone();
        let url = format!("{phone}/api/client/agent/config");
        async move {
            let mut cfg: Value = http.get(&url).send().await.unwrap().json().await.unwrap();
            let vision = cfg["vision"].as_object_mut().unwrap();
            vision.extend(change.as_object().unwrap().clone());
            let r = http.put(&url).json(&json!({"vision": vision})).send().await.unwrap();
            assert_eq!(r.status().as_u16(), 200);
        }
    };
    let status_url = format!("{phone}/api/client/vision/status");
    let desk_id = get(status_url.clone()).await["paired_remotes"][0]["remote_id"].clone();
    // A vision server of the phone that must not be used once the desktop is chosen.
    let own = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/detect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "detections": [], "width": 1, "height": 1, "model": "phone", "source": "x", "elapsed_ms": 1
        })))
        .mount(&own)
        .await;
    set_vision(json!({"endpoint": {"url": own.uri()}})).await;
    let detect = || post(&http, format!("{phone}/api/client/vision/detect"), img(json!({})));
    let (_, r) = detect().await;
    assert_eq!(r["source"], "endpoint", "{r}");
    set_vision(json!({"run_on_remote": desk_id})).await;
    assert_eq!(get(status_url.clone()).await["run_on_remote"], desk_id);
    let (st, r) = detect().await;
    assert_eq!(st, 200, "{r}");
    assert!(r["source"].as_str().unwrap().starts_with("peer:"), "{r}");
    let (st, r) = analyze("ocr_llm", json!({})).await;
    assert_eq!(st, 200, "{r}");
    assert!(r["source"].as_str().unwrap().starts_with("peer:"), "{r}");
    // Paired devices off wins over the choice; an unknown device is dropped.
    set_vision(json!({"use_paired_remotes": false})).await;
    assert_eq!(detect().await.1["source"], "endpoint");
    set_vision(json!({"use_paired_remotes": true, "run_on_remote": "gone"})).await;
    assert!(get(status_url.clone()).await["run_on_remote"].is_null());
    // The chosen device does not answer: an error that names the setting, no fallback.
    set_vision(json!({"run_on_remote": desk_id})).await;
    let devices = get(format!("{desk}/api/client/agent/config")).await["paired_devices"].clone();
    let device_id = devices[0]["device_id"].as_str().unwrap();
    let r = http.delete(format!("{desk}/api/client/agent/devices/{device_id}")).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let (st, r) = detect().await;
    assert_ne!(st, 200, "{r}");
    assert!(r["error"].as_str().unwrap().contains("Where it runs"), "{r}");

    // Oversized images are refused before any inference.
    let big = "A".repeat(2 * 1024 * 1024 + 10);
    let (st, r) = post(
        &http,
        format!("{phone}/api/client/vision/detect"),
        json!({"image_b64": big}),
    )
    .await;
    assert_eq!(st, 400, "{r}");

    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&tmp);
}
