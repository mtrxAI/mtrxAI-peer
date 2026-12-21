//! Camera vision model management over the HTTP API of a real peer process: the catalog and
//! accelerator in the status, accelerator validation, uploads, imports of custom models
//! (detection and OCR), using them, and deleting them.
//!
//! Without `MTRXAI_VISION_TEST_DIR` only the parts that need no ONNX Runtime run. With it (a
//! vision folder holding `onnxruntime-1.29.0/` and `models/` as the peer lays them out), the
//! imports run for real. `MTRXAI_VISION_TEST_YOLO` may point at a YOLO-style ONNX file with
//! Ultralytics `names` metadata (`helmet`, `vest`) that predicts one centred `vest`; the
//! detection import uses `models/dfine-s.onnx` and the OCR import the Latin recognizer files
//! (`models/ppocrv5-mobile-rec-latin.{onnx,yml}`) when present.

use base64::Engine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SAMPLE: &[u8] = include_bytes!("../../peer/src/agent_harness/vision/testdata/ocr_sample.png");

fn spawn_peer(data: &Path) -> (std::process::Child, String) {
    use std::io::BufRead;
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agent_link_node"))
        .env("MTRXAI_AGENT_DATA_DIR", data)
        .env("MTRXAI_CONFIG_PATH", data.join("client_config.json"))
        .env("MTRXAI_AGENT_LINK_PORT", "0")
        .env("MTRXAI_AGENT_LINK_RELAYS", "")
        .env_remove("ORT_DYLIB_PATH")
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

struct Peer {
    child: std::process::Child,
    url: String,
    http: reqwest::Client,
    vision_dir: PathBuf,
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

impl Peer {
    async fn get(&self, path: &str) -> Value {
        self.http
            .get(format!("{}{path}", self.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn send(&self, m: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut r = self.http.request(m, format!("{}{path}", self.url));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let st = r.status().as_u16();
        (st, r.json().await.unwrap_or(Value::Null))
    }

    async fn upload(&self, bytes: Vec<u8>) -> String {
        let r = self
            .http
            .put(format!("{}/api/client/vision/uploads", self.url))
            .body(bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        let v: Value = r.json().await.unwrap();
        v["upload_id"].as_str().unwrap().to_string()
    }

    async fn set_vision(&self, extra: Value) -> (u16, Value) {
        let mut v = json!({"models_dir": self.vision_dir, "auto_download": false, "accelerator": "cpu"});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.send(reqwest::Method::PUT, "/api/client/agent/config", Some(json!({"vision": v})))
            .await
    }
}

fn start(real: Option<&Path>) -> Peer {
    let tmp = std::env::temp_dir().join(format!("mtrxai-vision-models-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("peer");
    let vision_dir = tmp.join("vision");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(vision_dir.join("models")).unwrap();
    if let Some(real) = real {
        // Share the runtime; copy (link) only the model files the test reads.
        #[cfg(unix)]
        std::os::unix::fs::symlink(real.join("onnxruntime-1.29.0"), vision_dir.join("onnxruntime-1.29.0")).unwrap();
        if let Ok(rd) = std::fs::read_dir(real.join("models")) {
            for e in rd.flatten() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(e.path(), vision_dir.join("models").join(e.file_name()));
            }
        }
    }
    std::fs::write(
        data.join("agent_harness.json"),
        json!({"vision": {"models_dir": vision_dir, "auto_download": false, "accelerator": "cpu"}}).to_string(),
    )
    .unwrap();
    let (child, url) = spawn_peer(&data);
    Peer {
        child,
        url,
        http: reqwest::Client::new(),
        vision_dir,
    }
}

fn ids(status: &Value, key: &str) -> Vec<String> {
    status["engine"][key]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect()
}

fn img(extra: Value) -> Value {
    let mut v = json!({"image_b64": base64::engine::general_purpose::STANDARD.encode(SAMPLE), "mime": "image/png"});
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn catalog_accelerator_and_imports() {
    let real = std::env::var("MTRXAI_VISION_TEST_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from);
    let peer = start(real.as_deref());
    use reqwest::Method as M;

    // Catalog and accelerator are in the status.
    let st = peer.get("/api/client/vision/status").await;
    assert!(st["engine"]["detect_models"].is_array(), "{st}");
    let det = ids(&st, "detect_models");
    for id in ["rfdetr-nano-int8", "rfdetr-medium", "rfdetr-large", "dfine-s"] {
        assert!(det.contains(&id.to_string()), "{det:?}");
    }
    let ocr = ids(&st, "ocr_models");
    for id in ["ppocrv5-mobile-en", "ppocrv5-mobile-latin", "ppocrv5-server-multi"] {
        assert!(ocr.contains(&id.to_string()), "{ocr:?}");
    }
    assert_eq!(st["engine"]["accelerator"]["choice"], "cpu", "{st}");

    // Accelerator values are validated.
    let (code, body) = peer.set_vision(json!({"accelerator": "warp"})).await;
    assert_eq!(code, 400, "{body}");
    let (code, body) = peer.set_vision(json!({"accelerator": "AUTO"})).await;
    assert_eq!(code, 200, "{body}");
    let st = peer.get("/api/client/vision/status").await;
    assert_eq!(st["engine"]["accelerator"]["choice"], "auto");
    peer.set_vision(json!({})).await;

    // Bad imports are refused and leave nothing behind.
    let (code, body) = peer
        .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "detect", "name": " ", "model": {"upload_id": "x"}})))
        .await;
    assert_eq!(code, 400, "{body}");
    let up = peer.upload(b"not a model".to_vec()).await;
    let (code, body) = peer
        .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "detect", "name": "Broken", "model": {"upload_id": up}})))
        .await;
    assert_eq!(code, 400, "{body}");
    let left = std::fs::read_dir(peer.vision_dir.join("custom")).map(|r| r.count()).unwrap_or(0);
    assert_eq!(left, 0, "failed import left files");
    // Unknown models cannot be deleted; a built-in that is not downloaded frees nothing.
    let (code, _) = peer.send(M::DELETE, "/api/client/vision/models/custom-nope-123456", None).await;
    assert_eq!(code, 400);
    let (code, body) = peer.send(M::DELETE, "/api/client/vision/models/dfine-m", None).await;
    assert_eq!((code, body["freed_bytes"].as_u64()), (200, Some(0)), "{body}");

    let Some(real) = real else {
        eprintln!("MTRXAI_VISION_TEST_DIR not set: skipping real imports");
        return;
    };

    // YOLO-style import: format, size and labels come from the file's metadata.
    if let Ok(yolo) = std::env::var("MTRXAI_VISION_TEST_YOLO") {
        let up = peer.upload(std::fs::read(yolo).unwrap()).await;
        let (code, body) = peer
            .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "detect", "name": "Site safety", "model": {"upload_id": up}})))
            .await;
        assert_eq!(code, 200, "{body}");
        let m = &body["model"];
        assert_eq!((m["kind"].as_str(), m["format"].as_str(), m["input"].as_u64()), (Some("detect"), Some("yolo"), Some(640)), "{m}");
        assert_eq!(m["labels"], json!(["helmet", "vest"]));
        let id = m["id"].as_str().unwrap().to_string();
        let (code, body) = peer.set_vision(json!({"detect_model": id})).await;
        assert_eq!(code, 200, "{body}");
        let (code, d) = peer.send(M::POST, "/api/client/vision/detect", Some(img(json!({})))).await;
        assert_eq!(code, 200, "{d}");
        let dets = d["detections"].as_array().unwrap();
        assert_eq!(dets.len(), 1, "{d}");
        assert_eq!(dets[0]["label"], "vest");
        // 640×360 letterboxed into 640: centre (320, 320) → (0.5, 0.5); 128×64 px → 0.2 × 0.178.
        let b: Vec<f64> = dets[0]["box"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert!((b[0] - 0.4).abs() < 0.01 && (b[1] - 0.4111).abs() < 0.01, "{b:?}");
        assert!((b[2] - 0.2).abs() < 0.01 && (b[3] - 0.1778).abs() < 0.01, "{b:?}");
        // In use: cannot be deleted until another model is chosen.
        let (code, _) = peer.send(M::DELETE, &format!("/api/client/vision/models/{id}"), None).await;
        assert_eq!(code, 400);
        peer.set_vision(json!({})).await;
        let (code, body) = peer.send(M::DELETE, &format!("/api/client/vision/models/{id}"), None).await;
        assert_eq!(code, 200, "{body}");
        assert!(!ids(&body["status"], "detect_models").contains(&id));
    }

    // DETR import (a Hugging Face export): recognized from its outputs.
    let dfine = real.join("models/dfine-s.onnx");
    if dfine.is_file() {
        let up = peer.upload(std::fs::read(&dfine).unwrap()).await;
        let (code, body) = peer
            .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "detect", "name": "My D-FINE", "model": {"upload_id": up}})))
            .await;
        assert_eq!(code, 200, "{body}");
        let m = &body["model"];
        assert_eq!((m["format"].as_str(), m["preprocess"].as_str()), (Some("detr"), Some("unit")), "{m}");
        assert_eq!(m["labels"].as_array().unwrap().len(), 80);
    }

    // OCR import: a recognizer plus its dictionary (pasted), with the built-in text detector.
    let rec = real.join("models/ppocrv5-mobile-rec-latin.onnx");
    let yml = real.join("models/ppocrv5-mobile-rec-latin.yml");
    if rec.is_file() && yml.is_file() {
        let up = peer.upload(std::fs::read(&rec).unwrap()).await;
        let dict = std::fs::read_to_string(&yml).unwrap();
        // A dictionary that does not match the recognizer is refused.
        let (code, body) = peer
            .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "ocr", "name": "Bad dict", "model": {"upload_id": up}, "dict_text": "a\nb\n"})))
            .await;
        assert_eq!(code, 400, "{body}");
        let up = peer.upload(std::fs::read(&rec).unwrap()).await;
        let (code, body) = peer
            .send(M::POST, "/api/client/vision/models", Some(json!({"kind": "ocr", "name": "Latino", "model": {"upload_id": up}, "dict_text": dict, "languages": "Italiano"})))
            .await;
        assert_eq!(code, 200, "{body}");
        let id = body["model"]["id"].as_str().unwrap().to_string();
        let (code, body) = peer.set_vision(json!({"ocr_model": id})).await;
        assert_eq!(code, 200, "{body}");
        let (code, r) = peer.send(M::POST, "/api/client/vision/ocr", Some(img(json!({})))).await;
        assert_eq!(code, 200, "{r}");
        assert!(r["text"].as_str().unwrap().contains("4021"), "{r}");
        assert_eq!(r["model"], json!(id));
    }
}
