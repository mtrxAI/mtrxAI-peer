//! Speech-to-text and text-to-speech for voice commands.
//!
//! Like LLMs, speech runs either on a local OpenAI-compatible server (speaches/faster-whisper,
//! whisper.cpp server, LocalAI, Kokoro-FastAPI, openedai-speech, …) or on another peer: a paired
//! remote (e.g. the desktop driving the phone) or, if the user allows it for voice, members of
//! their private clusters and swarms that share their speech services. A cloud server needs its own
//! permission ([`super::policy`]).
//!
//! Without a speech-to-text server of its own, the peer uses an attached inference cell that has a
//! model which understands speech ([`own_stt`]).

use super::config::{RemotePeer, SpeechEndpoint};
use super::policy::{self, Caller, DataKind, NetworkRef, Scope, Task};
use super::remote;
use crate::client_config::is_inference_cell_kind;
use crate::llm_proxy::ProxyState;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

/// Raw audio limit (bytes) for transcription; remote calls must also fit the swarm request cap.
pub const MAX_AUDIO_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REMOTE_AUDIO_B64: usize = 480 * 1024;
pub const MAX_TTS_CHARS: usize = 4000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscribeRequest {
    pub audio_b64: String,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscribeResponse {
    pub text: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SynthesizeRequest {
    pub text: String,
    #[serde(default)]
    pub voice: Option<String>,
    /// mp3 (default), wav, opus, aac, flac
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SynthesizeResponse {
    pub audio_b64: String,
    pub mime: String,
    pub source: String,
}

pub fn endpoint_url(base: &str, path: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/v1") {
        format!("{b}{path}")
    } else {
        format!("{b}/v1{path}")
    }
}

fn extension_for_mime(mime: &str) -> &'static str {
    let m = mime.split(';').next().unwrap_or("").trim();
    match m {
        "audio/webm" | "video/webm" => "webm",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/flac" => "flac",
        _ => "webm",
    }
}

pub fn mime_for_format(fmt: &str) -> &'static str {
    match fmt {
        "wav" => "audio/wav",
        "opus" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "pcm" => "audio/L16",
        _ => "audio/mpeg",
    }
}

pub fn decode_audio(b64: &str) -> Result<Vec<u8>, String> {
    let raw = b64.split_once("base64,").map(|(_, r)| r).unwrap_or(b64).trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .map_err(|_| "audio_b64 is not valid base64".to_string())?;
    if bytes.is_empty() {
        return Err("audio is empty".into());
    }
    if bytes.len() > MAX_AUDIO_BYTES {
        return Err("audio is too long".into());
    }
    Ok(bytes)
}

/// The server where this peer turns speech into text.
pub struct SttServer {
    ep: SpeechEndpoint,
    http: reqwest::Client,
    /// An inference cell: its name for the user.
    cell: Option<String>,
    /// Chosen by the peer, not in the voice settings.
    pub automatic: bool,
}

impl SttServer {
    pub fn is_cloud(&self) -> bool {
        policy::endpoint_is_cloud(&self.ep.url)
    }

    /// What the settings page shows; never the key.
    pub fn view(&self) -> Value {
        json!({"server": self.cell, "url": self.ep.url, "model": self.ep.model, "automatic": self.automatic})
    }
}

/// Host and port, with one name for this computer.
fn origin(url: &str) -> Option<(String, u16)> {
    let u = reqwest::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = if is_loopback(&host) { "localhost".to_string() } else { host };
    Some((host, u.port_or_known_default()?))
}

