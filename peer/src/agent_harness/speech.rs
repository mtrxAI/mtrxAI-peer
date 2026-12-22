//! Speech-to-text and text-to-speech for voice commands.
//!
//! Like LLMs, speech runs either on a local OpenAI-compatible server (speaches/faster-whisper,
//! whisper.cpp server, LocalAI, Kokoro-FastAPI, openedai-speech, …) or on another peer: a paired
//! remote (e.g. the desktop driving the phone) or, if the user allows it for voice, members of
//! their private clusters and swarms that share their speech services. A cloud server needs its own
//! permission ([`super::policy`]).

use super::config::{RemotePeer, SpeechEndpoint};
use super::policy::{self, Caller, DataKind, NetworkRef, Scope, Task};
use super::remote;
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

async fn transcribe_local(
    http: &reqwest::Client,
    ep: &SpeechEndpoint,
    req: &TranscribeRequest,
    default_language: Option<&str>,
) -> Result<String, String> {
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
    let mut r = http
        .post(endpoint_url(&ep.url, "/audio/transcriptions"))
        .multipart(form)
        .timeout(Duration::from_secs(300));
    if let Some(k) = ep.api_key.as_ref().filter(|k| !k.is_empty()) {
        r = r.bearer_auth(k);
    }
    let res = r.send().await.map_err(|e| format!("STT server unreachable: {e}"))?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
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
    if ep.is_configured() {
        let cloud = policy::endpoint_is_cloud(&ep.url);
        if cloud && !scope.cloud {
            errors.push(scope.cloud_blocked("the speech-to-text server"));
        } else {
            let text = transcribe_local(&h.http, &ep, &req, lang.as_deref()).await?;
            let source = if cloud { "cloud" } else { "local" };
            return Ok(TranscribeResponse {
                text,
                source: source.into(),
            });
        }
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
            let (bytes, mime) = synthesize_local(&h.http, &ep, &req).await?;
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
    fn decodes_data_urls() {
        assert_eq!(decode_audio("data:audio/webm;base64,AAEC").unwrap(), vec![0, 1, 2]);
        assert!(decode_audio("").is_err());
        assert!(decode_audio("***").is_err());
    }
}
