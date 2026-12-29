//! Sealed inference over the peer network (`mtrxai-sealed-v1`).
//!
//! The provider peer advertises its inference cell's public key in the swarm catalog. The
//! consumer encrypts the request to that key, so only the cell can open it; the provider
//! relays the envelope and the encrypted response stream without being able to read either.
//!
//! Wire shape between peers (inside the existing proxy transport, itself optionally E2EE):
//!
//! - request body: `{"model": "...", "stream": bool, "mtrxai_sealed": SealedRequest}`
//! - response: NDJSON lines `{"mtrxai_sealed_chunk": "<base64 sealed bytes>"}`, then one
//!   plaintext `{"mtrxai_sealed_usage": true, "usage": {...}}` line with token counts for
//!   accounting (counts only, never content).
//!
//! When the cell publishes TPM evidence, the consumer verifies it and pins the TPM identity and
//! measured-boot digest per provider on first use; a later change makes it refuse to send.

use crate::llm_proxy::{normalize_openai_model_name, ProxyState};
use crate::ollama_translate::OllamaChatTranslator;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use mtrxai_icell_api::{CellAttestation, CellE2eeInfo, CellInfo, INFO_PATH};
use mtrxai_sealed::{
    attestation_report_data, decode_public_key_b64, key_id_for, seal_request, InnerRequest,
    ResponseEvent, ResponseOpener, SealedRequest, PROTOCOL, REQUEST_CONTENT_TYPE,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const SEALED_FIELD: &str = "mtrxai_sealed";
pub const SEALED_CHUNK_FIELD: &str = "mtrxai_sealed_chunk";
pub const SEALED_USAGE_FIELD: &str = "mtrxai_sealed_usage";
const REQUEST_ID_HEADER: &str = "X-Mtrxai-Request-Id";
const USAGE_PATH_PREFIX: &str = "/mtrxai/v1/sealed/usage/";
const ADVERT_TTL: Duration = Duration::from_secs(60);
const INFO_TIMEOUT: Duration = Duration::from_secs(3);
/// Request plaintext is padded up to a multiple of this, to blur prompt length.
const PAD_BUCKET: usize = 1024;

/// What a provider publishes about its cell in the swarm catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SealedCellAdvert {
    pub e2ee: CellE2eeInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<CellAttestation>,
}

/// Consumer policy, from `MTRXAI_SEALED_INFERENCE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealPolicy {
    /// Never seal.
    Off,
    /// Seal whenever the provider advertises a cell key (default).
    Auto,
    /// Refuse providers that do not advertise a cell key.
    Require,
    /// Refuse providers whose cell key is not bound to verified TPM evidence.
    Attested,
}

pub fn policy() -> SealPolicy {
    policy_from(std::env::var("MTRXAI_SEALED_INFERENCE").ok().as_deref())
}

fn policy_from(raw: Option<&str>) -> SealPolicy {
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("off" | "0" | "false" | "no") => SealPolicy::Off,
        Some("require" | "required") => SealPolicy::Require,
        Some("attested" | "require-attested") => SealPolicy::Attested,
        _ => SealPolicy::Auto,
    }
}

// ---------------------------------------------------------------------------------------------
// Provider side
// ---------------------------------------------------------------------------------------------

static ADVERT_CACHE: Mutex<Option<(Instant, Option<SealedCellAdvert>)>> = Mutex::new(None);

/// The local cell's sealed key (and evidence) for the catalog, cached for a minute.
pub async fn local_advert(state: &ProxyState) -> Option<SealedCellAdvert> {
    if let Some((at, cached)) = ADVERT_CACHE.lock().ok()?.as_ref() {
        if at.elapsed() < ADVERT_TTL {
            return cached.clone();
        }
    }
    let fetched = fetch_local_advert(state).await;
    if let Ok(mut cache) = ADVERT_CACHE.lock() {
        *cache = Some((Instant::now(), fetched.clone()));
    }
    fetched
}

