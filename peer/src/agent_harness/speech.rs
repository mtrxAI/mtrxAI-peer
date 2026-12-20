//! Speech-to-text and text-to-speech for voice commands.
//!
//! Like LLMs, speech runs either on a local OpenAI-compatible server (speaches/faster-whisper,
//! whisper.cpp server, LocalAI, Kokoro-FastAPI, openedai-speech, …) or on another peer: a paired
//! remote (e.g. the desktop driving the phone) or swarm peers that share their speech services.

use super::config::{RemotePeer, SpeechEndpoint};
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
    /// A swarm member sharing its speech services (inference transport, anonymous).
    Swarm { peer_id: String, swarm_id: String },
}

impl Candidate {
    fn label(&self) -> String {
        match self {
            Candidate::Paired(r) => format!("peer:{}", r.name),
            Candidate::Swarm { peer_id, .. } => {
                format!("swarm:{}", peer_id.chars().take(8).collect::<String>())
            }
        }
    }
}

/// Paired peers first (personal devices), then swarm peers that share speech.
async fn remote_candidates(state: &ProxyState) -> Vec<Candidate> {
    let h = super::harness(state);
    let cfg = h.config.read().await;
    let mut out = Vec::new();
    if cfg.speech.use_paired_remotes {
        out.extend(cfg.remotes.iter().cloned().map(Candidate::Paired));
    }
    for p in &cfg.speech.remote_peers {
        out.push(Candidate::Swarm { peer_id: p.peer_id.clone(), swarm_id: p.swarm_id.clone() });
    }
    out
}

async fn call_candidate(state: &ProxyState, c: &Candidate, path: &str, body: &Value) -> Result<Value, String> {
    let res = match c {
        Candidate::Paired(r) => remote::call_remote(state, r, "POST", path, Some(body)).await?,
        Candidate::Swarm { peer_id, swarm_id } => {
            remote::call_swarm_speech(state, peer_id, swarm_id, path, body).await?
        }
    };
    if res.status >= 300 {
        let msg = res
            .body
            .get("error")
            .and_then(|e| e.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| res.body.to_string());
        return Err(msg);
    }
    Ok(res.body)
}

/// `from_remote`: the request came from another peer — serve locally only (no re-forwarding).
pub async fn transcribe(state: &ProxyState, req: TranscribeRequest, from_remote: bool) -> Result<TranscribeResponse, String> {
    let h = super::harness(state);
    let (ep, lang) = {
        let c = h.config.read().await;
        (c.speech.stt.clone(), c.speech.language.clone())
    };
    if ep.is_configured() {
        let text = transcribe_local(&h.http, &ep, &req, lang.as_deref()).await?;
        return Ok(TranscribeResponse { text, source: "local".into() });
    }
    if from_remote {
        return Err("no speech-to-text server is configured on this peer".into());
    }
    if req.audio_b64.len() > MAX_REMOTE_AUDIO_B64 {
        return Err("voice message is too long to send to another peer; keep it under ~60 s".into());
    }
    let mut req = req;
    if req.language.is_none() {
        req.language = lang;
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    for c in remote_candidates(state).await {
        match call_candidate(state, &c, "/api/client/speech/transcribe", &body).await {
            Ok(v) => {
                let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
                let src = v.get("source").and_then(|s| s.as_str()).unwrap_or("remote");
                return Ok(TranscribeResponse { text, source: format!("{} ({src})", c.label()) });
            }
            Err(e) => errors.push(format!("{}: {e}", c.label())),
        }
    }
    if errors.is_empty() {
        Err("no speech-to-text available: configure a local STT server or pair with a peer that has one".into())
    } else {
        Err(format!("speech-to-text failed: {}", errors.join("; ")))
    }
}

pub async fn synthesize(state: &ProxyState, mut req: SynthesizeRequest, from_remote: bool) -> Result<SynthesizeResponse, String> {
    if req.text.trim().is_empty() {
        return Err("text is empty".into());
    }
    if req.text.chars().count() > MAX_TTS_CHARS {
        req.text = req.text.chars().take(MAX_TTS_CHARS).collect();
    }
    let h = super::harness(state);
    let ep = h.config.read().await.speech.tts.clone();
    if ep.is_configured() {
        let (bytes, mime) = synthesize_local(&h.http, &ep, &req).await?;
        return Ok(SynthesizeResponse {
            audio_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
            mime,
            source: "local".into(),
        });
    }
    if from_remote {
        return Err("no text-to-speech server is configured on this peer".into());
    }
    let body = serde_json::to_value(&req).map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    for c in remote_candidates(state).await {
        match call_candidate(state, &c, "/api/client/speech/synthesize", &body).await {
            Ok(v) => match serde_json::from_value::<SynthesizeResponse>(v) {
                Ok(mut r) => {
                    r.source = format!("{} ({})", c.label(), r.source);
                    return Ok(r);
                }
                Err(e) => errors.push(e.to_string()),
            },
            Err(e) => errors.push(format!("{}: {e}", c.label())),
        }
    }
    if errors.is_empty() {
        Err("no text-to-speech available: configure a local TTS server or pair with a peer that has one".into())
    } else {
        Err(format!("text-to-speech failed: {}", errors.join("; ")))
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
