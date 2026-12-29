//! Genuine TPMs: registering this computer's own at the lobby, and checking those of providers.
//!
//! Evidence of an icell is only as good as the TPM that signs it, and a TPM can be software.
//! Manufacturers certify the TPMs they make, so the peer that hosts an icell sends that
//! certificate to the lobby and lets the TPM answer a challenge only it can decrypt (see
//! `mtrxai_tpm::enroll`). Consumers that require attestation ask the lobby about the key.

use crate::llm_proxy::ProxyState;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use mtrxai_tpm::ek::{EkKind, EkPublic, TpmIdentity};
use mtrxai_tpm::enroll::{
    ak_fingerprint, ActivatedCredential, GenuineTpm, GenuineTpmsResponse, TpmChallengeRequest,
    TpmChallengeResponse, TpmProof, CELL_ACTIVATE_PATH, CELL_IDENTITY_PATH, GENUINE_TPMS_PATH,
    LOBBY_CHALLENGE_PATH, LOBBY_PROOF_PATH,
};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x509_parser::prelude::*;

const TIMEOUT: Duration = Duration::from_secs(20);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the lobby's word on a provider's TPM is used.
const KNOWN_FOR: Duration = Duration::from_secs(24 * 3600);
const MAX_KNOWN: usize = 10_000;
/// Until the TPM is registered, and afterwards (a cell can be added or replaced).
const RETRY: Duration = Duration::from_secs(60);
const RECHECK: Duration = Duration::from_secs(600);
const MAX_CERT_BYTES: usize = 8192;
/// Issuer certificates fetched to complete a chain.
const MAX_ISSUERS: usize = 3;
/// Hosts issuer certificates may be fetched from.
const ISSUER_DOMAINS: &[&str] = &[
    "intel.com",
    "amd.com",
    "infineon.com",
    "st.com",
    "globalsign.com",
    "nuvoton.com",
    "microsoft.com",
];

/// Shown in the dashboard next to the icell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CellTpmStatus {
    pub genuine: bool,
    /// The manufacturer, or why the TPM is not registered.
    pub detail: String,
}

// ---------------------------------------------------------------------------------------------
// Consumer side
// ---------------------------------------------------------------------------------------------

static KNOWN: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

fn known(ak: &str) -> bool {
    KNOWN.lock().ok().is_some_and(|k| {
        k.as_ref()
            .and_then(|k| k.get(ak))
            .is_some_and(|at| at.elapsed() < KNOWN_FOR)
    })
}

fn remember(ak: &str) {
    if let Ok(mut k) = KNOWN.lock() {
        let k = k.get_or_insert_with(HashMap::new);
        if k.len() >= MAX_KNOWN {
            k.retain(|_, at| at.elapsed() < KNOWN_FOR);
        }
        k.insert(ak.to_string(), Instant::now());
    }
}

/// `Err` says why the TPM with this attestation key is not accepted as genuine.
pub async fn require_genuine(ak: &str) -> Result<(), String> {
    if known(ak) {
        return Ok(());
    }
    let state = crate::cell_attest::lobby_client()
        .ok_or("the lobby cannot be asked whether the TPM is genuine")?;
    if lookup(&state.http_client, &state.lobby_host, ak)
        .await?
        .is_some()
    {
        remember(ak);
        return Ok(());
    }
    Err(
        "its TPM is not registered as genuine (the provider must update its peer and icell, \
         or its TPM has no manufacturer certificate)"
            .into(),
    )
}

async fn lookup(
    http: &reqwest::Client,
    lobby_host: &str,
    ak: &str,
) -> Result<Option<GenuineTpm>, String> {
    let resp = http
        .get(crate::lobby_url::lobby_api_url(
            lobby_host,
            GENUINE_TPMS_PATH,
        ))
        .query(&[("ak", ak)])
        .timeout(LOOKUP_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("lobby unreachable: {e}"))?;
    let list: GenuineTpmsResponse = read_json(resp, "lobby").await?;
    Ok(list.tpms.into_iter().find(|t| t.ak_fingerprint == ak))
}