async fn fetch_local_advert(state: &ProxyState) -> Option<SealedCellAdvert> {
    let backend = state.llm_registry.inner.first_sealed_cell_backend().await?;
    let resp = tokio::time::timeout(INFO_TIMEOUT, backend.forward_get(INFO_PATH))
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let info: CellInfo = resp.json().await.ok()?;
    let e2ee = info.e2ee?;
    if e2ee.protocol != PROTOCOL {
        return None;
    }
    Some(SealedCellAdvert {
        e2ee,
        attestation: info.attestation,
    })
}

pub fn is_sealed_body(body: &Value) -> bool {
    body.get(SEALED_FIELD).is_some()
}

type ByteStream = std::pin::Pin<
    Box<dyn futures_util::Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Send>,
>;

/// Relay a sealed envelope to the local cell and return the sealed response as NDJSON lines.
pub async fn relay_sealed(state: &ProxyState, body: &Value) -> Result<ByteStream, String> {
    use futures_util::StreamExt;

    let sealed: SealedRequest = serde_json::from_value(body[SEALED_FIELD].clone())
        .map_err(|e| format!("malformed sealed envelope: {e}"))?;
    let backend = state
        .llm_registry
        .inner
        .first_sealed_cell_backend()
        .await
        .ok_or_else(|| "no inference cell attached for sealed requests".to_string())?;
    let envelope = serde_json::to_vec(&sealed).map_err(|e| e.to_string())?;
    let request_id = format!("s{}", uuid::Uuid::new_v4().simple());
    let resp = backend
        .forward_post_bytes(
            mtrxai_icell_api::SEALED_PATH,
            REQUEST_CONTENT_TYPE,
            envelope,
            &[(REQUEST_ID_HEADER, request_id.clone())],
        )
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        // Envelope-level errors (unknown key, replay, size) are plaintext by design.
        let text = resp.text().await.unwrap_or_default();
        let preview: String = text.chars().take(300).collect();
        return Err(format!("sealed cell {status}: {preview}"));
    }

    let mut upstream = resp.bytes_stream();
    Ok(Box::pin(async_stream::stream! {
        while let Some(item) = upstream.next().await {
            match item {
                Ok(chunk) if chunk.is_empty() => {}
                Ok(chunk) => {
                    let line = json!({ SEALED_CHUNK_FIELD: B64.encode(&chunk) }).to_string() + "\n";
                    yield Ok(axum::body::Bytes::from(line));
                }
                Err(e) => {
                    yield Err(e);
                    return;
                }
            }
        }
        if let Some(line) = fetch_usage_line(&backend, &request_id).await {
            yield Ok(axum::body::Bytes::from(line));
        }
    }))
}

async fn fetch_usage_line(
    backend: &crate::llm_backend::LlmBackend,
    request_id: &str,
) -> Option<String> {
    let resp = backend
        .forward_get(&format!("{USAGE_PATH_PREFIX}{request_id}"))
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let usage: Value = resp.json().await.ok()?;
    Some(json!({ SEALED_USAGE_FIELD: true, "usage": usage }).to_string() + "\n")
}

// ---------------------------------------------------------------------------------------------
// Consumer side: evidence, pinning, sealing
// ---------------------------------------------------------------------------------------------

/// Evidence attached to a provider's cell key, after local checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    None,
    /// TPM quote verified against the key: identity + measured-boot digest.
    Tpm(mtrxai_tpm::VerifiedQuote),
    /// configfs-tsm (TDX / SEV-SNP) evidence bound to the key; the vendor signature chain is
    /// not verified here yet.
    Tsm {
        provider: String,
    },
}

