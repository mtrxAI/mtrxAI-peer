//! Remote control of a peer's agents from the user's own paired devices.
//!
//! Control calls travel over the dedicated device link ([`super::link`]), not over clusters or
//! swarms. A call is a signed [`ControlEnvelope`]: the desktop verifies the HMAC with the
//! per-device secret, binds the device to its link identity on first use, and replays the call on
//! its own local API (allow-listed paths only), returning `{status, body}`.
//!
//! Members of clusters and swarms can only reach the inference tasks (detection, OCR, STT, TTS)
//! the owner offers on that network ([`super::policy`]); agent control is never exposed there.

use super::config::{now_secs, PairedDevice, RemotePeer};
use super::policy::{self, NetworkRef, Scope, Task};
use super::AgentHarness;
use crate::llm_proxy::ProxyState;
use base64::Engine;
use hmac::{Hmac, Mac};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// How a control envelope arrived.
#[derive(Debug, Clone)]
pub enum Transport {
    /// Dedicated device link; `peer` is the caller's link identity (noise-authenticated).
    DeviceLink { peer: String },
    /// Inference transport of a cluster or swarm: offered tasks only, never agent control.
    Network(NetworkRef),
}

pub const CONTROL_PATH: &str = "/mtrxai/control/v1";
pub const PAIRING_PREFIX: &str = "mtrxai-pair:";
/// Header set on control requests replayed on the local API.
pub const REMOTE_DEVICE_HEADER: &str = "x-mtrxai-remote-device";
/// Value of [`REMOTE_DEVICE_HEADER`] for cluster and swarm members.
pub const NETWORK_CALLER: &str = "network";
/// Header proving that [`REMOTE_DEVICE_HEADER`] was set by [`handle_control`] after it verified the
/// call, and not by another program that can reach the local API.
pub const LINK_PROOF_HEADER: &str = "x-mtrxai-link-proof";
static LINK_PROOF: Lazy<String> = Lazy::new(random_secret);
const MAX_CLOCK_SKEW_SECS: u64 = 300;
/// Unclaimed pairing codes expire.
const PAIRING_TTL_SECS: u64 = 30 * 60;
const REMOTE_CALL_TIMEOUT: Duration = Duration::from_secs(180);

/// The paired device a local API call was replayed for; `None` for this computer's own user
/// interface. An error when the call only claims to come from a device.
pub fn verified_device(headers: &axum::http::HeaderMap) -> Result<Option<String>, String> {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    if !headers.contains_key(REMOTE_DEVICE_HEADER) {
        return Ok(None);
    }
    match (get(REMOTE_DEVICE_HEADER), get(LINK_PROOF_HEADER)) {
        (Some(d), Some(p)) if p == LINK_PROOF.as_str() => Ok(Some(d.to_string())),
        _ => Err("this call did not come through the device link".into()),
    }
}

pub fn is_control_path(path: &str) -> bool {
    path == CONTROL_PATH
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlEnvelope {
    pub v: u8,
    #[serde(default)]
    pub device_id: Option<String>,
    pub ts: u64,
    pub nonce: String,
    pub method: String,
    pub path: String,
    /// JSON-encoded request body ("" for none) — signed verbatim.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub sig: Option<String>,
    /// Where the calling device lets its data go ([`policy::Ceiling`]). Not part of the signature,
    /// so that older desktops still accept the call; the link itself is authenticated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<String>,
}

impl ControlEnvelope {
    fn signing_input(&self) -> String {
        format!(
            "mtrxai-control\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.v,
            self.device_id.as_deref().unwrap_or(""),
            self.ts,
            self.nonce,
            self.method.to_ascii_uppercase(),
            self.path,
            self.body
        )
    }

    pub fn sign(&mut self, secret: &str) {
        self.sig = Some(hmac_hex(secret, &self.signing_input()));
    }

    pub fn verify(&self, secret: &str) -> bool {
        let Some(sig) = self.sig.as_deref() else {
            return false;
        };
        let Ok(sig_bytes) = hex::decode(sig) else {
            return false;
        };
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
            return false;
        };
        mac.update(self.signing_input().as_bytes());
        mac.verify_slice(&sig_bytes).is_ok()
    }
}