fn is_loopback(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare == "localhost" || bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The model of server `id` that understands speech: one in memory first, then one made for speech
/// only, so that a chat model is not unloaded or loaded without need.
fn speech_model(models: &[Value], id: &str) -> Option<String> {
    let flag = |m: &Value, k: &str| m.get(k).and_then(Value::as_bool) == Some(true);
    models
        .iter()
        .filter(|m| flag(m, "audio") && m.get("_source_server").and_then(Value::as_str) == Some(id))
        .min_by_key(|m| (m.pointer("/_status/loaded") != Some(&json!(true)), flag(m, "vision")))
        .and_then(|m| m.get("name")?.as_str().map(str::to_string))
}

/// The client for a server of the user. Cells make their own certificate, so the servers under LLM
/// servers and on this computer follow "Accept self-signed TLS on LLM servers".
async fn client_for(state: &ProxyState, url: &str) -> reqwest::Client {
    let at = origin(url);
    let own = at.as_ref().is_some_and(|(host, _)| host == "localhost")
        || at.is_some() && state.client_config.read().await.llm_servers.iter().any(|s| origin(&s.url) == at);
    if own {
        state.ollama_http_client.read().await.clone()
    } else {
        super::harness(state).http.clone()
    }
}

/// The server in the voice settings, else the first attached cell with a model for speech.
pub async fn own_stt(state: &ProxyState, ep: &SpeechEndpoint) -> Option<SttServer> {
    let registry = &state.llm_registry.inner;
    let mut cells: Vec<_> = {
        let cfg = state.client_config.read().await;
        cfg.llm_servers.iter().filter(|s| is_inference_cell_kind(&s.kind)).cloned().collect()
    };
    cells.sort_by_key(|s| s.order);
    let models = registry.merged_catalog().await.map(|c| c.models).unwrap_or_default();
    let name = |label: &Option<String>| label.clone().unwrap_or_else(|| "icell".into());

    if ep.is_configured() {
        let mut ep = ep.clone();
        let at = origin(&ep.url);
        let cell = cells.iter().find(|s| at.is_some() && origin(&s.url) == at);
        if let Some(cell) = cell {
            if ep.model.trim().is_empty() {
                ep.model = speech_model(&models, &cell.id).unwrap_or_default();
            }
            if ep.api_key.as_deref().unwrap_or("").is_empty() {
                let backend = registry.backend_for_server(&cell.id).await;
                ep.api_key = backend.and_then(|b| b.api_key().map(str::to_string));
            }
        }
        return Some(SttServer {
            http: client_for(state, &ep.url).await,
            cell: cell.map(|c| name(&c.label)),
            automatic: false,
            ep,
        });
    }
    for cell in cells.iter().filter(|s| s.attached) {
        let Some(model) = speech_model(&models, &cell.id) else { continue };
        let Some(backend) = registry.backend_for_server(&cell.id).await else { continue };
        return Some(SttServer {
            ep: SpeechEndpoint {
                url: backend.base_url().to_string(),
                model,
                api_key: backend.api_key().map(str::to_string),
                voice: None,
            },
            http: backend.client().clone(),
            cell: Some(name(&cell.label)),
            automatic: true,
        });
    }
    None
}

/// An inference cell is attached.
pub async fn has_cell(state: &ProxyState) -> bool {
    let cfg = state.client_config.read().await;
    cfg.llm_servers.iter().any(|s| s.attached && is_inference_cell_kind(&s.kind))
}

const NO_SPEECH_MODEL: &str = "the icell has no model that understands speech: download one in Models, such as ggml-org/Qwen3-ASR-0.6B-GGUF, and update the icell if it is older than 0.7.1";

async fn transcribe_local(
    server: &SttServer,
    req: &TranscribeRequest,
    default_language: Option<&str>,
) -> Result<String, String> {
    let ep = &server.ep;
    if server.cell.is_some() && ep.model.trim().is_empty() {
        return Err(NO_SPEECH_MODEL.into());
    }
    let bytes = decode_audio(&req.audio_b64)?;
    let mime = req.mime.clone().unwrap_or_else(|| "audio/webm".into());
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(format!("voice.{}", extension_for_mime(&mime)))
        .mime_str(mime.split(';').next().unwrap_or("audio/webm"))
        .map_err(|e| e.to_string())?;
    let model = if ep.model.trim().is_empty() { "whisper-1".to_string() } else { ep.model.clone() };
    let mut form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", model)
        .text("response_format", "json");
    if let Some(lang) = req
        .language
        .as_deref()
        .or(default_language)
        .filter(|l| !l.trim().is_empty())
    {
        form = form.text("language", lang.to_string());
    }
    if server.cell.is_some() {
        // Chat models that also listen would think about the words before writing them.
        form = form.text("reasoning_effort", "none");
    }
    let mut r = server
        .http
        .post(endpoint_url(&ep.url, "/audio/transcriptions"))
        .multipart(form)
        .timeout(Duration::from_secs(300));
    if let Some(k) = ep.api_key.as_ref().filter(|k| !k.is_empty()) {
        r = r.bearer_auth(k);
    }
    let res = r.send().await.map_err(|e| format!("STT server unreachable: {e}"))?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::NOT_FOUND && server.cell.is_some() && text.contains("route not available") {
        return Err("this icell cannot transcribe speech yet: it needs version 0.7.1 or later".into());
    }
    if !status.is_success() {
        let p: String = text.chars().take(300).collect();
        return Err(format!("STT server returned {status}: {p}"));
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => Ok(v.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string()),
        Err(_) => Ok(text.trim().to_string()),
    }
}

async fn synthesize_local(
    http: &reqwest::Client,
    ep: &SpeechEndpoint,
    req: &SynthesizeRequest,
) -> Result<(Vec<u8>, String), String> {
    let format = req.format.clone().unwrap_or_else(|| "mp3".into());
    let model = if ep.model.trim().is_empty() { "tts-1".to_string() } else { ep.model.clone() };
    let voice = req
        .voice
        .clone()
        .or(ep.voice.clone())
        .unwrap_or_else(|| "alloy".into());
    let mut r = http
        .post(endpoint_url(&ep.url, "/audio/speech"))
        .json(&json!({"model": model, "input": req.text, "voice": voice, "response_format": format}))
        .timeout(Duration::from_secs(300));
    if let Some(k) = ep.api_key.as_ref().filter(|k| !k.is_empty()) {
        r = r.bearer_auth(k);
    }
    let res = r.send().await.map_err(|e| format!("TTS server unreachable: {e}"))?;
    let status = res.status();
    let ctype = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = res.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let p: String = String::from_utf8_lossy(&bytes).chars().take(300).collect();
        return Err(format!("TTS server returned {status}: {p}"));
    }
    let mime = ctype
        .filter(|c| c.starts_with("audio/"))
        .unwrap_or_else(|| mime_for_format(&format).to_string());
    Ok((bytes.to_vec(), mime))
}