/// Check the advert's key and evidence. Returns the cell public key.
pub fn verify_advert(advert: &SealedCellAdvert) -> Result<([u8; 32], Evidence), String> {
    if advert.e2ee.protocol != PROTOCOL {
        return Err(format!(
            "unsupported sealed protocol {}",
            advert.e2ee.protocol
        ));
    }
    let pk = decode_public_key_b64(&advert.e2ee.public_key)
        .map_err(|e| format!("bad cell public key: {e}"))?;
    if key_id_for(&pk) != advert.e2ee.key_id {
        return Err("cell key id does not match its public key".into());
    }
    let Some(att) = &advert.attestation else {
        return Ok((pk, Evidence::None));
    };
    let expected = attestation_report_data(&pk);
    let report_data = B64
        .decode(&att.report_data)
        .map_err(|_| "attestation report_data is not base64".to_string())?;
    if report_data != expected {
        return Err("attestation evidence is not bound to the advertised cell key".into());
    }
    if att.provider == mtrxai_tpm::PROVIDER {
        let raw = B64
            .decode(&att.evidence)
            .map_err(|_| "TPM evidence is not base64".to_string())?;
        let quote: mtrxai_tpm::TpmQuote =
            serde_json::from_slice(&raw).map_err(|e| format!("TPM evidence: {e}"))?;
        let verified = mtrxai_tpm::verify(&quote, &expected)
            .map_err(|e| format!("TPM quote rejected: {e}"))?;
        return Ok((pk, Evidence::Tpm(verified)));
    }
    Ok((
        pk,
        Evidence::Tsm {
            provider: att.provider.clone(),
        },
    ))
}

/// Trust-on-first-use record for one provider's cell.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CellPin {
    /// `tpm2` or the configfs-tsm provider name.
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ak_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcr_digest: Option<String>,
    pub first_seen: u64,
    /// SHA-256 of the cell binaries (`mtrxai-icell`, `llama-server`) seen in the provider's
    /// IMA log on fresh challenges (see `cell_attest`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cell_digests: Vec<String>,
}

/// Compare evidence with the stored pin. `Ok(Some(pin))` means a new pin must be stored.
pub fn check_pin(
    existing: Option<&CellPin>,
    evidence: &Evidence,
) -> Result<Option<CellPin>, String> {
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    match (existing, evidence) {
        (None, Evidence::None) => Ok(None),
        (Some(pin), Evidence::None) => Err(format!(
            "provider cell previously presented {} evidence and now presents none; refusing",
            pin.evidence
        )),
        (None, Evidence::Tpm(v)) => Ok(Some(CellPin {
            evidence: mtrxai_tpm::PROVIDER.to_string(),
            ak_fingerprint: Some(v.ak_fingerprint.clone()),
            pcr_digest: Some(v.pcr_digest.clone()),
            first_seen: now,
            cell_digests: Vec::new(),
        })),
        (Some(pin), Evidence::Tpm(v)) => {
            if pin.evidence != mtrxai_tpm::PROVIDER {
                return Err(format!(
                    "provider cell switched from {} to TPM evidence; refusing",
                    pin.evidence
                ));
            }
            if pin.ak_fingerprint.as_deref() != Some(v.ak_fingerprint.as_str()) {
                return Err("provider cell TPM identity changed since first use; refusing".into());
            }
            if pin.pcr_digest.as_deref() != Some(v.pcr_digest.as_str()) {
                return Err(
                    "provider cell measured-boot state (PCRs) changed since first use; refusing"
                        .into(),
                );
            }
            Ok(None)
        }
        (None, Evidence::Tsm { provider }) => Ok(Some(CellPin {
            evidence: provider.clone(),
            ak_fingerprint: None,
            pcr_digest: None,
            first_seen: now,
            cell_digests: Vec::new(),
        })),
        (Some(pin), Evidence::Tsm { provider }) => {
            if &pin.evidence != provider {
                return Err(format!(
                    "provider cell evidence changed from {} to {provider}; refusing",
                    pin.evidence
                ));
            }
            Ok(None)
        }
    }
}

static PIN_LOCK: Mutex<()> = Mutex::new(());

