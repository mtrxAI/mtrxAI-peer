//! Camera vision: object detection, OCR and questions about images, for the mobile app's camera
//! view. Inference runs on peers, never on the phone's UI:
//!
//! 1. An external endpoint (`vision.endpoint`) if configured, else the built-in ONNX engines
//!    ([`engine`]: RF-DETR for detection, PP-OCRv5 for text) when this peer can run them.
//! 2. Otherwise paired remotes over the device link (the phone uses the desktop).
//!
//! Requests that arrived from another peer are served locally only (no re-forwarding). Vision is
//! never reachable over swarms: images stay on the user's own devices.
//!
//! `analyze` handles a tapped region: OCR only, a vision LLM only, OCR + vision LLM, or OCR text
//! sent to a text LLM. LLM calls go to this peer's own OpenAI-compatible proxy, so local backends,
//! icell and mesh models all work.

pub mod accel;
pub mod catalog;
pub mod custom;
pub mod detect;
pub mod fetch;
pub mod img;
pub mod ocr;

#[cfg(feature = "vision-onnx")]
pub mod engine;
#[cfg(not(feature = "vision-onnx"))]
#[path = "engine_stub.rs"]
pub mod engine;

use super::config::{RemotePeer, VisionConfig, VisionEndpoint};
use super::{harness, remote, AgentHarness};
use crate::llm_proxy::ProxyState;
use mtrxai_protocol::vision::{
    AnalyzeMode, AnalyzeRequest, AnalyzeResponse, DetectRequest, DetectResponse, OcrRequest, OcrResponse,
    MAX_IMAGE_B64, MAX_REMOTE_IMAGE_B64,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Instant;

const MAX_PROMPT_CHARS: usize = 4000;
const MAX_OCR_CONTEXT_CHARS: usize = 6000;

fn check_size(b64: &str) -> Result<(), String> {
    if b64.trim().is_empty() {
        return Err("image is empty".into());
    }
    if b64.len() > MAX_IMAGE_B64 {
        return Err("image is too large: send at most ~1.5 MB (resize to 1280 px)".into());
    }
    Ok(())
}

fn local_engines(cfg: &VisionConfig) -> bool {
    cfg.endpoint.is_configured() || (cfg.enabled && engine::supported(cfg))
}

fn paired(cfg: &VisionConfig, remotes: &[RemotePeer]) -> Vec<RemotePeer> {
    if cfg.use_paired_remotes {
        remotes.to_vec()
    } else {
        Vec::new()
    }
}

async fn call_endpoint<Req: Serialize, Res: DeserializeOwned>(
    h: &AgentHarness,
    ep: &VisionEndpoint,
    op: &str,
    req: &Req,
) -> Result<Res, String> {
    let url = format!("{}/{op}", ep.url.trim().trim_end_matches('/'));
    let mut r = h.http.post(&url).json(req);
    if let Some(k) = ep.api_key.as_ref().filter(|k| !k.is_empty()) {
        r = r.bearer_auth(k);
    }
    let res = r
        .send()
        .await
        .map_err(|e| format!("vision endpoint unreachable: {e}"))?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        let preview: String = text.chars().take(300).collect();
        return Err(format!("vision endpoint returned {status}: {preview}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("vision endpoint sent an invalid response: {e}"))
}

/// Try each paired remote in turn; `label` is set on the response's `source`.
async fn call_paired<Res: DeserializeOwned>(
    state: &ProxyState,
    remotes: &[RemotePeer],
    path: &str,
    body: &Value,
    errors: &mut Vec<String>,
) -> Option<(Res, String)> {
    for r in remotes {
        match remote::call_remote(state, r, "POST", path, Some(body)).await {
            Ok(res) if res.status < 300 => match serde_json::from_value::<Res>(res.body) {
                Ok(v) => return Some((v, format!("peer:{}", r.name))),
                Err(e) => errors.push(format!("peer:{}: invalid response ({e})", r.name)),
            },
            Ok(res) => {
                let msg = res
                    .body
                    .get("error")
                    .and_then(|e| e.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| res.body.to_string());
                errors.push(format!("peer:{}: {msg}", r.name));
            }
            Err(e) => errors.push(format!("peer:{}: {e}", r.name)),
        }
    }
    None
}

fn fail(what: &str, errors: Vec<String>) -> String {
    if errors.is_empty() {
        format!("no {what} available: enable the vision engines on this peer or pair with a desktop that has them")
    } else {
        format!("{what} failed: {}", errors.join("; "))
    }
}

pub async fn detect(state: &ProxyState, req: DetectRequest, from_remote: bool) -> Result<DetectResponse, String> {
    check_size(&req.image_b64)?;
    let h = harness(state);
    let (cfg, remotes) = {
        let c = h.config.read().await;
        (c.vision.clone(), c.remotes.clone())
    };
    let mut errors = Vec::new();
    if cfg.endpoint.is_configured() {
        match call_endpoint::<_, DetectResponse>(&h, &cfg.endpoint, "detect", &req).await {
            Ok(mut r) => {
                r.source = "endpoint".into();
                return Ok(r);
            }
            Err(e) => errors.push(format!("endpoint: {e}")),
        }
    } else if cfg.enabled && engine::supported(&cfg) {
        let image = img::decode_rgb(&req.image_b64)?;
        let only = req.classes.clone().unwrap_or_default();
        match engine::detect_local(&cfg, image, req.score_threshold, req.max_detections, only).await {
            Ok(r) => return Ok(r),
            Err(e) => errors.push(format!("local: {e}")),
        }
    }
    if from_remote {
        return Err(fail("object detection", errors));
    }
    if req.image_b64.len() > MAX_REMOTE_IMAGE_B64 {
        errors.push("image too large to send to a paired peer (resize to 640 px for detection)".into());
        return Err(fail("object detection", errors));
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    match call_paired::<DetectResponse>(
        state,
        &paired(&cfg, &remotes),
        "/api/client/vision/detect",
        &body,
        &mut errors,
    )
    .await
    {
        Some((mut r, label)) => {
            r.source = format!("{label} ({})", r.source);
            Ok(r)
        }
        None => Err(fail("object detection", errors)),
    }
}

async fn ocr_here(h: &AgentHarness, cfg: &VisionConfig, req: &OcrRequest) -> Result<OcrResponse, String> {
    if cfg.endpoint.is_configured() {
        let mut r: OcrResponse = call_endpoint(h, &cfg.endpoint, "ocr", req).await?;
        r.source = "endpoint".into();
        return Ok(r);
    }
    let image = img::decode_rgb(&req.image_b64)?;
    engine::ocr_local(cfg, image).await
}

pub async fn ocr(state: &ProxyState, req: OcrRequest, from_remote: bool) -> Result<OcrResponse, String> {
    check_size(&req.image_b64)?;
    let h = harness(state);
    let (cfg, remotes) = {
        let c = h.config.read().await;
        (c.vision.clone(), c.remotes.clone())
    };
    let mut errors = Vec::new();
    if local_engines(&cfg) {
        match ocr_here(&h, &cfg, &req).await {
            Ok(r) => return Ok(r),
            Err(e) => errors.push(format!("local: {e}")),
        }
    }
    if from_remote {
        return Err(fail("text recognition", errors));
    }
    if req.image_b64.len() > MAX_REMOTE_IMAGE_B64 {
        errors.push("image too large to send to a paired peer".into());
        return Err(fail("text recognition", errors));
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    match call_paired::<OcrResponse>(
        state,
        &paired(&cfg, &remotes),
        "/api/client/vision/ocr",
        &body,
        &mut errors,
    )
    .await
    {
        Some((mut r, label)) => {
            r.source = format!("{label} ({})", r.source);
            Ok(r)
        }
        None => Err(fail("text recognition", errors)),
    }
}

// ------------------------------------------------------------------ analyze (tap on a region)

/// Chat models this peer can reach (`/api/client/chat/models`), with their `vision` flag.
async fn chat_models(h: &AgentHarness) -> Vec<Value> {
    let mut req = h.http.get(format!("{}/api/client/chat/models", h.local_base_url()));
    if let Some(tok) = h.local_proxy_token().await {
        req = req.bearer_auth(tok);
    }
    let Ok(res) = req.send().await else { return Vec::new() };
    let Ok(v) = res.json::<Value>().await else {
        return Vec::new();
    };
    v.get("models").and_then(|m| m.as_array()).cloned().unwrap_or_default()
}

/// Model for an analyze request: explicit, then configured, then the first suitable one
/// (vision-capable for image modes; local before remote).
pub fn pick_model(
    models: &[Value],
    requested: Option<&str>,
    configured: Option<&str>,
    need_vision: bool,
) -> Option<String> {
    let name = |m: &Value| m.get("name").and_then(|n| n.as_str()).map(str::to_string);
    let has = |n: &str| models.iter().any(|m| m.get("name").and_then(|x| x.as_str()) == Some(n));
    for want in [requested, configured]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
    {
        if has(want) || models.is_empty() {
            return Some(want.to_string());
        }
    }
    let is_vision = |m: &Value| m.get("vision").and_then(|v| v.as_bool()) == Some(true);
    let is_local = |m: &Value| m.get("location").and_then(|v| v.as_str()) == Some("local");
    let mut candidates: Vec<&Value> = models.iter().filter(|m| !need_vision || is_vision(m)).collect();
    candidates.sort_by_key(|m| !is_local(m));
    candidates.first().and_then(|m| name(m))
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

/// The user-turn text for the LLM.
pub fn build_prompt(mode: AnalyzeMode, prompt: Option<&str>, label: Option<&str>, ocr_text: Option<&str>) -> String {
    let subject = label
        .filter(|l| !l.trim().is_empty())
        .map(|l| format!(" (detected as \"{}\")", l.trim()));
    let ask = prompt
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| clip(p, MAX_PROMPT_CHARS))
        .unwrap_or_else(|| match mode {
            AnalyzeMode::OcrTextLlm => {
                "Explain what this text says and list the key details (names, numbers, dates, instructions)."
                    .to_string()
            }
            _ => "Describe this in detail: what it is, notable features and anything useful to know about it."
                .to_string(),
        });
    let mut out = match mode {
        AnalyzeMode::OcrTextLlm => format!(
            "The following text was read with OCR from a photo{} taken with a phone camera. OCR can contain mistakes.\n\n{ask}",
            subject.unwrap_or_default()
        ),
        _ => format!("This image is a region of a phone camera frame{}.\n\n{ask}", subject.unwrap_or_default()),
    };
    if let Some(t) = ocr_text.map(str::trim).filter(|t| !t.is_empty()) {
        out.push_str(&format!(
            "\n\nText recognized in the image (OCR):\n\"\"\"\n{}\n\"\"\"",
            clip(t, MAX_OCR_CONTEXT_CHARS)
        ));
    } else if mode == AnalyzeMode::OcrTextLlm {
        out.push_str("\n\n(No text was recognized.)");
    }
    out
}

fn message_text(msg: &Value) -> String {
    match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

async fn ask_llm(h: &AgentHarness, model: &str, text: String, image: Option<(&str, &str)>) -> Result<String, String> {
    let content = match image {
        Some((b64, mime)) => json!([
            {"type": "text", "text": text},
            {"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}},
        ]),
        None => json!(text),
    };
    let body = json!({
        "model": model,
        "stream": false,
        "messages": [
            {"role": "system", "content": "You help a user understand what their phone camera sees. Be concise and concrete. Answer in the language of the user's question (English by default)."},
            {"role": "user", "content": content},
        ],
    });
    let mut req = h
        .http
        .post(format!("{}/v1/chat/completions", h.local_base_url()))
        .json(&body);
    if let Some(tok) = h.local_proxy_token().await {
        req = req.bearer_auth(tok);
    }
    let res = req.send().await.map_err(|e| format!("model request failed: {e}"))?;
    let status = res.status();
    let raw = res.text().await.unwrap_or_default();
    if !status.is_success() {
        let preview: String = raw.chars().take(400).collect();
        return Err(format!("model {model} returned {status}: {preview}"));
    }
    let parsed = crate::agent_compat::parse_chat_response_body(&raw);
    if let Some(err) = parsed.get("error") {
        return Err(format!("model error: {err}"));
    }
    let msg = parsed.pointer("/choices/0/message").cloned().unwrap_or(Value::Null);
    let text = message_text(&msg);
    if text.trim().is_empty() {
        return Err(format!("model {model} returned an empty answer"));
    }
    Ok(text.trim().to_string())
}

async fn analyze_here(
    h: &AgentHarness,
    cfg: &VisionConfig,
    req: &AnalyzeRequest,
    model: Option<String>,
) -> Result<AnalyzeResponse, String> {
    let started = Instant::now();
    let mode = req.mode;
    let ocr = if mode.needs_ocr() {
        Some(
            ocr_here(
                h,
                cfg,
                &OcrRequest {
                    image_b64: req.image_b64.clone(),
                    mime: req.mime.clone(),
                },
            )
            .await?,
        )
    } else {
        None
    };
    let mut answer = None;
    if mode.needs_llm() {
        let model = model.ok_or("no chat model available")?;
        let text = build_prompt(
            mode,
            req.prompt.as_deref(),
            req.label.as_deref(),
            ocr.as_ref().map(|o| o.text.as_str()),
        );
        let (b64, mime) = img::split_data_url(&req.image_b64, req.mime.as_deref());
        let image = mode.needs_vision_llm().then_some((b64, mime.as_str()));
        answer = Some(ask_llm(h, &model, text, image).await?);
        return Ok(AnalyzeResponse {
            mode,
            ocr,
            answer,
            model: Some(model),
            source: "local".into(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }
    Ok(AnalyzeResponse {
        mode,
        ocr,
        answer,
        model: None,
        source: "local".into(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

pub async fn analyze(state: &ProxyState, req: AnalyzeRequest, from_remote: bool) -> Result<AnalyzeResponse, String> {
    check_size(&req.image_b64)?;
    let h = harness(state);
    let (cfg, remotes) = {
        let c = h.config.read().await;
        (c.vision.clone(), c.remotes.clone())
    };
    let mode = req.mode;
    let mut errors = Vec::new();

    let ocr_ok = !mode.needs_ocr() || local_engines(&cfg);
    let model = if mode.needs_llm() {
        let models = chat_models(&h).await;
        let configured = if mode.needs_vision_llm() {
            cfg.chat_model.as_deref()
        } else {
            cfg.text_model.as_deref().or(cfg.chat_model.as_deref())
        };
        let m = pick_model(&models, req.model.as_deref(), configured, mode.needs_vision_llm());
        if m.is_none() {
            errors.push(if mode.needs_vision_llm() {
                "local: no chat model that accepts images (pick one in Camera settings)".to_string()
            } else {
                "local: no chat model available".to_string()
            });
        }
        m
    } else {
        None
    };
    let llm_ok = !mode.needs_llm() || model.is_some();
    if !ocr_ok {
        errors.push("local: no OCR engine on this peer".into());
    }

    if ocr_ok && llm_ok {
        match analyze_here(&h, &cfg, &req, model).await {
            Ok(r) => return Ok(r),
            Err(e) => errors.push(format!("local: {e}")),
        }
    }
    if from_remote {
        return Err(fail("image analysis", errors));
    }
    if req.image_b64.len() > MAX_REMOTE_IMAGE_B64 {
        errors.push("image too large to send to a paired peer".into());
        return Err(fail("image analysis", errors));
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    match call_paired::<AnalyzeResponse>(
        state,
        &paired(&cfg, &remotes),
        "/api/client/vision/analyze",
        &body,
        &mut errors,
    )
    .await
    {
        Some((mut r, label)) => {
            r.source = format!("{label} ({})", r.source);
            Ok(r)
        }
        None => Err(fail("image analysis", errors)),
    }
}

pub async fn status(state: &ProxyState) -> Value {
    let h = harness(state);
    let (cfg, remotes) = {
        let c = h.config.read().await;
        (c.vision.clone(), c.remotes.clone())
    };
    json!({
        "enabled": cfg.enabled,
        "endpoint": cfg.endpoint.is_configured(),
        "local_available": local_engines(&cfg),
        "engine": engine::status(&cfg).await,
        "use_paired_remotes": cfg.use_paired_remotes,
        "paired_remotes": remotes.iter().map(|r| json!({"remote_id": r.remote_id, "name": r.name})).collect::<Vec<_>>(),
        "chat_model": cfg.chat_model,
        "text_model": cfg.text_model,
        "score_threshold": cfg.score_threshold,
        "limits": {"max_image_b64": MAX_IMAGE_B64, "max_remote_image_b64": MAX_REMOTE_IMAGE_B64},
    })
}

/// Import a custom model (see [`custom`]); returns the refreshed status.
pub async fn import(state: &ProxyState, req: custom::ImportRequest) -> Result<Value, String> {
    let h = harness(state);
    let cfg = h.config.read().await.vision.clone();
    let m = custom::import(&cfg, req).await?;
    Ok(json!({"model": m, "status": status(state).await}))
}

/// Delete an imported model, or free the disk space of a downloaded built-in one.
pub async fn delete_model(state: &ProxyState, id: &str) -> Result<Value, String> {
    let h = harness(state);
    let cfg = h.config.read().await.vision.clone();
    let dir = catalog::vision_dir(&cfg);
    let in_use = id == cfg.detect_model || id == cfg.ocr_model;
    if id.starts_with("custom-") {
        if in_use {
            return Err("this model is in use: choose another one and save first".into());
        }
        if !custom::delete(&dir, id)? {
            return Err(format!("unknown model {id}"));
        }
        engine::forget(id).await;
        return Ok(json!({"deleted": id, "status": status(state).await}));
    }
    let files: Vec<catalog::ModelFile> = if let Some(m) = catalog::builtin_detect_models().into_iter().find(|m| m.id == id) {
        vec![m.onnx]
    } else if let Some(m) = catalog::builtin_ocr_models().into_iter().find(|m| m.id == id) {
        vec![m.det, m.rec, m.dict]
    } else {
        return Err(format!("unknown model {id}"));
    };
    // Keep files that the selected models (other than this one) still use.
    let mut keep: Vec<String> = Vec::new();
    if let Some(m) = catalog::detect_model(&dir, &cfg.detect_model).filter(|m| m.id != id) {
        keep.push(m.onnx.file);
    }
    if let Some(m) = catalog::ocr_model(&dir, &cfg.ocr_model).filter(|m| m.id != id) {
        keep.extend([m.det.file, m.rec.file, m.dict.file]);
    }
    engine::forget(id).await;
    let mut freed = 0u64;
    for f in files.iter().filter(|f| !keep.contains(&f.file)) {
        let p = f.path(&dir);
        if let Ok(md) = tokio::fs::metadata(&p).await {
            tokio::fs::remove_file(&p)
                .await
                .map_err(|e| format!("cannot delete {}: {e}", p.display()))?;
            freed += md.len();
        }
    }
    Ok(json!({"deleted": id, "freed_bytes": freed, "status": status(state).await}))
}

/// Download and load the engines (the UI's "Prepare" button).
pub async fn prepare(state: &ProxyState) -> Result<Value, String> {
    let h = harness(state);
    let cfg = h.config.read().await.vision.clone();
    if !cfg.enabled {
        return Err("vision engines are disabled on this peer".into());
    }
    engine::prepare(&cfg).await?;
    Ok(engine::status(&cfg).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, location: &str, vision: Option<bool>) -> Value {
        let mut v = json!({"name": name, "location": location});
        if let Some(b) = vision {
            v["vision"] = json!(b);
        }
        v
    }

    #[test]
    fn picks_models() {
        let models = vec![
            m("llama3", "local", Some(false)),
            m("gpt-4o", "remote", Some(true)),
            m("gemma3", "local", Some(true)),
        ];
        assert_eq!(pick_model(&models, None, None, true).as_deref(), Some("gemma3"));
        assert_eq!(pick_model(&models, None, None, false).as_deref(), Some("llama3"));
        assert_eq!(
            pick_model(&models, Some("gpt-4o"), Some("gemma3"), true).as_deref(),
            Some("gpt-4o")
        );
        assert_eq!(
            pick_model(&models, Some("missing"), Some("gemma3"), true).as_deref(),
            Some("gemma3")
        );
        assert_eq!(pick_model(&[m("llama3", "local", None)], None, None, true), None);
        // No catalog (e.g. list unavailable): trust an explicit name.
        assert_eq!(pick_model(&[], Some("x"), None, true).as_deref(), Some("x"));
    }

    #[test]
    fn prompts_carry_label_and_ocr_text() {
        let p = build_prompt(AnalyzeMode::OcrLlm, None, Some("bottle"), Some("SPARKLING WATER 1.5L"));
        assert!(p.contains("\"bottle\"") && p.contains("SPARKLING WATER 1.5L") && p.contains("Describe"));
        let t = build_prompt(
            AnalyzeMode::OcrTextLlm,
            Some("What is the price?"),
            None,
            Some("TOTAL 12.50"),
        );
        assert!(t.starts_with("The following text was read with OCR") && t.contains("What is the price?"));
        let e = build_prompt(AnalyzeMode::OcrTextLlm, None, None, Some("  "));
        assert!(e.contains("No text was recognized"));
        assert!(!build_prompt(AnalyzeMode::Llm, Some("hi"), None, None).contains("OCR"));
    }

    #[test]
    fn message_text_handles_parts() {
        assert_eq!(message_text(&json!({"content": "a"})), "a");
        assert_eq!(
            message_text(&json!({"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]})),
            "ab"
        );
    }
}