/// Where remote speech can come from.
#[derive(Debug, Clone)]
enum Candidate {
    /// The user's own paired peer, over the device link.
    Paired(RemotePeer),
    /// A member of a private network the user allowed for voice (`None`: whoever offers it).
    Network { net: NetworkRef, peer_id: Option<String> },
}

impl Candidate {
    async fn label(&self, state: &ProxyState) -> String {
        match self {
            Candidate::Paired(r) => format!("peer:{}", r.name),
            Candidate::Network { net, .. } => format!("{}:{}", net.kind(), policy::network_label(state, net).await),
        }
    }
}

/// Paired peers first (personal devices), then the allowed networks.
async fn remote_candidates(state: &ProxyState, scope: &Scope, task: Task, caller: Caller) -> Vec<Candidate> {
    let mut out = Vec::new();
    {
        let h = super::harness(state);
        let cfg = h.config.read().await;
        if caller == Caller::Local && cfg.speech.use_paired_remotes {
            out.extend(cfg.remotes.iter().cloned().map(Candidate::Paired));
        }
        for p in &cfg.speech.remote_peers {
            let net = NetworkRef::Swarm(p.swarm_id.clone());
            if scope.allows_network(&net) {
                out.push(Candidate::Network {
                    net,
                    peer_id: Some(p.peer_id.clone()),
                });
            }
        }
    }
    for net in policy::networks_for_task(state, scope, task).await {
        out.push(Candidate::Network { net, peer_id: None });
    }
    out
}

async fn call_candidate(
    state: &ProxyState,
    c: &Candidate,
    scope: &Scope,
    task: Task,
    body: &Value,
) -> Result<Value, String> {
    let res = match c {
        Candidate::Paired(r) => remote::call_remote_scoped(state, r, task.path(), body, scope).await?,
        Candidate::Network { net, peer_id: None } => {
            remote::call_network_task(state, scope, net, task, body).await?.response
        }
        Candidate::Network { net, peer_id } => {
            remote::call_network_peer(state, scope, net, task, peer_id.clone(), body)
                .await?
                .response
        }
    };
    if res.status >= 300 {
        return Err(remote::error_text(&res));
    }
    Ok(res.body)
}