fn pins_path() -> PathBuf {
    if let Ok(p) = std::env::var("MTRXAI_SEALED_PINS_PATH") {
        return PathBuf::from(p);
    }
    PathBuf::from(crate::client_config::client_config_path())
        .with_file_name("sealed_cell_pins.json")
}

fn load_pins() -> HashMap<String, CellPin> {
    std::fs::read(pins_path())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn save_pins(pins: &HashMap<String, CellPin>) -> Result<(), String> {
    let path = pins_path();
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_vec_pretty(pins).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, raw).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("write {}: {e}", path.display()))
}

pub enum PinUpdateError<E> {
    Rejected(E),
    Store(String),
}

/// Read-modify-write one provider's pin under the pin lock. `f` returns the pin to store
/// (`None` = keep as is) or a rejection.
pub fn update_pin<E>(
    provider_peer: &str,
    f: impl FnOnce(Option<&CellPin>) -> Result<Option<CellPin>, E>,
) -> Result<(), PinUpdateError<E>> {
    let _guard = PIN_LOCK
        .lock()
        .map_err(|_| PinUpdateError::Store("pin store poisoned".to_string()))?;
    let mut pins = load_pins();
    if let Some(next) = f(pins.get(provider_peer)).map_err(PinUpdateError::Rejected)? {
        pins.insert(provider_peer.to_string(), next);
        save_pins(&pins).map_err(PinUpdateError::Store)?;
    }
    Ok(())
}

/// Verify evidence and enforce the per-provider pin (persisted next to the peer config).
pub fn enforce_pin(provider_peer: &str, evidence: &Evidence) -> Result<(), String> {
    let _guard = PIN_LOCK
        .lock()
        .map_err(|_| "pin store poisoned".to_string())?;
    let mut pins = load_pins();
    if let Some(new_pin) = check_pin(pins.get(provider_peer), evidence)? {
        pins.insert(provider_peer.to_string(), new_pin);
        save_pins(&pins)?;
    }
    Ok(())
}

/// A request sealed to a provider's cell, ready to send.
pub struct SealedOutbound {
    /// Body to send to the provider instead of the plaintext request.
    pub body: Value,
    pub opener: ResponseOpener,
    /// Set when the client path was Ollama `/api/chat`: translate the opened response back.
    pub translate_model: Option<String>,
}

/// Decide whether and how to seal `body` for `provider_peer`.
///
/// `Ok(None)` means "send as before" (allowed by policy). `Err` means the request must not be
/// sent at all.
pub fn prepare_outbound(
    policy: SealPolicy,
    provider_peer: &str,
    advert: Option<&SealedCellAdvert>,
    path: &str,
    body: &Value,
) -> Result<Option<SealedOutbound>, String> {
    if policy == SealPolicy::Off {
        return Ok(None);
    }
    let Some(advert) = advert else {
        return match policy {
            SealPolicy::Require | SealPolicy::Attested => Err(format!(
                "provider {provider_peer} does not offer a sealed inference cell \
                 (MTRXAI_SEALED_INFERENCE requires one)"
            )),
            _ => Ok(None),
        };
    };
    let (pk, evidence) = verify_advert(advert)?;
    if policy == SealPolicy::Attested && !matches!(evidence, Evidence::Tpm(_)) {
        return Err(format!(
            "provider {provider_peer} cell has no verifiable TPM evidence \
             (MTRXAI_SEALED_INFERENCE=attested)"
        ));
    }
    enforce_pin(provider_peer, &evidence)?;

    let model = body
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_string();
    let (inner_path, translate_model) = if path == "/api/chat" {
        ("/v1/chat/completions".to_string(), Some(model.clone()))
    } else if path.starts_with("/v1/") {
        (path.to_string(), None)
    } else {
        // Ollama-only routes (e.g. /api/generate) cannot be served by a sealed cell.
        return match policy {
            SealPolicy::Auto => Ok(None),
            _ => Err(format!("{path} cannot be sent sealed")),
        };
    };

    let mut inner_body = body.clone();
    if !model.is_empty() {
        inner_body["model"] = Value::String(normalize_openai_model_name(&model));
    }
    crate::agent_compat::ensure_stream_usage(&mut inner_body);
    let stream = inner_body
        .get("stream")
        .and_then(|s| s.as_bool())
        .unwrap_or(false);
    let raw = serde_json::to_vec(&inner_body).map_err(|e| e.to_string())?;
    let pad = (PAD_BUCKET - raw.len() % PAD_BUCKET) % PAD_BUCKET;
    let inner = InnerRequest::json("POST", &inner_path, &raw).with_padding(pad);
    let (sealed, opener) = seal_request(&pk, &inner).map_err(|e| format!("seal failed: {e}"))?;

    Ok(Some(SealedOutbound {
        body: json!({ "model": model, "stream": stream, SEALED_FIELD: sealed }),
        opener,
        translate_model,
    }))
}