fn hmac_hex(secret: &str, input: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(input.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn random_secret() -> String {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).expect("os rng");
    hex::encode(b)
}

// ---------------------------------------------------------------------------------------------
// Allow-list of local API calls a paired device may make.
// ---------------------------------------------------------------------------------------------

/// What a network member (`authenticated: false`) or a paired device may reach.
pub fn remote_route_allowed(method: &str, path: &str, authenticated: bool) -> bool {
    let p = path.split('?').next().unwrap_or("");
    if p.contains("..") || p.contains("//") {
        return false;
    }
    // The URL parser also resolves `%2e%2e`, turns `\` into `/` and drops tabs and newlines: only
    // accept a path that it leaves as it is, or the call would reach another route than checked.
    if !reqwest::Url::parse(&format!("http://peer{path}")).is_ok_and(|u| u.path() == p) {
        return false;
    }
    let m = method.to_ascii_uppercase();
    if Task::from_call(&m, path).is_some() {
        return true;
    }
    if !authenticated {
        return false;
    }
    if m == "POST" && p == "/api/client/vision/analyze" {
        return true;
    }
    if m == "GET" && p == "/api/client/vision/status" {
        return true;
    }
    if m == "GET"
        && matches!(
            p,
            "/api/client/agent/info" | "/api/client/chat/models" | "/api/client/agent/browse" | "/api/client/agent/skills"
        )
    {
        return true;
    }
    if p == "/api/client/agent/keep-awake" {
        return m == "GET" || m == "POST";
    }
    if p == "/api/client/agent/schedules" {
        return m == "GET" || m == "POST";
    }
    if let Some(rest) = p.strip_prefix("/api/client/agent/schedules/") {
        let parts: Vec<&str> = rest.split('/').collect();
        return match (m.as_str(), parts.as_slice()) {
            ("PUT" | "DELETE", [id]) => !id.is_empty(),
            ("PUT", [id, "project"]) => !id.is_empty(),
            ("POST", [id, "run"]) => !id.is_empty(),
            _ => false,
        };
    }
    if p == "/api/client/agent/projects" {
        return m == "GET";
    }
    if let Some(id) = p.strip_prefix("/api/client/agent/projects/") {
        return matches!(m.as_str(), "PUT" | "DELETE") && !id.is_empty() && !id.contains('/');
    }
    if p == "/api/client/agent/sessions" {
        return m == "GET" || m == "POST";
    }
    if let Some(rest) = p.strip_prefix("/api/client/agent/sessions/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.is_empty() || parts[0].is_empty() {
            return false;
        }
        return match (m.as_str(), &parts[1..]) {
            ("GET" | "DELETE", []) => true,
            ("GET", ["events"]) => true,
            ("POST", ["messages" | "uploads" | "cancel" | "stop"]) => true,
            ("PUT", ["model" | "project"]) => true,
            ("POST", ["approvals", id]) => !id.is_empty(),
            _ => false,
        };
    }
    false
}

// ---------------------------------------------------------------------------------------------
// Provider side (desktop)
// ---------------------------------------------------------------------------------------------

async fn check_nonce(h: &AgentHarness, device: &str, nonce: &str, now: u64) -> bool {
    let mut n = h.nonces.lock().await;
    n.retain(|_, ts| now.saturating_sub(*ts) <= MAX_CLOCK_SKEW_SECS * 2);
    let key = format!("{device}:{nonce}");
    if n.contains_key(&key) {
        return false;
    }
    n.insert(key, now);
    true
}

fn control_error(status: u16, msg: &str) -> String {
    json!({"status": status, "body": {"error": msg}}).to_string()
}

