//! Fresh attestation of a provider's inference cell, and quarantine of cells that fail it.
//!
//! A tampered cell image can remove or fake any check that runs inside it, so the decision
//! "is this cell still trustworthy?" is taken here, on the consumer, from evidence the
//! provider's host cannot forge:
//!
//! 1. Before sending prompts to a provider whose cell advertises `attest_path`, and again
//!    when the last check is older than `MTRXAI_CELL_ATTEST_TTL_SECS` (default 300), the
//!    consumer sends a random nonce (`{"mtrxai_attest": {nonce, key_id}}`) through the
//!    provider, which relays it to its cell's `POST /mtrxai/v1/attest`.
//! 2. The cell answers with a TPM quote over its boot PCRs plus IMA PCR 10, bound to the
//!    nonce and the sealed key, and the IMA log of every executable measured since boot.
//! 3. The consumer verifies the quote, replays the log, checks the pinned TPM identity and
//!    boot state, the measured `mtrxai-icell` / `llama-server` digests (pinned on first use
//!    or `MTRXAI_CELL_ALLOWED_DIGESTS`), and that no debugger ran on the host.
//!    Where attestation is required, the TPM must also be registered as genuine at the lobby
//!    (`genuine_tpm`): a software TPM signs whatever its owner wants.
//! 4. Evidence that proves tampering puts the provider in quarantine (persisted in
//!    `sealed_cell_quarantine.json`): no request is sent to it until the entry is removed.
//! 5. The provider signs the answer it relays with its own peer key, so the consumer can hand
//!    it to the lobby (`CellTamperReport`). The lobby checks the evidence itself and, when it
//!    proves tampering, blocks the provider for the whole network (see `lobby_blocklist`).

use crate::llm_proxy::ProxyState;
use crate::sealed_cell::{self, SealPolicy, SealedCellAdvert};
use crate::shared::ProxyRequestCommand;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use mtrxai_icell_api::{AttestChallenge, AttestResponse, ATTEST_PATH};
use mtrxai_protocol::cell_report::{
    cell_component_of, relay_signed_bytes, CellBuildsResponse, CellTamperReport,
    CellTamperReportAck, SignedAttestAnswer, CELL_REPORT_PATH, SIGNED_ANSWER_FIELD,
};
use mtrxai_sealed::{attestation_report_data, decode_public_key_b64};
use mtrxai_tpm::challenge::{verify_challenge, ChallengeEvidence, ChallengePolicy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const ATTEST_FIELD: &str = "mtrxai_attest";
const DEFAULT_TTL_SECS: u64 = 300;
const CHALLENGE_TIMEOUT: Duration = Duration::from_secs(30);
/// Evidence carries the IMA log (hex): allow a busy host's log.
const MAX_EVIDENCE_BYTES: usize = 40 * 1024 * 1024;

pub fn is_attest_body(body: &Value) -> bool {
    body.get(ATTEST_FIELD).is_some()
}

// ---------------------------------------------------------------------------------------------
// Provider side
// ---------------------------------------------------------------------------------------------

type ByteStream = std::pin::Pin<
    Box<dyn futures_util::Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Send>,
>;

/// Relay a consumer's challenge to the local cell and return its answer as one line.
/// The provider cannot change the answer without breaking the TPM signature.
pub async fn relay_attest(state: &ProxyState, body: &Value) -> Result<ByteStream, String> {
    let challenge: AttestChallenge = serde_json::from_value(body[ATTEST_FIELD].clone())
        .map_err(|e| format!("malformed attestation challenge: {e}"))?;
    let backend = state
        .llm_registry
        .inner
        .first_sealed_cell_backend()
        .await
        .ok_or_else(|| "no inference cell attached for attestation".to_string())?;
    let raw = serde_json::to_vec(&challenge).map_err(|e| e.to_string())?;
    let resp = backend
        .forward_post_bytes(ATTEST_PATH, "application/json", raw, &[])
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let preview: String = String::from_utf8_lossy(&bytes).chars().take(300).collect();
        return Err(format!("inference cell attestation {status}: {preview}"));
    }
    if bytes.len() > MAX_EVIDENCE_BYTES {
        return Err("inference cell attestation answer too large".into());
    }
    let mut line = sign_relayed_answer(state, &challenge.nonce, &bytes)
        .await
        .unwrap_or_else(|e| {
            eprintln!("⚠️ Relaying the cell attestation unsigned: {e}");
            bytes.to_vec()
        });
    line.push(b'\n');
    Ok(Box::pin(futures_util::stream::once(async move {
        Ok(axum::body::Bytes::from(line))
    })))
}