// ---------------------------------------------------------------------------------------------
// Consumer side: response
// ---------------------------------------------------------------------------------------------

/// Turns provider NDJSON lines back into the plaintext response lines the client expects.
pub struct SealedResponseDecoder {
    opener: ResponseOpener,
    translate_model: Option<String>,
    translator: Option<OllamaChatTranslator>,
    error_status: Option<u16>,
    error_body: Vec<u8>,
    pending: Vec<u8>,
    ended: bool,
}

impl SealedResponseDecoder {
    pub fn new(opener: ResponseOpener, translate_model: Option<String>) -> Self {
        Self {
            opener,
            translate_model,
            translator: None,
            error_status: None,
            error_body: Vec::new(),
            pending: Vec::new(),
            ended: false,
        }
    }

    /// One line from the provider. Returns plaintext output chunks.
    pub fn line(&mut self, raw: &str) -> Result<Vec<String>, String> {
        let line = raw.trim();
        if line.is_empty() {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|_| "provider sent a non-sealed response; refusing it".to_string())?;
        if value.get(SEALED_USAGE_FIELD).is_some() {
            return Ok(Vec::new());
        }
        let chunk = value
            .get(SEALED_CHUNK_FIELD)
            .and_then(|v| v.as_str())
            .ok_or_else(|| "provider sent a non-sealed response; refusing it".to_string())?;
        let bytes = B64
            .decode(chunk)
            .map_err(|_| "sealed chunk is not base64".to_string())?;
        let events = self
            .opener
            .push(&bytes)
            .map_err(|e| format!("sealed response rejected: {e}"))?;
        let mut out = Vec::new();
        for event in events {
            match event {
                ResponseEvent::Head(head) => {
                    if !(200..300).contains(&head.status) {
                        self.error_status = Some(head.status);
                    } else if let Some(model) = &self.translate_model {
                        self.translator = Some(OllamaChatTranslator::new(
                            model,
                            head.content_type.as_deref().unwrap_or("application/json"),
                        ));
                    }
                }
                ResponseEvent::Data(data) => {
                    if self.error_status.is_some() {
                        self.error_body.extend_from_slice(&data);
                    } else if let Some(t) = self.translator.as_mut() {
                        out.extend(t.push(&data));
                    } else {
                        self.pending.extend_from_slice(&data);
                        if let Some(pos) = self.pending.iter().rposition(|b| *b == b'\n') {
                            let ready: Vec<u8> = self.pending.drain(..=pos).collect();
                            out.push(String::from_utf8_lossy(&ready).into_owned());
                        }
                    }
                }
                ResponseEvent::End => {
                    self.ended = true;
                    if let Some(status) = self.error_status {
                        let text = String::from_utf8_lossy(&self.error_body);
                        let preview: String = text.chars().take(300).collect();
                        return Err(format!("inference cell returned {status}: {preview}"));
                    }
                    if let Some(t) = self.translator.as_mut() {
                        out.extend(t.finish());
                    } else if !self.pending.is_empty() {
                        let rest = std::mem::take(&mut self.pending);
                        out.push(String::from_utf8_lossy(&rest).into_owned());
                    }
                }
            }
        }
        Ok(out)
    }