/// Handle an inbound control envelope. Returns the JSON response text.
pub async fn handle_control(state: &ProxyState, env: &ControlEnvelope, transport: Transport) -> String {
    let h = super::harness(state);
    if env.v != 1 {
        return control_error(400, "unsupported control version");
    }
    let now = now_secs();
    if env.ts.abs_diff(now) > MAX_CLOCK_SKEW_SECS {
        return control_error(401, "request timestamp outside the allowed window (check device clocks)");
    }

    let cfg = h.config.read().await.clone();
    let mut device_id: Option<String> = None;
    if let Transport::DeviceLink { peer } = &transport {
        let Some(dev) = env.device_id.as_deref().filter(|d| !d.is_empty()) else {
            return control_error(401, "device link calls must be signed by a paired device");
        };
        let Some(device) = cfg.paired_devices.iter().find(|d| d.device_id == dev) else {
            return control_error(401, "device is not paired with this peer");
        };
        if !device.claimed && now.saturating_sub(device.created_at) > PAIRING_TTL_SECS {
            return control_error(401, "pairing code expired; create a new one on the desktop");
        }
        if let Some(bound) = device.link_peer_id.as_deref() {
            if bound != peer {
                return control_error(401, "this pairing is bound to another device");
            }
        }
        if !env.verify(&device.secret) {
            return control_error(401, "invalid request signature");
        }
        if !check_nonce(&h, dev, &env.nonce, now).await {
            return control_error(401, "replayed request");
        }
        device_id = Some(dev.to_string());
        mark_device_seen(&h, dev, peer, now).await;
    }

    let authenticated = device_id.is_some();
    if !remote_route_allowed(&env.method, &env.path, authenticated) {
        return control_error(403, "this call is not allowed remotely");
    }
    if let Transport::Network(net) = &transport {
        let Some(task) = Task::from_call(&env.method, &env.path) else {
            return control_error(403, "this call is not allowed remotely");
        };
        let shared = {
            let client = state.client_config.read().await;
            policy::shares(&cfg, &client, task, net)
        };
        if !shared {
            return control_error(403, &format!("this peer does not share {} here", task.model()));
        }
        if !policy::can_serve(state, &cfg, task).await {
            return control_error(503, &format!("{} is not available on this peer", task.model()));
        }
    }

    if authenticated {
        // Choosing how long to stay awake is not work by itself.
        let acts = !env.method.eq_ignore_ascii_case("GET") && !env.path.ends_with("/keep-awake");
        h.keep_awake_for_device(acts);
    }

    let url = format!("{}{}", h.local_base_url(), env.path);
    let method = reqwest::Method::from_bytes(env.method.to_ascii_uppercase().as_bytes())
        .unwrap_or(reqwest::Method::GET);
    let mut req = h
        .http
        .request(method, url)
        .header(REMOTE_DEVICE_HEADER, device_id.clone().unwrap_or_else(|| NETWORK_CALLER.into()))
        .header(LINK_PROOF_HEADER, LINK_PROOF.as_str());
    if let (true, Some(c)) = (authenticated, &env.ceiling) {
        req = req.header(policy::DATA_CEILING_HEADER, policy::Ceiling::decode(c).encode());
    }
    if !env.body.is_empty() {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(env.body.clone());
    }
    match req.send().await {
        Ok(res) => {
            let status = res.status().as_u16();
            let text = res.text().await.unwrap_or_default();
            let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
            let mut out = json!({"status": status, "body": body});
            if !authenticated {
                // Lets the caller name the peer and keep using it for the next frames.
                out["peer_id"] = json!(state.shared_state.lock().await.peer_id);
            }
            out.to_string()
        }
        Err(e) => control_error(502, &format!("local call failed: {e}")),
    }
}