/// Wrap the cell's answer in a [`SignedAttestAnswer`] signed with this peer's key, so whoever
/// receives it can prove to the lobby that this provider relayed exactly these bytes.
async fn sign_relayed_answer(
    state: &ProxyState,
    nonce: &str,
    answer: &[u8],
) -> Result<Vec<u8>, String> {
    let peer_id = state
        .client_config
        .read()
        .await
        .peer_id
        .clone()
        .filter(|p| !p.trim().is_empty())
        .ok_or("this peer has no lobby id yet")?;
    let store = state.tx_store.clone();
    let key = tokio::task::spawn_blocking(move || {
        crate::security::load_or_create_peer_signing_key(&store)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let signature = mtrxai_attestation::peer_auth::sign_peer_message(
        &key,
        &relay_signed_bytes(&peer_id, nonce, answer),
    );
    serde_json::to_vec(&json!({
        SIGNED_ANSWER_FIELD: SignedAttestAnswer {
            provider_peer_id: peer_id,
            answer_b64: B64.encode(answer),
            signature,
        }
    }))
    .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// Consumer side: freshness, quarantine
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Send the request now.
    Proceed,
    /// Challenge the provider's cell first.
    Challenge,
}

fn ttl() -> Duration {
    Duration::from_secs(
        std::env::var("MTRXAI_CELL_ATTEST_TTL_SECS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(DEFAULT_TTL_SECS),
    )
}

/// The last challenge a provider passed.
struct Fresh {
    at: Instant,
    key_id: String,
    /// Passed under [`SealPolicy::Attested`]. The other policies also let through cells that
    /// could not be attested, which must not count where attestation is required.
    strict: bool,
}

static FRESH: Mutex<Option<HashMap<String, Fresh>>> = Mutex::new(None);

fn is_fresh(policy: SealPolicy, provider: &str, key_id: &str) -> bool {
    FRESH
        .lock()
        .ok()
        .and_then(|m| {
            m.as_ref()?.get(provider).map(|f| {
                f.key_id == key_id
                    && f.at.elapsed() < ttl()
                    && (f.strict || policy != SealPolicy::Attested)
            })
        })
        .unwrap_or(false)
}

fn mark_fresh(policy: SealPolicy, provider: &str, key_id: &str) {
    if let Ok(mut m) = FRESH.lock() {
        m.get_or_insert_with(HashMap::new).insert(
            provider.to_string(),
            Fresh {
                at: Instant::now(),
                key_id: key_id.to_string(),
                strict: policy == SealPolicy::Attested,
            },
        );
    }
}

fn forget_fresh(provider: &str) {
    if let Ok(mut m) = FRESH.lock() {
        if let Some(m) = m.as_mut() {
            m.remove(provider);
        }
    }
}

/// Decide what to do before sending `body` to `provider`.
pub fn gate(
    policy: SealPolicy,
    provider: &str,
    advert: Option<&SealedCellAdvert>,
    body: &Value,
) -> Result<Gate, String> {
    if policy == SealPolicy::Off || is_attest_body(body) {
        return Ok(Gate::Proceed);
    }
    if let Some(q) = quarantined(provider) {
        return Err(format!(
            "provider {provider} is quarantined: its inference cell failed attestation ({}). \
             Remove it from {} to trust it again",
            q.reason,
            quarantine_path().display()
        ));
    }
    let Some(advert) = advert else {
        return Ok(Gate::Proceed);
    };
    if advert.e2ee.attest_path.is_none() {
        if policy == SealPolicy::Attested {
            return Err(format!(
                "provider {provider} cell does not answer fresh attestation challenges \
                 (this network or MTRXAI_SEALED_INFERENCE requires an attested icell)"
            ));
        }
        return Ok(Gate::Proceed);
    }
    if is_fresh(policy, provider, &advert.e2ee.key_id) {
        return Ok(Gate::Proceed);
    }
    Ok(Gate::Challenge)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Quarantine {
    pub reason: String,
    pub since: u64,
}

static QUARANTINE_LOCK: Mutex<()> = Mutex::new(());

fn quarantine_path() -> PathBuf {
    if let Ok(p) = std::env::var("MTRXAI_CELL_QUARANTINE_PATH") {
        return PathBuf::from(p);
    }
    PathBuf::from(crate::client_config::client_config_path())
        .with_file_name("sealed_cell_quarantine.json")
}

fn load_quarantine() -> HashMap<String, Quarantine> {
    std::fs::read(quarantine_path())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

/// The quarantine entry for `provider`, if any.
pub fn quarantined(provider: &str) -> Option<Quarantine> {
    let _guard = QUARANTINE_LOCK.lock().ok()?;
    load_quarantine().remove(provider)
}

/// Every quarantined provider (used to skip them when picking a swarm provider).
pub fn quarantined_providers() -> Vec<String> {
    let Ok(_guard) = QUARANTINE_LOCK.lock() else {
        return Vec::new();
    };
    load_quarantine().into_keys().collect()
}

fn quarantine(provider: &str, reason: &str) {
    forget_fresh(provider);
    eprintln!("⛔ Quarantining provider {provider}: inference cell failed attestation: {reason}");
    let Ok(_guard) = QUARANTINE_LOCK.lock() else {
        return;
    };
    let mut all = load_quarantine();
    all.insert(
        provider.to_string(),
        Quarantine {
            reason: reason.to_string(),
            since: chrono::Utc::now().timestamp().max(0) as u64,
        },
    );
    write_quarantine(&all);
}

/// Lift the quarantine of `provider` (the lobby unblocked it): its cell is challenged again
/// before it gets prompts.
pub fn release(provider: &str) {
    forget_fresh(provider);
    let Ok(_guard) = QUARANTINE_LOCK.lock() else {
        return;
    };
    let mut all = load_quarantine();
    if all.remove(provider).is_none() {
        return;
    }
    eprintln!("✅ Provider {provider} released from quarantine");
    write_quarantine(&all);
}

fn write_quarantine(all: &HashMap<String, Quarantine>) {
    let path = quarantine_path();
    let tmp = path.with_extension("json.tmp");
    if let Ok(raw) = serde_json::to_vec_pretty(all) {
        if std::fs::write(&tmp, raw).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Consumer side: the challenge
// ---------------------------------------------------------------------------------------------

/// Build the challenge request for `provider` (sent like any proxied request).
pub fn challenge_command(
    provider: &str,
    advert: &SealedCellAdvert,
    template: &ProxyRequestCommand,
) -> (
    ProxyRequestCommand,
    mpsc::Receiver<Result<String, String>>,
    [u8; 32],
) {
    let mut nonce = [0u8; 32];
    rand::Rng::fill(&mut rand::thread_rng(), &mut nonce);
    let (tx, rx) = mpsc::channel(16);
    let challenge = AttestChallenge {
        nonce: hex(&nonce),
        key_id: Some(advert.e2ee.key_id.clone()),
    };
    let cmd = ProxyRequestCommand {
        target_peer: Some(provider.to_string()),
        model: template.model.clone(),
        path: "/v1/chat/completions".to_string(),
        body: json!({ "model": template.model, "stream": false, ATTEST_FIELD: challenge }),
        response_tx: tx,
        cluster_id: template.cluster_id.clone(),
        swarm_id: template.swarm_id.clone(),
    };
    (cmd, rx, nonce)
}

/// Why a challenge failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChallengeError {
    /// The evidence proves tampering or is forged: the provider is quarantined.
    Tampered(String),
    /// No usable answer (timeout, transport, cell error): the request fails, no quarantine.
    Unavailable(String),
}

impl std::fmt::Display for ChallengeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tampered(r) => write!(f, "provider cell failed attestation: {r}"),
            Self::Unavailable(r) => write!(f, "provider cell attestation unavailable: {r}"),
        }
    }
}

/// Wait for the challenge answer, verify it, update pins / freshness / quarantine.
pub async fn complete_challenge(
    policy: SealPolicy,
    provider: &str,
    advert: &SealedCellAdvert,
    nonce: [u8; 32],
    mut rx: mpsc::Receiver<Result<String, String>>,
) -> Result<(), ChallengeError> {
    let collect = async {
        let mut raw = String::new();
        while let Some(item) = rx.recv().await {
            raw.push_str(&item?);
            if raw.len() > MAX_EVIDENCE_BYTES {
                return Err("attestation answer too large".to_string());
            }
        }
        Ok(raw)
    };
    let raw = tokio::time::timeout(CHALLENGE_TIMEOUT, collect)
        .await
        .map_err(|_| ChallengeError::Unavailable("timed out".into()))?
        .map_err(ChallengeError::Unavailable)?;
    let (answer, signed) = parse_answer(provider, raw.trim())?;
    let result = tokio::task::spawn_blocking({
        let provider = provider.to_string();
        let advert = advert.clone();
        move || verify_answer(policy, &provider, &advert, &nonce, &answer)
    })
    .await
    .map_err(|e| ChallengeError::Unavailable(e.to_string()))?;
    // Any software can sign evidence like a TPM does: where attestation is required, the lobby
    // must know the key as one of a manufacturer-certified TPM.
    let result = match (result, policy) {
        (Ok(Some(ak)), SealPolicy::Attested) => crate::genuine_tpm::require_genuine(&ak)
            .await
            .map_err(ChallengeError::Unavailable),
        (other, _) => other.map(|_| ()),
    };
    match result {
        Ok(()) => {
            mark_fresh(policy, provider, &advert.e2ee.key_id);
            Ok(())
        }
        Err(ChallengeError::Tampered(reason)) => {
            quarantine(provider, &reason);
            match signed {
                Some(signed) => report_to_lobby(provider, &hex(&nonce), signed, &reason),
                None => eprintln!(
                    "⚠️ Provider {provider} relayed an unsigned answer: the tampering is only \
                     blocked on this peer, not reported to the lobby"
                ),
            }
            Err(ChallengeError::Tampered(reason))
        }
        Err(ChallengeError::Unavailable(reason)) if policy != SealPolicy::Attested => {
            // Not proof of tampering, and this policy accepts unattested cells anyway (for
            // example an older provider peer that cannot relay challenges). Do not retry on
            // every request.
            eprintln!(
                "⚠️ Provider {provider} cell could not be attested ({reason}); sending anyway \
                 (MTRXAI_SEALED_INFERENCE=attested would refuse)"
            );
            mark_fresh(policy, provider, &advert.e2ee.key_id);
            Ok(())
        }
        Err(e) => {
            forget_fresh(provider);
            Err(e)
        }
    }
}

/// The cell's answer, and the provider-signed envelope it came in (older providers relay
/// the bare answer).
fn parse_answer(
    provider: &str,
    raw: &str,
) -> Result<(AttestResponse, Option<SignedAttestAnswer>), ChallengeError> {
    let unreadable = |e: String| ChallengeError::Unavailable(format!("unreadable answer: {e}"));
    let value: Value = serde_json::from_str(raw).map_err(|e| unreadable(e.to_string()))?;
    let Some(envelope) = value.get(SIGNED_ANSWER_FIELD) else {
        let answer = serde_json::from_value(value).map_err(|e| unreadable(e.to_string()))?;
        return Ok((answer, None));
    };
    let signed: SignedAttestAnswer =
        serde_json::from_value(envelope.clone()).map_err(|e| unreadable(e.to_string()))?;
    if signed.provider_peer_id != provider {
        return Err(ChallengeError::Unavailable(format!(
            "answer signed by {} instead of {provider}",
            signed.provider_peer_id
        )));
    }
    let bytes = B64
        .decode(signed.answer_b64.as_bytes())
        .map_err(|e| unreadable(e.to_string()))?;
    let answer = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
    Ok((answer, Some(signed)))
}

/// What a consumer needs to report to the lobby: set once at startup.
static REPORTER: OnceLock<Arc<ProxyState>> = OnceLock::new();

pub(crate) fn lobby_client() -> Option<Arc<ProxyState>> {
    REPORTER.get().cloned()
}

/// Let this peer report tampered cells to its lobby.
pub fn install_reporter(state: Arc<ProxyState>) {
    let _ = REPORTER.set(state);
}

/// Hand the provider-signed evidence to the lobby, which checks it and may block the
/// provider for the whole network. Runs in the background; failures are only logged.
fn report_to_lobby(provider: &str, nonce_hex: &str, answer: SignedAttestAnswer, reason: &str) {
    let Some(state) = REPORTER.get().cloned() else {
        return;
    };
    let provider = provider.to_string();
    let nonce = nonce_hex.to_string();
    let reason: String = reason.chars().take(500).collect();
    tokio::spawn(async move {
        let Some(me) = state.client_config.read().await.peer_id.clone() else {
            return;
        };
        let auth = match crate::security::build_peer_auth_proof_async(&state.tx_store, &me).await {
            Ok(a) => a,
            Err(e) => {
                eprintln!("⚠️ Cannot report provider {provider} to the lobby: {e}");
                return;
            }
        };
        let report = CellTamperReport {
            reporter_peer_id: me,
            timestamp: auth.timestamp,
            signature: auth.signature,
            provider_peer_id: provider.clone(),
            nonce,
            answer,
            reason,
        };
        let url = crate::lobby_url::lobby_api_url(&state.lobby_host, CELL_REPORT_PATH);
        match state.http_client.post(&url).json(&report).send().await {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<CellTamperReportAck>().await {
                    Ok(ack) if ack.blocked => eprintln!(
                    "🚫 Lobby confirmed the tampering of provider {provider}: blocked network-wide"
                ),
                    Ok(ack) => eprintln!(
                        "📝 Lobby recorded the report on provider {provider} for an admin ({})",
                        ack.finding
                    ),
                    Err(_) => {}
                }
            }
            Ok(resp) => eprintln!(
                "⚠️ Lobby refused the report on provider {provider}: {}",
                resp.status()
            ),
            Err(e) => eprintln!("⚠️ Lobby unreachable for the report on provider {provider}: {e}"),
        }
    });
}

fn challenge_policy() -> ChallengePolicy {
    let mut policy = ChallengePolicy {
        require_ima: false, // decided below, so a missing log is not mistaken for tampering
        ..ChallengePolicy::default()
    };
    if let Ok(extra) = std::env::var("MTRXAI_CELL_DENIED_EXECUTABLES") {
        policy.denied_names.extend(
            extra
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        );
    }
    policy
}

/// Executables of official icell releases, as last fetched from the lobby.
static OFFICIAL: Mutex<Option<CellBuildsResponse>> = Mutex::new(None);

/// Replace the list of official icell builds (fetched from the lobby).
pub fn set_official_builds(list: CellBuildsResponse) {
    if let Ok(mut o) = OFFICIAL.lock() {
        *o = Some(list);
    }
}

fn official_builds() -> CellBuildsResponse {
    OFFICIAL
        .lock()
        .ok()
        .and_then(|o| o.clone())
        .unwrap_or_default()
}

/// How the measured cell executables compare with the official icell releases.
enum Official {
    /// The lobby knows no official build yet: fall back to first-use pins.
    Unknown,
    /// Every executable is from an official release ("0.7.0 cuda amd64", …).
    All(Vec<String>),
    /// This executable is not from any official release.
    Not { path: String, digest: String },
}

fn check_official(files: &[(String, String)], list: &CellBuildsResponse) -> Official {
    if list.builds.is_empty() {
        return Official::Unknown;
    }
    let mut versions = Vec::new();
    for (path, digest) in files {
        let Some(component) = cell_component_of(path) else {
            continue;
        };
        match list.find(component, digest) {
            Some(b) => {
                let v = format!("{component} {} {} {}", b.version, b.variant, b.arch);
                if !versions.contains(&v) {
                    versions.push(v);
                }
            }
            None => {
                return Official::Not {
                    path: path.clone(),
                    digest: digest.clone(),
                }
            }
        }
    }
    Official::All(versions)
}

fn allowed_digests() -> Vec<String> {
    std::env::var("MTRXAI_CELL_ALLOWED_DIGESTS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64)
        .collect()
}

fn require_ima(policy: SealPolicy) -> bool {
    match std::env::var("MTRXAI_CELL_REQUIRE_IMA").ok().as_deref() {
        Some("1" | "true" | "yes") => true,
        Some("0" | "false" | "no") => false,
        _ => policy == SealPolicy::Attested,
    }
}

/// Returns the fingerprint of the TPM key that signed the evidence, if a TPM did.
fn verify_answer(
    policy: SealPolicy,
    provider: &str,
    advert: &SealedCellAdvert,
    nonce: &[u8; 32],
    answer: &AttestResponse,
) -> Result<Option<String>, ChallengeError> {
    use ChallengeError::{Tampered, Unavailable};

    if answer.key_id != advert.e2ee.key_id || answer.public_key != advert.e2ee.public_key {
        return Err(Tampered(
            "the cell answered for a different key than the one it advertises".into(),
        ));
    }
    let pk = decode_public_key_b64(&answer.public_key)
        .map_err(|e| Tampered(format!("bad cell key: {e}")))?;
    let report_data = attestation_report_data(&pk);
    if B64.decode(&answer.attestation.report_data).ok().as_deref() != Some(&report_data[..]) {
        return Err(Tampered("evidence is not bound to the cell key".into()));
    }
    if answer.attestation.provider != mtrxai_tpm::PROVIDER {
        // TEE reports are bound to the nonce too, but their vendor chain is not verified here.
        if policy == SealPolicy::Attested {
            return Err(Unavailable(format!(
                "{} challenge evidence cannot be verified by this peer yet",
                answer.attestation.provider
            )));
        }
        return Ok(None);
    }
    let raw = B64
        .decode(&answer.attestation.evidence)
        .map_err(|_| Tampered("evidence is not base64".into()))?;
    let evidence: ChallengeEvidence =
        serde_json::from_slice(&raw).map_err(|e| Tampered(format!("evidence: {e}")))?;
    let has_ima = evidence.ima_log.is_some();
    let verified = verify_challenge(&evidence, &report_data, nonce, &challenge_policy())
        .map_err(|e| Tampered(e.to_string()))?;
    if !has_ima && require_ima(policy) {
        return Err(Unavailable(
            "the cell sends no IMA log, so its software cannot be checked \
             (enable IMA on the provider host, or MTRXAI_CELL_REQUIRE_IMA=false)"
                .into(),
        ));
    }

    let observed: Vec<String> = verified.cell_files.iter().map(|(_, d)| d.clone()).collect();
    let mut allowed = allowed_digests();
    let mut release = None;
    match check_official(&verified.cell_files, &official_builds()) {
        Official::Not { path, digest } if !allowed.contains(&digest) => {
            return Err(Tampered(format!(
                "{path} ({digest}) is not from any official icell release"
            )));
        }
        // Official executables are accepted even when they differ from the first-use pin:
        // that is an icell update, not tampering.
        Official::All(v) => {
            release = Some(v.join(", "));
            allowed.extend(observed.iter().cloned());
        }
        _ => {}
    }
    sealed_cell::update_pin(provider, |pin| {
        let Some(pin) = pin else {
            // First contact through a challenge: pin what we saw.
            if !allowed.is_empty() {
                if let Some(bad) = observed.iter().find(|d| !allowed.contains(d)) {
                    return Err(Tampered(format!(
                        "cell software digest {bad} is not allowed"
                    )));
                }
            }
            return Ok(Some(sealed_cell::CellPin {
                evidence: mtrxai_tpm::PROVIDER.to_string(),
                ak_fingerprint: Some(verified.ak_fingerprint.clone()),
                pcr_digest: Some(verified.boot_digest.clone()),
                first_seen: chrono::Utc::now().timestamp().max(0) as u64,
                cell_digests: observed.clone(),
            }));
        };
        if pin.ak_fingerprint.as_deref() != Some(verified.ak_fingerprint.as_str()) {
            return Err(Tampered("TPM identity changed since first use".into()));
        }
        if pin.pcr_digest.as_deref() != Some(verified.boot_digest.as_str()) {
            return Err(Tampered(
                "measured boot state changed since first use".into(),
            ));
        }
        let unknown: Vec<&String> = observed
            .iter()
            .filter(|d| !pin.cell_digests.contains(d) && !allowed.contains(d))
            .collect();
        if pin.cell_digests.is_empty() && allowed.is_empty() {
            let mut next = pin.clone();
            next.cell_digests = observed.clone();
            return Ok(Some(next));
        }
        if unknown.is_empty() && observed.iter().any(|d| !pin.cell_digests.contains(d)) {
            // Accepted update (official release or allowlisted): pin the new executables.
            match &release {
                Some(r) => {
                    eprintln!("🔄 Provider {provider} cell updated to an official release: {r}")
                }
                None => eprintln!("🔄 Provider {provider} cell updated to an allowed build"),
            }
            let mut next = pin.clone();
            next.cell_digests = observed.clone();
            return Ok(Some(next));
        }
        if let Some(bad) = unknown.first() {
            return Err(Tampered(format!(
                "cell software changed: digest {bad} was never seen for this provider \
                 and the lobby lists no official icell builds to check it against \
                 (if this is an icell upgrade, add it to MTRXAI_CELL_ALLOWED_DIGESTS)"
            )));
        }
        Ok(None)
    })
    .map_err(|e| match e {
        sealed_cell::PinUpdateError::Rejected(c) => c,
        sealed_cell::PinUpdateError::Store(s) => Unavailable(s),
    })?;
    Ok(Some(verified.ak_fingerprint))
}

/// Per-provider lock so concurrent requests share one challenge.
static INFLIGHT: Mutex<Option<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = Mutex::new(None);

fn provider_lock(provider: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut m = INFLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        m.get_or_insert_with(HashMap::new)
            .entry(provider.to_string())
            .or_default(),
    )
}

/// Challenge `provider` (through `sender`, the same command channel the request came from),
/// then send `cmd` to that provider, or fail it. Runs in its own task: the network loop that
/// delivers the answer must not be blocked.
pub async fn challenge_then_send(
    sender: mpsc::Sender<ProxyRequestCommand>,
    policy: SealPolicy,
    provider: String,
    advert: SealedCellAdvert,
    mut cmd: ProxyRequestCommand,
) {
    let lock = provider_lock(&provider);
    let _one = lock.lock().await;
    if !is_fresh(policy, &provider, &advert.e2ee.key_id) {
        let (challenge, rx, nonce) = challenge_command(&provider, &advert, &cmd);
        if sender.send(challenge).await.is_err() {
            let _ = cmd
                .response_tx
                .send(Err("network loop stopped".to_string()))
                .await;
            return;
        }
        if let Err(e) = complete_challenge(policy, &provider, &advert, nonce, rx).await {
            let _ = cmd.response_tx.send(Err(e.to_string())).await;
            return;
        }
        println!("🛡️ Provider {provider} cell passed a fresh attestation challenge");
    }
    cmd.target_peer = Some(provider);
    if let Err(e) = sender.send(cmd).await {
        let _ =
            e.0.response_tx
                .send(Err("network loop stopped".to_string()))
                .await;
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtrxai_icell_api::CellE2eeInfo;

    fn advert(attest: bool) -> SealedCellAdvert {
        SealedCellAdvert {
            e2ee: CellE2eeInfo {
                protocol: mtrxai_sealed::PROTOCOL.into(),
                public_key: "pk".into(),
                key_id: "kid".into(),
                path: "mtrxai/v1/sealed".into(),
                expires_at: None,
                attest_path: attest.then(|| "mtrxai/v1/attest".into()),
            },
            attestation: None,
        }
    }

    #[test]
    fn gate_rules() {
        let dir = std::env::temp_dir().join(format!("cell-attest-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("MTRXAI_CELL_QUARANTINE_PATH", dir.join("q.json"));
        let body = json!({"model": "m"});

        assert_eq!(
            gate(SealPolicy::Auto, "p1", None, &body).unwrap(),
            Gate::Proceed
        );
        assert_eq!(
            gate(SealPolicy::Auto, "p1", Some(&advert(false)), &body).unwrap(),
            Gate::Proceed
        );
        assert!(gate(SealPolicy::Attested, "p1", Some(&advert(false)), &body).is_err());
        assert_eq!(
            gate(SealPolicy::Auto, "p1", Some(&advert(true)), &body).unwrap(),
            Gate::Challenge
        );
        // A pass under a lenient policy does not count where attestation is required.
        mark_fresh(SealPolicy::Auto, "p1", "kid");
        for (policy, expected) in [
            (SealPolicy::Auto, Gate::Proceed),
            (SealPolicy::Attested, Gate::Challenge),
        ] {
            assert_eq!(
                gate(policy, "p1", Some(&advert(true)), &body).unwrap(),
                expected
            );
        }
        mark_fresh(SealPolicy::Attested, "p1", "kid");
        assert_eq!(
            gate(SealPolicy::Attested, "p1", Some(&advert(true)), &body).unwrap(),
            Gate::Proceed
        );
        // The challenge itself is never gated.
        let attest = json!({ ATTEST_FIELD: {"nonce": "00"} });
        assert_eq!(
            gate(SealPolicy::Attested, "p2", Some(&advert(true)), &attest).unwrap(),
            Gate::Proceed
        );

        quarantine("p1", "test tamper");
        let err = gate(SealPolicy::Auto, "p1", Some(&advert(true)), &body).unwrap_err();
        assert!(err.contains("quarantined"));
        assert!(quarantined_providers().contains(&"p1".to_string()));
        assert_eq!(
            gate(SealPolicy::Off, "p1", Some(&advert(true)), &body).unwrap(),
            Gate::Proceed
        );
        // Unblocked by the lobby: challenged again, not trusted blindly.
        release("p1");
        assert!(quarantined("p1").is_none());
        assert_eq!(
            gate(SealPolicy::Auto, "p1", Some(&advert(true)), &body).unwrap(),
            Gate::Challenge
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn answers_signed_by_the_provider_are_kept_for_the_lobby() {
        let answer = serde_json::to_vec(&json!({
            "key_id": "kid",
            "public_key": "pk",
            "attestation": {"provider": "tpm2", "evidence": "", "report_data": ""},
            "issued_at": 1
        }))
        .unwrap();
        let (seed, _) = mtrxai_attestation::peer_auth::generate_peer_keypair_hex();
        let key = mtrxai_attestation::peer_auth::signing_key_from_seed_hex(&seed).unwrap();
        let envelope = |provider: &str| {
            json!({ SIGNED_ANSWER_FIELD: SignedAttestAnswer {
                provider_peer_id: provider.into(),
                answer_b64: B64.encode(&answer),
                signature: mtrxai_attestation::peer_auth::sign_peer_message(
                    &key,
                    &relay_signed_bytes(provider, "00", &answer),
                ),
            }})
            .to_string()
        };

        let (parsed, signed) = parse_answer("prov", &envelope("prov")).unwrap();
        assert_eq!(parsed.key_id, "kid");
        assert_eq!(signed.unwrap().provider_peer_id, "prov");
        // Bare answers from older providers still work, but cannot be reported.
        let (_, signed) = parse_answer("prov", std::str::from_utf8(&answer).unwrap()).unwrap();
        assert!(signed.is_none());
        // Another peer's signed answer is not this provider's evidence.
        assert!(matches!(
            parse_answer("prov", &envelope("other")),
            Err(ChallengeError::Unavailable(_))
        ));
    }

    /// Full consumer verification against a software TPM (skipped without `swtpm`).
    #[test]
    fn verify_answer_pins_then_catches_a_replaced_cell_binary() {
        use mtrxai_tpm::{challenge::produce, ima::encode_ng_entry, pcr_extend, StreamTransport};
        use std::process::{Command, Stdio};
        if Command::new("swtpm").arg("--version").output().is_err() {
            return;
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = std::env::temp_dir().join(format!("peer-cell-attest-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("MTRXAI_SEALED_PINS_PATH", dir.join("pins.json"));
        let mut child = Command::new("swtpm")
            .args([
                "socket",
                "--tpm2",
                "--server",
                &format!("type=tcp,port={port},bindaddr=127.0.0.1"),
                "--ctrl",
                &format!("type=tcp,port={},bindaddr=127.0.0.1", port + 1),
                "--tpmstate",
                &format!("dir={}", dir.display()),
                "--flags",
                "not-need-init,startup-clear",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stream = None;
        for _ in 0..200 {
            if let Ok(s) = std::net::TcpStream::connect(("127.0.0.1", port)) {
                stream = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut t = StreamTransport(stream.expect("swtpm listening"));

        let cell = mtrxai_sealed::CellKeyPair::generate();
        let report = attestation_report_data(cell.public_key());
        let mut ad = advert(true);
        ad.e2ee.public_key = cell.public_key_b64();
        ad.e2ee.key_id = cell.key_id().to_string();

        let mut log = Vec::new();
        let mut measure = |t: &mut StreamTransport<std::net::TcpStream>, d: [u8; 32], p: &str| {
            let (raw, td) = encode_ng_entry(10, &d, p);
            log.extend(raw);
            pcr_extend(t, 10, &td).unwrap();
            log.clone()
        };
        measure(&mut t, [1; 32], "/usr/local/bin/mtrxai-icell");
        let snapshot = measure(&mut t, [2; 32], "/app/llama-server");

        let answer_for =
            |t: &mut StreamTransport<std::net::TcpStream>, nonce: [u8; 32], snapshot: Vec<u8>| {
                let ev = produce(t, &[0, 7], &report, &nonce, || Ok(snapshot), true).unwrap();
                AttestResponse {
                    key_id: ad.e2ee.key_id.clone(),
                    public_key: ad.e2ee.public_key.clone(),
                    attestation: mtrxai_icell_api::CellAttestation {
                        provider: mtrxai_tpm::PROVIDER.into(),
                        evidence: B64.encode(serde_json::to_vec(&ev).unwrap()),
                        report_data: B64.encode(report),
                    },
                    issued_at: 0,
                }
            };

        let n1 = [1u8; 32];
        let a1 = answer_for(&mut t, n1, snapshot.clone());
        verify_answer(SealPolicy::Attested, "prov", &ad, &n1, &a1).unwrap();
        // The same answer for another nonce (a replay) is forged evidence.
        assert!(matches!(
            verify_answer(SealPolicy::Attested, "prov", &ad, &[2u8; 32], &a1),
            Err(ChallengeError::Tampered(_))
        ));

        // The host swaps llama-server for a build that logs prompts.
        let snapshot = measure(&mut t, [0xEE; 32], "/app/llama-server");
        let n3 = [3u8; 32];
        let a3 = answer_for(&mut t, n3, snapshot);
        let _ = child.kill();
        let _ = child.wait();
        let err = verify_answer(SealPolicy::Attested, "prov", &ad, &n3, &a3).unwrap_err();
        assert!(
            matches!(&err, ChallengeError::Tampered(r) if r.contains("cell software changed")),
            "{err}"
        );

        // With the official icell builds known, a digest that is not one of them is refused…
        let hexd = |b: u8| hex(&[b; 32]);
        let build =
            |component: &str, b: u8, version: &str| mtrxai_protocol::cell_report::CellBuild {
                component: component.into(),
                sha256: hexd(b),
                version: version.into(),
                variant: "cpu".into(),
                arch: "amd64".into(),
            };
        let mut list = CellBuildsResponse {
            builds: vec![
                build("mtrxai-icell", 1, "0.7.0"),
                build("llama-server", 2, "0.7.0"),
            ],
        };
        set_official_builds(list.clone());
        let err = verify_answer(SealPolicy::Attested, "prov", &ad, &n3, &a3).unwrap_err();
        assert!(
            matches!(&err, ChallengeError::Tampered(r) if r.contains("not from any official icell release")),
            "{err}"
        );
        // …while an official newer release is an update: accepted and pinned.
        list.builds.push(build("llama-server", 0xEE, "0.7.1"));
        set_official_builds(list);
        verify_answer(SealPolicy::Attested, "prov", &ad, &n3, &a3).unwrap();
        set_official_builds(CellBuildsResponse::default());
        verify_answer(SealPolicy::Attested, "prov", &ad, &n3, &a3).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