    /// The provider stream closed.
    pub fn finish(&self) -> Result<(), String> {
        if self.ended && self.opener.finish().is_ok() {
            Ok(())
        } else {
            Err("sealed response was truncated".into())
        }
    }
}

/// Wrap the consumer's response channel: returns the sender the transport should feed.
pub fn spawn_response_adapter(
    opener: ResponseOpener,
    translate_model: Option<String>,
    out: mpsc::Sender<Result<String, String>>,
) -> mpsc::Sender<Result<String, String>> {
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(100);
    tokio::spawn(async move {
        let mut decoder = SealedResponseDecoder::new(opener, translate_model);
        let mut line_buf = String::new();
        while let Some(item) = rx.recv().await {
            let chunk = match item {
                Ok(chunk) => chunk,
                Err(e) => {
                    let _ = out.send(Err(e)).await;
                    return;
                }
            };
            line_buf.push_str(&chunk);
            while let Some(pos) = line_buf.find('\n') {
                let line: String = line_buf.drain(..=pos).collect();
                match decoder.line(&line) {
                    Ok(lines) => {
                        for l in lines {
                            if out.send(Ok(l)).await.is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = out.send(Err(e)).await;
                        return;
                    }
                }
            }
        }
        let tail = std::mem::take(&mut line_buf);
        let result = decoder.line(&tail).and_then(|lines| {
            decoder.finish()?;
            Ok(lines)
        });
        match result {
            Ok(lines) => {
                for l in lines {
                    let _ = out.send(Ok(l)).await;
                }
            }
            Err(e) => {
                let _ = out.send(Err(e)).await;
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtrxai_sealed::{CellKeyPair, ResponseHead};

    fn advert_for(cell: &CellKeyPair) -> SealedCellAdvert {
        SealedCellAdvert {
            e2ee: CellE2eeInfo {
                protocol: PROTOCOL.to_string(),
                public_key: cell.public_key_b64(),
                key_id: cell.key_id().to_string(),
                path: mtrxai_icell_api::SEALED_PATH.to_string(),
                expires_at: None,
                attest_path: None,
            },
            attestation: None,
        }
    }

    /// Simulate the cell answering a sealed request, as the provider would relay it.
    fn cell_answer(cell: &CellKeyPair, body: &Value, ct: &str, payload: &[&[u8]]) -> String {
        let sealed: SealedRequest = serde_json::from_value(body[SEALED_FIELD].clone()).unwrap();
        let (inner, mut sealer) = cell.open_request(&sealed).unwrap();
        assert_eq!(inner.path, "/v1/chat/completions");
        let mut frames = Vec::new();
        frames.push(
            sealer
                .head(&ResponseHead {
                    status: 200,
                    content_type: Some(ct.to_string()),
                })
                .unwrap(),
        );
        for p in payload {
            frames.push(sealer.data(p).unwrap());
        }
        frames.push(sealer.finish().unwrap());
        let mut out = String::new();
        for f in frames {
            out.push_str(&(json!({ SEALED_CHUNK_FIELD: B64.encode(f) }).to_string() + "\n"));
        }
        out.push_str(
            &(json!({ SEALED_USAGE_FIELD: true, "usage": {"total_tokens": 5} }).to_string() + "\n"),
        );
        out
    }

    #[test]
    fn policy_parsing() {
        assert_eq!(policy_from(None), SealPolicy::Auto);
        assert_eq!(policy_from(Some("off")), SealPolicy::Off);
        assert_eq!(policy_from(Some("require")), SealPolicy::Require);
        assert_eq!(policy_from(Some("attested")), SealPolicy::Attested);
    }

    #[test]
    fn ollama_chat_round_trip_through_sealed_cell() {
        let dir = std::env::temp_dir().join(format!("sealed-pins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("MTRXAI_SEALED_PINS_PATH", dir.join("pins.json"));

        let cell = CellKeyPair::generate();
        let advert = advert_for(&cell);
        let body = json!({"model": "qwen.gguf", "stream": true, "messages": [{"role":"user","content":"secret prompt"}]});
        let out = prepare_outbound(SealPolicy::Auto, "prov", Some(&advert), "/api/chat", &body)
            .unwrap()
            .unwrap();
        let wire = out.body.to_string();
        assert!(
            !wire.contains("secret prompt"),
            "prompt must not travel in clear"
        );
        assert_eq!(out.body["model"], "qwen.gguf");

        let provider_lines = cell_answer(
            &cell,
            &out.body,
            "text/event-stream",
            &[
                b"data: {\"choices\":[{\"delta\":{\"content\":\"ci\"}}]}\n\n",
                b"data: {\"choices\":[{\"delta\":{\"content\":\"ao\"}}]}\n\ndata: [DONE]\n",
            ],
        );
        let mut dec = SealedResponseDecoder::new(out.opener, out.translate_model);
        let mut text = String::new();
        for line in provider_lines.lines() {
            for l in dec.line(line).unwrap() {
                text.push_str(&l);
            }
        }
        dec.finish().unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["message"]["content"], "ci");
        assert_eq!(lines[1]["message"]["content"], "ao");
        assert_eq!(lines.last().unwrap()["done"], true);
    }

    #[test]
    fn decoder_rejects_plaintext_injection_and_truncation() {
        let cell = CellKeyPair::generate();
        let body = json!({"model": "m", "messages": []});
        let out = prepare_outbound(
            SealPolicy::Auto,
            "p",
            Some(&advert_for(&cell)),
            "/v1/chat/completions",
            &body,
        );
        // Pins file may not exist in this test; Evidence::None never writes.
        let out = out.unwrap().unwrap();
        let mut dec = SealedResponseDecoder::new(out.opener, None);
        assert!(dec.line(r#"{"choices":[]}"#).is_err());
        assert!(dec.finish().is_err());
    }

    #[test]
    fn require_policy_refuses_providers_without_cell() {
        let body = json!({"model": "m"});
        assert!(prepare_outbound(SealPolicy::Require, "p", None, "/api/chat", &body).is_err());
        assert!(
            prepare_outbound(SealPolicy::Auto, "p", None, "/api/chat", &body)
                .unwrap()
                .is_none()
        );
        let cell = CellKeyPair::generate();
        assert!(prepare_outbound(
            SealPolicy::Attested,
            "p",
            Some(&advert_for(&cell)),
            "/api/chat",
            &body
        )
        .is_err());
    }

    #[test]
    fn tampered_key_id_is_rejected() {
        let cell = CellKeyPair::generate();
        let mut advert = advert_for(&cell);
        advert.e2ee.key_id = "0000000000000000".into();
        assert!(verify_advert(&advert).is_err());
    }

    #[test]
    fn pin_rules() {
        let v1 = mtrxai_tpm::VerifiedQuote {
            ak_fingerprint: "ak1".into(),
            pcr_digest: "pcr1".into(),
            pcrs: vec![0, 7],
        };
        let pin = check_pin(None, &Evidence::Tpm(v1.clone()))
            .unwrap()
            .unwrap();
        assert!(check_pin(Some(&pin), &Evidence::Tpm(v1.clone()))
            .unwrap()
            .is_none());
        let mut changed_pcr = v1.clone();
        changed_pcr.pcr_digest = "pcr2".into();
        assert!(check_pin(Some(&pin), &Evidence::Tpm(changed_pcr)).is_err());
        let mut changed_ak = v1;
        changed_ak.ak_fingerprint = "ak2".into();
        assert!(check_pin(Some(&pin), &Evidence::Tpm(changed_ak)).is_err());
        assert!(check_pin(Some(&pin), &Evidence::None).is_err());
        assert!(check_pin(None, &Evidence::None).unwrap().is_none());
    }
}