async fn mark_device_seen(h: &AgentHarness, device_id: &str, link_peer: &str, now: u64) {
    let mut cfg = h.config.read().await.clone();
    let mut changed = false;
    if let Some(d) = cfg.paired_devices.iter_mut().find(|d| d.device_id == device_id) {
        let stale = d.last_seen_at.map(|t| now.saturating_sub(t) > 60).unwrap_or(true);
        if !d.claimed || stale || d.link_peer_id.is_none() {
            d.claimed = true;
            d.last_seen_at = Some(now);
            d.link_peer_id.get_or_insert_with(|| link_peer.to_string());
            changed = true;
        }
    }
    if changed {
        let _ = h.save_config(cfg).await;
    }
}

/// Cluster/swarm entry point (offered tasks only), as a single-chunk stream for
/// [`crate::llm_proxy::ProxyState::forward_network_stream`].
pub async fn control_stream(
    state: &ProxyState,
    body: &Value,
    net: Option<&NetworkRef>,
) -> std::pin::Pin<
    Box<dyn futures_util::Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Send>,
> {
    let text = match (serde_json::from_value::<ControlEnvelope>(body.clone()), net) {
        (Ok(mut env), Some(net)) => {
            // Device signatures are meaningless here; network callers are always anonymous.
            env.device_id = None;
            handle_control(state, &env, Transport::Network(net.clone())).await
        }
        (Ok(_), None) => control_error(403, "this call is not allowed on this transport"),
        (Err(e), _) => control_error(400, &format!("invalid control envelope: {e}")),
    };
    Box::pin(futures_util::stream::once(async move {
        Ok(axum::body::Bytes::from(text))
    }))
}

// ---------------------------------------------------------------------------------------------
// Pairing
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPayload {
    pub v: u8,
    pub name: String,
    /// mtrxAI peer id (informational).
    #[serde(default)]
    pub peer_id: String,
    /// Device-link libp2p identity.
    pub link_peer_id: String,
    /// Dialable device-link addresses.
    #[serde(default)]
    pub addrs: Vec<String>,
    pub device_id: String,
    pub secret: String,
}

pub fn encode_pairing(p: &PairingPayload) -> String {
    let json = serde_json::to_vec(p).expect("pairing json");
    format!(
        "{PAIRING_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
    )
}

pub fn decode_pairing(code: &str) -> Result<PairingPayload, String> {
    let code = code.trim();
    let raw = code.strip_prefix(PAIRING_PREFIX).unwrap_or(code);
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw.trim_end_matches('='))
        .map_err(|_| "pairing code is not valid".to_string())?;
    let p: PairingPayload =
        serde_json::from_slice(&bytes).map_err(|_| "pairing code is not valid".to_string())?;
    if p.v != 2 || p.link_peer_id.is_empty() || p.secret.len() < 32 {
        return Err("pairing code is incomplete or from an older version".into());
    }
    Ok(p)
}

/// Desktop: create a one-time pairing code for a new device.
pub async fn create_pairing(state: &ProxyState, device_name: Option<String>) -> Result<(String, PairedDevice), String> {
    let h = super::harness(state);
    let link = super::link::get().ok_or("the device link is not running on this peer")?;
    let addrs = link.shareable_addrs().await;
    if addrs.is_empty() {
        return Err("the device link has no reachable address yet; retry in a few seconds".into());
    }
    let (peer_id, peer_name) = {
        let cfg = state.client_config.read().await;
        (
            cfg.peer_id.clone().unwrap_or_default(),
            cfg.service_name.clone().unwrap_or_else(|| "Desktop peer".into()),
        )
    };
    let device = PairedDevice {
        device_id: uuid::Uuid::new_v4().to_string(),
        name: device_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Mobile device".into()),
        secret: random_secret(),
        created_at: now_secs(),
        last_seen_at: None,
        claimed: false,
        link_peer_id: None,
        approval_pin: None,
    };
    let payload = PairingPayload {
        v: 2,
        name: peer_name,
        peer_id,
        link_peer_id: link.peer_id.to_string(),
        addrs,
        device_id: device.device_id.clone(),
        secret: device.secret.clone(),
    };
    let mut cfg = h.config.read().await.clone();
    let now = now_secs();
    cfg.paired_devices
        .retain(|d| d.claimed || now.saturating_sub(d.created_at) <= PAIRING_TTL_SECS);
    cfg.paired_devices.push(device.clone());
    h.save_config(cfg).await?;
    link.refresh_relays();
    Ok((encode_pairing(&payload), device))
}