async fn read_json<T: DeserializeOwned>(resp: reqwest::Response, who: &str) -> Result<T, String> {
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("{who}: {e}"))?;
    if !status.is_success() {
        let why: String = text.chars().take(200).collect();
        return Err(format!("{who} answered {status}: {why}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("unreadable answer from the {who}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Provider side
// ---------------------------------------------------------------------------------------------

/// Keep this computer's icell TPM registered for as long as the process runs.
pub fn spawn_registration(state: Arc<ProxyState>) {
    if state.lobby_host.trim().is_empty() {
        return;
    }
    tokio::spawn(async move {
        loop {
            let status = match register(&state).await {
                Ok(None) => None,
                Ok(Some(tpm)) => Some(CellTpmStatus {
                    genuine: true,
                    detail: tpm.manufacturer,
                }),
                Err(detail) => Some(CellTpmStatus {
                    genuine: false,
                    detail,
                }),
            };
            let genuine = status.as_ref().is_some_and(|s| s.genuine);
            {
                let mut shared = state.shared_state.lock().await;
                if shared.cell_tpm != status {
                    match &status {
                        Some(s) if s.genuine => {
                            println!("🛡️ This icell's TPM is genuine ({})", s.detail)
                        }
                        Some(s) => eprintln!("⚠️ This icell's TPM is not registered: {}", s.detail),
                        None => {}
                    }
                    shared.cell_tpm = status;
                }
            }
            tokio::time::sleep(if genuine { RECHECK } else { RETRY }).await;
        }
    });
}

/// Register the TPM of the attached icell. `None` when there is no icell that uses a TPM.
pub async fn register(state: &ProxyState) -> Result<Option<GenuineTpm>, String> {
    let Some(cell) = state.llm_registry.inner.first_sealed_cell_backend().await else {
        return Ok(None);
    };
    let ask_cell = |path: &'static str, body: Vec<u8>| {
        let cell = cell.clone();
        async move {
            tokio::time::timeout(
                TIMEOUT,
                cell.forward_post_bytes(path, "application/json", body, &[]),
            )
            .await
            .map_err(|_| "the icell did not answer in time".to_string())?
            .map_err(|e| format!("icell unreachable: {e}"))
        }
    };
    let resp = ask_cell(CELL_IDENTITY_PATH, b"{}".to_vec()).await?;
    if matches!(resp.status().as_u16(), 403 | 404 | 405) {
        // No TPM in use, or an icell older than this check.
        return Ok(None);
    }
    let id: TpmIdentity = read_json(resp, "icell").await?;
    let ak = ak_fingerprint(&id.ak_x, &id.ak_y).map_err(|e| e.to_string())?;
    if let Some(tpm) = lookup(&state.http_client, &state.lobby_host, &ak).await? {
        return Ok(Some(tpm));
    }

    let me = state
        .client_config
        .read()
        .await
        .peer_id
        .clone()
        .filter(|p| !p.trim().is_empty())
        .ok_or("this peer is not registered at the lobby yet")?;
    let certificate = match &id.certificate {
        Some(hex) => unhex(hex)?,
        None => fetch_certificate(&state.http_client, &id).await?,
    };
    let mut chain = id.chain.clone();
    chain.extend(
        fetch_issuers(&state.http_client, &certificate)
            .await
            .iter()
            .map(|der| to_hex(der)),
    );

    let auth = crate::security::build_peer_auth_proof_async(&state.tx_store, &me)
        .await
        .map_err(|e| e.to_string())?;
    let challenge: TpmChallengeResponse = ask_lobby(
        state,
        LOBBY_CHALLENGE_PATH,
        &TpmChallengeRequest {
            peer_id: me.clone(),
            timestamp: auth.timestamp,
            signature: auth.signature,
            ak_x: id.ak_x.clone(),
            ak_y: id.ak_y.clone(),
            certificate: to_hex(&certificate),
            chain,
        },
    )
    .await?;
    let body = serde_json::to_vec(&challenge.credential).map_err(|e| e.to_string())?;
    let activated: ActivatedCredential =
        read_json(ask_cell(CELL_ACTIVATE_PATH, body).await?, "icell").await?;
    let auth = crate::security::build_peer_auth_proof_async(&state.tx_store, &me)
        .await
        .map_err(|e| e.to_string())?;
    ask_lobby(
        state,
        LOBBY_PROOF_PATH,
        &TpmProof {
            peer_id: me,
            timestamp: auth.timestamp,
            signature: auth.signature,
            challenge_id: challenge.challenge_id,
            secret: activated.secret,
        },
    )
    .await
    .map(Some)
}

async fn ask_lobby<T: DeserializeOwned>(
    state: &ProxyState,
    path: &str,
    body: &impl Serialize,
) -> Result<T, String> {
    let resp = state
        .http_client
        .post(crate::lobby_url::lobby_api_url(&state.lobby_host, path))
        .json(body)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("lobby unreachable: {e}"))?;
    read_json(resp, "lobby").await
}

// ---------------------------------------------------------------------------------------------
// Certificates that are not in the TPM
// ---------------------------------------------------------------------------------------------

/// Where the manufacturer publishes the certificate of `ek`: Intel and AMD do not store it in
/// every TPM. Same addresses as `tpm2_getekcertificate` of tpm2-tools.
fn certificate_url(manufacturer: &str, ek: &EkPublic) -> Option<String> {
    let key = unhex(&ek.key).ok()?;
    let mut h = Sha256::new();
    match manufacturer {
        "INTC" => {
            h.update(&key);
            if ek.kind == EkKind::Rsa2048 {
                h.update([1, 0, 1]); // exponent
            }
            // Padded, with the padding escaped.
            let name = URL_SAFE_NO_PAD.encode(h.finalize()) + "%3D";
            Some(format!("https://ekop.intel.com/ekcertservice/{name}"))
        }
        "AMD" => {
            match ek.kind {
                EkKind::Rsa2048 => h.update([0, 0, 0x22, 0x22, 0, 1, 0, 1]),
                EkKind::P256 => h.update([0, 0, 0x44, 0x44]),
            }
            h.update(&key);
            let name = to_hex(&h.finalize()[..16]);
            Some(format!("https://ftpm.amd.com/pki/aia/{name}"))
        }
        _ => None,
    }
}

async fn fetch_certificate(http: &reqwest::Client, id: &TpmIdentity) -> Result<Vec<u8>, String> {
    let mut last = format!(
        "this TPM ({}) holds no manufacturer certificate",
        if id.manufacturer.is_empty() {
            "unknown manufacturer"
        } else {
            &id.manufacturer
        }
    );
    for url in id
        .eks
        .iter()
        .filter_map(|ek| certificate_url(&id.manufacturer, ek))
    {
        match fetch(http, &url).await {
            Ok(body) => match certificate_in(&body) {
                Some(der) => return Ok(der),
                None => last = "the manufacturer sent no readable certificate".into(),
            },
            Err(e) => last = format!("the manufacturer has no certificate for this TPM: {e}"),
        }
    }
    Err(last)
}

async fn fetch(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = http
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > 4 * MAX_CERT_BYTES {
            return Err("answer too large".into());
        }
    }
    Ok(body)
}