/// Run `task` on the first candidate that answers; the answer's `source` says which one it was.
async fn call_remotes<T: serde::de::DeserializeOwned>(
    state: &ProxyState,
    scope: &Scope,
    task: Task,
    caller: Caller,
    body: &Value,
    errors: &mut Vec<String>,
) -> Option<(T, String)> {
    for c in remote_candidates(state, scope, task, caller).await {
        let label = c.label(state).await;
        match call_candidate(state, &c, scope, task, body).await {
            Ok(v) => match serde_json::from_value::<T>(v) {
                Ok(r) => return Some((r, label)),
                Err(e) => errors.push(format!("{label}: invalid response ({e})")),
            },
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }
    None
}

fn fail(what: &str, server: &str, errors: Vec<String>) -> String {
    if errors.is_empty() {
        format!("no {what} available: configure a local {server} server, pair with a peer that has one, or allow your private networks for voice (Settings > Where it runs)")
    } else {
        format!("{what} failed: {}", errors.join("; "))
    }
}

pub async fn transcribe(
    state: &ProxyState,
    mut req: TranscribeRequest,
    caller: Caller,
) -> Result<TranscribeResponse, String> {
    let h = super::harness(state);
    let (ep, lang) = {
        let c = h.config.read().await;
        (c.speech.stt.clone(), c.speech.language.clone())
    };
    let scope = caller.scope(state, DataKind::Voice).await;
    let mut errors = Vec::new();
    if let Some(server) = own_stt(state, &ep).await {
        let cloud = server.is_cloud();
        if cloud && !scope.cloud {
            errors.push(scope.cloud_blocked("the speech-to-text server"));
        } else {
            let text = transcribe_local(&server, &req, lang.as_deref()).await?;
            let source = if cloud { "cloud" } else { "local" };
            return Ok(TranscribeResponse {
                text,
                source: source.into(),
            });
        }
    } else if has_cell(state).await {
        errors.push(NO_SPEECH_MODEL.into());
    }
    if caller == Caller::Network {
        return Err(fail("speech-to-text", "STT", errors));
    }
    if req.audio_b64.len() > MAX_REMOTE_AUDIO_B64 {
        errors.push("voice message is too long to send to another peer; keep it under ~60 s".into());
        return Err(fail("speech-to-text", "STT", errors));
    }
    if req.language.is_none() {
        req.language = lang;
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    match call_remotes::<TranscribeResponse>(state, &scope, Task::Stt, caller, &body, &mut errors).await {
        Some((mut r, label)) => {
            r.source = format!("{label} ({})", r.source);
            Ok(r)
        }
        None => Err(fail("speech-to-text", "STT", errors)),
    }
}

pub async fn synthesize(
    state: &ProxyState,
    mut req: SynthesizeRequest,
    caller: Caller,
) -> Result<SynthesizeResponse, String> {
    if req.text.trim().is_empty() {
        return Err("text is empty".into());
    }
    if req.text.chars().count() > MAX_TTS_CHARS {
        req.text = req.text.chars().take(MAX_TTS_CHARS).collect();
    }
    let h = super::harness(state);
    let ep = h.config.read().await.speech.tts.clone();
    let scope = caller.scope(state, DataKind::Voice).await;
    let mut errors = Vec::new();
    if ep.is_configured() {
        let cloud = policy::endpoint_is_cloud(&ep.url);
        if cloud && !scope.cloud {
            errors.push(scope.cloud_blocked("the text-to-speech server"));
        } else {
            let (bytes, mime) = synthesize_local(&client_for(state, &ep.url).await, &ep, &req).await?;
            let source = if cloud { "cloud" } else { "local" };
            return Ok(SynthesizeResponse {
                audio_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
                mime,
                source: source.into(),
            });
        }
    }
    if caller == Caller::Network {
        return Err(fail("text-to-speech", "TTS", errors));
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    match call_remotes::<SynthesizeResponse>(state, &scope, Task::Tts, caller, &body, &mut errors).await {
        Some((mut r, label)) => {
            r.source = format!("{label} ({})", r.source);
            Ok(r)
        }
        None => Err(fail("text-to-speech", "TTS", errors)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_mimes() {
        assert_eq!(endpoint_url("http://h:8000", "/audio/speech"), "http://h:8000/v1/audio/speech");
        assert_eq!(endpoint_url("http://h:8000/v1/", "/audio/speech"), "http://h:8000/v1/audio/speech");
        assert_eq!(extension_for_mime("audio/webm;codecs=opus"), "webm");
        assert_eq!(extension_for_mime("audio/mp4"), "m4a");
        assert_eq!(mime_for_format("wav"), "audio/wav");
    }

    #[test]
    fn same_server_under_another_name() {
        assert_eq!(origin("https://127.0.0.1:8443"), origin("https://localhost:8443/v1"));
        assert_ne!(origin("https://127.0.0.1:8443"), origin("https://127.0.0.1:8444"));
        assert_ne!(origin("https://127.0.0.1:8443"), origin("https://10.0.0.2:8443"));
        assert_eq!(origin("not a url"), None);
    }

    #[test]
    fn speech_model_prefers_memory_then_speech_only() {
        let m = |name: &str, server: &str, loaded: bool, vision: bool, audio: bool| {
            json!({"name": name, "_source_server": server, "_status": {"loaded": loaded}, "vision": vision, "audio": audio})
        };
        let mut models = vec![
            m("text", "a", true, false, false),
            m("elsewhere", "b", true, false, true),
            m("gemma", "a", false, true, true),
            m("asr", "a", false, false, true),
        ];
        assert_eq!(speech_model(&models, "a").as_deref(), Some("asr"));
        models[2]["_status"]["loaded"] = json!(true);
        assert_eq!(speech_model(&models, "a").as_deref(), Some("gemma"));
        assert_eq!(speech_model(&models, "c"), None);
    }

    #[test]
    fn decodes_data_urls() {
        assert_eq!(decode_audio("data:audio/webm;base64,AAEC").unwrap(), vec![0, 1, 2]);
        assert!(decode_audio("").is_err());
        assert!(decode_audio("***").is_err());
    }
}