/// Phone: accept a pairing code and claim it with a first signed call.
pub async fn add_remote(state: &ProxyState, code: &str, name: Option<String>) -> Result<(RemotePeer, Option<String>), String> {
    let p = decode_pairing(code)?;
    let h = super::harness(state);
    if let Some(link) = super::link::get() {
        if link.peer_id.to_string() == p.link_peer_id {
            return Err("this pairing code belongs to this same peer".into());
        }
    }
    let remote = RemotePeer {
        remote_id: uuid::Uuid::new_v4().to_string(),
        name: name.filter(|n| !n.trim().is_empty()).unwrap_or(p.name),
        peer_id: p.peer_id,
        link_peer_id: p.link_peer_id,
        addrs: p.addrs,
        device_id: p.device_id,
        secret: p.secret,
        created_at: now_secs(),
    };
    let mut cfg = h.config.read().await.clone();
    // Pairing the same computer again gives it a new id: keep it as the camera's chosen device.
    let same = |r: &RemotePeer| r.link_peer_id == remote.link_peer_id;
    if cfg.remotes.iter().any(|r| same(r) && cfg.vision.run_on_remote.as_ref() == Some(&r.remote_id)) {
        cfg.vision.run_on_remote = Some(remote.remote_id.clone());
    }
    cfg.remotes.retain(|r| !same(r));
    cfg.remotes.push(remote.clone());
    h.save_config(cfg).await?;
    // Claim the code right away so it cannot be reused by anyone else.
    let warning = match call_remote(state, &remote, "GET", "/api/client/agent/info", None).await {
        Ok(r) if r.status < 300 => None,
        Ok(r) => Some(format!("paired, but the desktop answered {}: {}", r.status, r.body)),
        Err(e) => Some(format!("paired, but the desktop is not reachable yet: {e}")),
    };
    Ok((remote, warning))
}

// ---------------------------------------------------------------------------------------------
// Consumer side (phone)
// ---------------------------------------------------------------------------------------------

/// One in-flight call per network: the swarm E2EE path keeps a single active stream per
/// consumer, so concurrent calls to the same peer would supersede each other.
static CALL_LOCKS: Lazy<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    Lazy::new(|| std::sync::Mutex::new(HashMap::new()));

fn call_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    CALL_LOCKS
        .lock()
        .expect("call locks")
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteResponse {
    pub status: u16,
    pub body: Value,
}

fn new_envelope(method: &str, path: &str, body: Option<&Value>) -> ControlEnvelope {
    ControlEnvelope {
        v: 1,
        device_id: None,
        ts: now_secs(),
        nonce: uuid::Uuid::new_v4().simple().to_string(),
        method: method.to_ascii_uppercase(),
        path: path.to_string(),
        body: body.map(|b| b.to_string()).unwrap_or_default(),
        sig: None,
        ceiling: None,
    }
}

/// Peer that last answered a task on a network. Reusing it keeps the open connection for live video
/// instead of asking the lobby for a peer on every frame.
static LAST_PROVIDER: Lazy<std::sync::Mutex<HashMap<(NetworkRef, Task), String>>> =
    Lazy::new(|| std::sync::Mutex::new(HashMap::new()));

/// Result of a task run by a network member.
pub struct NetworkAnswer {
    pub response: RemoteResponse,
    pub peer_id: Option<String>,
}