/// A certificate as DER, PEM, or Intel's JSON (`{"certificate": "<base64url>"}`).
fn certificate_in(body: &[u8]) -> Option<Vec<u8>> {
    let der = if let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) {
        let text = json.get("certificate")?.as_str()?.replace("%3D", "");
        URL_SAFE_NO_PAD
            .decode(
                text.trim_end_matches('=')
                    .replace('+', "-")
                    .replace('/', "_"),
            )
            .ok()?
    } else if body.starts_with(b"-----BEGIN") {
        parse_x509_pem(body).ok()?.1.contents
    } else {
        body.to_vec()
    };
    let (rest, _) = X509Certificate::from_der(&der).ok()?;
    let length = der.len() - rest.len();
    (length <= MAX_CERT_BYTES).then(|| der[..length].to_vec())
}

/// Address of the issuer's certificate, when it is on a manufacturer's site.
fn issuer_url(der: &[u8]) -> Option<String> {
    let (_, cert) = X509Certificate::from_der(der).ok()?;
    cert.extensions().iter().find_map(|ext| {
        let ParsedExtension::AuthorityInfoAccess(aia) = ext.parsed_extension() else {
            return None;
        };
        aia.accessdescs.iter().find_map(|d| {
            let GeneralName::URI(uri) = &d.access_location else {
                return None;
            };
            let host = reqwest::Url::parse(uri).ok()?.host_str()?.to_lowercase();
            let ours = ISSUER_DOMAINS
                .iter()
                .any(|d| host == *d || host.ends_with(&format!(".{d}")));
            (d.access_method.to_id_string() == "1.3.6.1.5.5.7.48.2" && ours)
                .then(|| uri.to_string())
        })
    })
}

/// Issuers of `certificate` that the lobby may not have. It checks them, so failing to get
/// one is not an error here.
async fn fetch_issuers(http: &reqwest::Client, certificate: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    while out.len() < MAX_ISSUERS {
        let Some(url) = issuer_url(out.last().map_or(certificate, |c| c)) else {
            break;
        };
        match fetch(http, &url)
            .await
            .ok()
            .as_deref()
            .and_then(certificate_in)
        {
            Some(der) if !out.contains(&der) => out.push(der),
            _ => break,
        }
    }
    out
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>, String> {
    if !s.is_ascii() || s.len() % 2 != 0 {
        return Err("malformed hex from the icell".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manufacturers_are_asked_about_the_right_key() {
        let rsa = EkPublic {
            kind: EkKind::Rsa2048,
            key: "ab".repeat(256),
        };
        let intel = certificate_url("INTC", &rsa).unwrap();
        assert!(intel.starts_with("https://ekop.intel.com/ekcertservice/"));
        assert_eq!(intel.rsplit('/').next().unwrap().len(), 43 + 3);
        let amd = certificate_url("AMD", &rsa).unwrap();
        assert_eq!(amd.rsplit('/').next().unwrap().len(), 32);
        assert!(certificate_url("IBM", &rsa).is_none());
    }

    #[tokio::test]
    async fn a_known_tpm_needs_no_lobby() {
        remember("aa");
        assert!(require_genuine("aa").await.is_ok());
        assert!(!known("bb"));
    }

    #[test]
    fn junk_is_not_a_certificate() {
        for body in [
            &b"<html>"[..],
            b"{}",
            br#"{"certificate":"AAAA"}"#,
            b"-----BEGIN x",
        ] {
            assert!(certificate_in(body).is_none());
        }
    }
}