/// Run `task` on a member of `net`. `scope` must allow that network: this is the last check before
/// camera or voice data leaves the user's devices.
pub async fn call_network_task(
    state: &ProxyState,
    scope: &Scope,
    net: &NetworkRef,
    task: Task,
    body: &Value,
) -> Result<NetworkAnswer, String> {
    let key = (net.clone(), task);
    let last = LAST_PROVIDER.lock().expect("providers").get(&key).cloned();
    if let Some(peer) = last {
        match call_network_peer(state, scope, net, task, Some(peer), body).await {
            Ok(a) if a.response.status < 300 || a.response.status == 400 => return Ok(a),
            // Gone, busy or no longer sharing: let the network pick another peer.
            _ => {
                LAST_PROVIDER.lock().expect("providers").remove(&key);
            }
        }
    }
    let answer = call_network_peer(state, scope, net, task, None, body).await?;
    if let (true, Some(peer)) = (answer.response.status < 300, &answer.peer_id) {
        LAST_PROVIDER.lock().expect("providers").insert(key, peer.clone());
    }
    Ok(answer)
}

/// Like [`call_network_task`] for one given peer (`None`: chosen by the network).
pub async fn call_network_peer(
    state: &ProxyState,
    scope: &Scope,
    net: &NetworkRef,
    task: Task,
    peer_id: Option<String>,
    body: &Value,
) -> Result<NetworkAnswer, String> {
    if scope.kind != task.data() || !scope.allows_network(net) {
        return Err(scope.network_blocked(task.model()));
    }
    let mut envelope = serde_json::to_value(new_envelope("POST", task.path(), Some(body))).map_err(|e| e.to_string())?;
    // Providers match the request against the model the connection was approved for.
    envelope["model"] = json!(task.model());
    let lock = call_lock(&format!("{}:{}", net.kind(), net.id()));
    let _guard = lock.lock().await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let (cluster_id, swarm_id) = match net {
        NetworkRef::Cluster(id) => (Some(id.clone()), None),
        NetworkRef::Swarm(id) => (None, Some(id.clone())),
    };
    let cmd = crate::shared::ProxyRequestCommand {
        target_peer: peer_id,
        model: task.model().to_string(),
        path: CONTROL_PATH.to_string(),
        body: envelope,
        response_tx: tx,
        cluster_id,
        swarm_id,
    };
    let sender = {
        let app = state.shared_state.lock().await;
        match net {
            NetworkRef::Cluster(_) => app.proxy_request_tx.clone(),
            NetworkRef::Swarm(_) => app.swarm_proxy_request_tx.clone(),
        }
    };
    sender
        .send(cmd)
        .await
        .map_err(|_| format!("the {} transport is not running", net.kind()))?;
    let mut buf = String::new();
    let collect = async {
        while let Some(item) = rx.recv().await {
            buf.push_str(&item?);
        }
        Ok::<(), String>(())
    };
    match tokio::time::timeout(REMOTE_CALL_TIMEOUT, collect).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(format!("peer unreachable: {e}")),
        Err(_) => return Err("the peer did not answer in time".into()),
    }
    let peer_id = serde_json::from_str::<Value>(buf.trim())
        .ok()
        .and_then(|v| v.get("peer_id").and_then(|p| p.as_str()).map(str::to_string));
    Ok(NetworkAnswer {
        response: parse_control_response(&buf)?,
        peer_id,
    })
}

/// Error message of a failed remote call.
pub fn error_text(res: &RemoteResponse) -> String {
    res.body
        .get("error")
        .and_then(|e| e.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| res.body.to_string())
}

pub fn parse_control_response(buf: &str) -> Result<RemoteResponse, String> {
    let trimmed = buf.trim();
    if trimmed.is_empty() {
        return Err("empty response from remote peer".into());
    }
    let v: Value = serde_json::from_str(trimmed)
        .map_err(|_| "remote peer returned an invalid response (is it running mtrxAI ≥ 0.5?)".to_string())?;
    let status = v.get("status").and_then(|s| s.as_u64()).unwrap_or(502) as u16;
    Ok(RemoteResponse { status, body: v.get("body").cloned().unwrap_or(Value::Null) })
}

/// Call that carries camera or voice data to a paired remote, which must respect `scope` too.
pub async fn call_remote_scoped(
    state: &ProxyState,
    remote: &RemotePeer,
    path: &str,
    body: &Value,
    scope: &Scope,
) -> Result<RemoteResponse, String> {
    call_remote_with(state, remote, "POST", path, Some(body), Some(scope.ceiling().encode())).await
}

/// Signed call to a paired remote over the device link.
pub async fn call_remote(
    state: &ProxyState,
    remote: &RemotePeer,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<RemoteResponse, String> {
    // A call relayed for the UI (camera page driving the desktop directly) carries data too.
    let kind = match path.split('?').next().unwrap_or("") {
        p if p.starts_with("/api/client/vision/") => Some(policy::DataKind::Camera),
        p if p.starts_with("/api/client/speech/") => Some(policy::DataKind::Voice),
        _ => None,
    };
    let ceiling = match kind {
        Some(k) => Some(policy::scope(state, k, None).await.ceiling().encode()),
        None => None,
    };
    call_remote_with(state, remote, method, path, body, ceiling).await
}

async fn call_remote_with(
    state: &ProxyState,
    remote: &RemotePeer,
    method: &str,
    path: &str,
    body: Option<&Value>,
    ceiling: Option<String>,
) -> Result<RemoteResponse, String> {
    let link = super::link::get().ok_or("the device link is not running on this peer")?;
    let mut env = new_envelope(method, path, body);
    env.device_id = Some(remote.device_id.clone());
    env.ceiling = ceiling;
    env.sign(&remote.secret);
    let text = link.call(&remote.link_peer_id, &remote.addrs, env).await?;
    // Remember fresh addresses (e.g. the desktop changed network) for next time.
    let learned = link
        .learned_addrs(&remote.link_peer_id.parse().map_err(|_| "bad peer id".to_string())?)
        .await;
    if !learned.is_empty() {
        let h = super::harness(state);
        let mut cfg = h.config.read().await.clone();
        if let Some(r) = cfg.remotes.iter_mut().find(|r| r.remote_id == remote.remote_id) {
            let suffix = format!("/p2p/{}", r.link_peer_id);
            let mut addrs: Vec<String> = learned.into_iter().map(|a| if a.ends_with(&suffix) { a } else { format!("{a}{suffix}") }).collect();
            for a in &r.addrs {
                if a.contains("/p2p-circuit") && !addrs.contains(a) {
                    addrs.push(a.clone());
                }
            }
            if addrs != r.addrs {
                r.addrs = addrs;
                let _ = h.save_config(cfg).await;
            }
        }
    }
    parse_control_response(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_roundtrip_and_tamper() {
        let secret = random_secret();
        let mut env = ControlEnvelope {
            v: 1,
            device_id: Some("dev".into()),
            ts: 100,
            nonce: "n".into(),
            method: "post".into(),
            path: "/api/client/agent/sessions".into(),
            body: "{\"a\":1}".into(),
            sig: None,
            ceiling: None,
        };
        env.sign(&secret);
        assert!(env.verify(&secret));
        assert!(!env.verify(&random_secret()));
        let mut tampered = env.clone();
        tampered.path = "/api/client/agent/sessions/x".into();
        assert!(!tampered.verify(&secret));
        let mut tampered = env.clone();
        tampered.body = "{\"a\":2}".into();
        assert!(!tampered.verify(&secret));
    }

    #[test]
    fn pairing_roundtrip() {
        let p = PairingPayload {
            v: 2,
            name: "Desk".into(),
            peer_id: "peer-1".into(),
            link_peer_id: "12D3KooW".into(),
            addrs: vec!["/ip4/1.2.3.4/tcp/4021".into()],
            device_id: "dev".into(),
            secret: random_secret(),
        };
        let code = encode_pairing(&p);
        assert!(code.starts_with(PAIRING_PREFIX));
        let back = decode_pairing(&format!("  {code}\n")).unwrap();
        assert_eq!(back.peer_id, "peer-1");
        assert_eq!(back.secret, p.secret);
        assert!(decode_pairing("mtrxai-pair:not-base64!!").is_err());
    }

    #[test]
    fn route_allow_list() {
        assert!(remote_route_allowed("GET", "/api/client/agent/sessions", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/sessions", true));
        assert!(remote_route_allowed("GET", "/api/client/agent/sessions/abc/events?after=3", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/sessions/abc/approvals/c1", true));
        assert!(remote_route_allowed("DELETE", "/api/client/agent/sessions/abc", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/sessions/abc/uploads", true));
        assert!(!remote_route_allowed("POST", "/api/client/agent/sessions/abc/uploads", false));
        assert!(remote_route_allowed("PUT", "/api/client/agent/sessions/abc/model", true));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/sessions/abc/model", false));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/sessions/abc/protection", true));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/config", true));
        assert!(remote_route_allowed("GET", "/api/client/agent/projects", true));
        assert!(!remote_route_allowed("GET", "/api/client/agent/projects", false));
        assert!(remote_route_allowed("PUT", "/api/client/agent/projects/p1", true));
        assert!(remote_route_allowed("DELETE", "/api/client/agent/projects/p1", true));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/projects/p1", false));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/projects/p1/sandbox", true));
        assert!(remote_route_allowed("PUT", "/api/client/agent/sessions/abc/project", true));
        assert!(remote_route_allowed("PUT", "/api/client/agent/schedules/x/project", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/schedules", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/schedules/x/run", true));
        assert!(remote_route_allowed("GET", "/api/client/agent/browse?path=/a", true));
        assert!(remote_route_allowed("POST", "/api/client/agent/keep-awake", true));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/keep-awake", true), "the mode is set on the computer");
        assert!(!remote_route_allowed("POST", "/api/client/agent/keep-awake", false));
        assert!(!remote_route_allowed("GET", "/api/client/agent/devices", true));
        assert!(!remote_route_allowed("PUT", "/api/client/agent/devices/d/approval-pin", true));
        let sneaky = r"http://peer/api/client/agent/schedules/%2e%2e\%2e%2e\settings";
        assert_eq!(reqwest::Url::parse(sneaky).unwrap().path(), "/api/client/settings");
        for hidden in [r"%2e%2e\%2e%2e\settings", "%2E%2E", r"a\b", ".\t./x", "x#y"] {
            assert!(!remote_route_allowed("PUT", &format!("/api/client/agent/schedules/{hidden}"), true), "{hidden}");
        }
        assert!(!remote_route_allowed("POST", "/api/client/agent/pairing", true));
        assert!(!remote_route_allowed("GET", "/api/client/settings", true));
        assert!(!remote_route_allowed("GET", "/api/client/agent/sessions/../../settings", true));
        assert!(!remote_route_allowed("GET", "/api/client/agent/sessions", false));
        assert!(remote_route_allowed("POST", "/api/client/speech/transcribe", false));
        assert!(!remote_route_allowed("GET", "/api/client/speech/transcribe", false));
        assert!(remote_route_allowed("POST", "/api/client/vision/analyze", true));
        assert!(remote_route_allowed("POST", "/api/client/vision/detect", true));
        assert!(remote_route_allowed("GET", "/api/client/vision/status", true));
        assert!(!remote_route_allowed("POST", "/api/client/vision/prepare", true));
        assert!(remote_route_allowed("POST", "/api/client/vision/detect", false));
        assert!(!remote_route_allowed("POST", "/api/client/vision/analyze", false), "own devices only");
        assert!(!remote_route_allowed("GET", "/api/client/vision/status", false));
        assert!(!remote_route_allowed("POST", "/api/client/vision/detect?x=1", false));
    }

    #[test]
    fn parses_control_response() {
        let r = parse_control_response("{\"status\":201,\"body\":{\"id\":\"x\"}}\n").unwrap();
        assert_eq!(r.status, 201);
        assert_eq!(r.body["id"], "x");
        assert!(parse_control_response("").is_err());
    }
}
