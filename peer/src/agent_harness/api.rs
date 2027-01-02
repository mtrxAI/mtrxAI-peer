//! HTTP routes for the agent harness, pairing/remote control, speech and camera vision
//! (`/api/client/agent/*`, `/api/client/speech/*`, `/api/client/vision/*`; `/api/peer/*` aliases
//! work through the existing middleware).

use super::policy::{self, Caller};
use super::approval::{pin_state, Answer};
use super::projects::{Member, Project};
use super::remote::{self, REMOTE_DEVICE_HEADER};
use super::settings::{self, redacted_config, ConfigUpdate};
use super::speech::{self, SynthesizeRequest, TranscribeRequest};
use super::vision;
use mtrxai_protocol::vision::{AnalyzeRequest, DetectRequest, OcrRequest};
use super::{harness, CreateSessionRequest};
use crate::llm_proxy::ProxyState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn err(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"error": msg.into()})))
}

fn bad(msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    err(StatusCode::BAD_REQUEST, msg)
}

fn remote_device(headers: &HeaderMap) -> Option<String> {
    headers
        .get(REMOTE_DEVICE_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Endpoints that manage secrets or host configuration are never served to remote callers.
fn local_only(headers: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
    if remote_device(headers).is_some() {
        Err(err(StatusCode::FORBIDDEN, "only available from this peer's own UI"))
    } else {
        Ok(())
    }
}

pub fn router(state: ProxyState) -> Router {
    Router::new()
        .route("/api/client/agent/info", get(get_info))
        .route("/api/client/agent/config", get(get_config).put(put_config))
        .route("/api/client/agent/inference", get(get_inference))
        .route("/api/client/agent/browse", get(get_browse))
        .route("/api/client/agent/sessions", get(list_sessions).post(create_session))
        .route("/api/client/agent/sessions/:id", get(get_session).delete(delete_session))
        .route("/api/client/agent/sessions/:id/events", get(get_events))
        .route("/api/client/agent/sessions/:id/messages", post(post_message))
        .route("/api/client/agent/sessions/:id/uploads", post(post_upload))
        .route("/api/client/agent/sessions/:id/cancel", post(post_cancel))
        .route("/api/client/agent/sessions/:id/stop", post(post_stop))
        .route("/api/client/agent/sessions/:id/protection", put(put_protection))
        .route("/api/client/agent/sessions/:id/model", put(put_model))
        .route("/api/client/agent/sessions/:id/ports", put(put_ports))
        .route("/api/client/agent/sessions/:id/project", put(put_session_project))
        .route("/api/client/agent/schedules/:id/project", put(put_schedule_project))
        .route("/api/client/agent/projects", get(list_projects))
        .route("/api/client/agent/projects/:id", put(put_project).delete(delete_project))
        .route("/api/client/agent/projects/:id/sandbox", put(put_project_sandbox))
        .route(
            "/api/client/agent/sessions/:id/approvals/:call_id",
            post(post_approval),
        )
        .route("/api/client/agent/schedules", get(list_schedules).post(create_schedule))
        .route(
            "/api/client/agent/schedules/:id",
            put(update_schedule).delete(delete_schedule),
        )
        .route("/api/client/agent/schedules/:id/run", post(run_schedule))
        .route("/api/client/agent/skills", get(get_skills))
        .route("/api/client/agent/mcp/test", post(post_mcp_test))
        .route("/api/client/agent/keep-awake", get(get_keep_awake).post(post_keep_awake))
        .route("/api/client/agent/pairing", post(post_pairing))
        .route("/api/client/agent/devices", get(get_devices))
        .route("/api/client/agent/devices/:id", delete(delete_device))
        .route("/api/client/agent/devices/:id/approval-pin", put(put_approval_pin))
        .route("/api/client/agent/remotes", get(get_remotes).post(post_remote))
        .route("/api/client/agent/remotes/:id", delete(delete_remote))
        .route("/api/client/agent/remotes/:id/call", post(post_remote_call))
        .route("/assets/agents.js", get(agents_js))
        .route("/assets/qrcode.js", get(qrcode_js))
        .route("/api/client/speech/status", get(get_speech_status))
        .route("/api/client/speech/transcribe", post(post_transcribe))
        .route("/api/client/speech/synthesize", post(post_synthesize))
        .route("/api/client/vision/status", get(get_vision_status))
        .route("/api/client/vision/prepare", post(post_vision_prepare))
        .route("/api/client/vision/detect", post(post_vision_detect))
        .route("/api/client/vision/ocr", post(post_vision_ocr))
        .route("/api/client/vision/analyze", post(post_vision_analyze))
        .route("/api/client/vision/models", post(post_vision_import))
        .route("/api/client/vision/models/:id", delete(delete_vision_model))
        .route("/assets/camera.js", get(camera_js))
        // Camera frames are sent as base64 JSON (up to ~2 MB).
        .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024))
        // Model uploads stream the raw body to disk (own size cap), so no body limit layer.
        .route("/api/client/vision/uploads", put(put_vision_upload))
        .with_state(state)
}

// ------------------------------------------------------------------ UI assets

async fn agents_js() -> impl axum::response::IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../../ui/v2/agents.js"),
    )
}

async fn camera_js() -> impl axum::response::IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../../ui/v2/camera.js"),
    )
}

/// Vendored qrcode-generator 1.4.4 (MIT, Kazuhiko Arase) for pairing QR codes.
async fn qrcode_js() -> impl axum::response::IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../../ui/assets/qrcode.js"),
    )
}

// ------------------------------------------------------------------ info / config

async fn get_info(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    let h = harness(&state);
    let cfg = h.config.read().await.clone();
    let engine = h.detect_container_engine().await;
    let device = remote_device(&headers);
    let remote = device.is_some();
    let approvals = device
        .as_deref()
        .and_then(|id| cfg.paired_devices.iter().find(|d| d.device_id == id))
        .map(pin_state);
    let protection = super::host_protection(&cfg);
    let host_shell = match &protection {
        Some(Err(e)) => Err(e.clone()),
        _ => super::runtime::check_host_shell(cfg.host_shell.as_deref(), protection.is_some()),
    };
    let host_allowed = super::AgentHarness::host_allowed(&cfg, remote);
    let workspace = super::device_workspace().map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let peer_id = state.client_config.read().await.peer_id.clone();
    let has_remote_speech = cfg.speech.use_paired_remotes && !cfg.remotes.is_empty()
        || !cfg.speech.remote_peers.is_empty();
    let own_stt = speech::own_stt(&state, &cfg.speech.stt).await;
    Ok(Json(json!({
        "enabled": cfg.enabled,
        "peer_id": peer_id,
        "remote_caller": remote,
        // Peers that cannot take files for an agent do not send this.
        "max_upload_bytes": super::uploads::MAX_FILE_BYTES,
        // Sessions can change model after they started; missing on older peers.
        "switch_model": true,
        // Whether sessions can open ports. Peers that do not know them do not send this.
        "ports": workspace.is_none(),
        // The sessions of a project share one container. Peers that make one per session do not send this.
        "project_sandbox": workspace.is_none(),
        // The peer keeps the projects. For older peers the user interface keeps them itself.
        "projects": true,
        // Projects choose their MCP servers. Peers whose projects cannot do not send this.
        "project_mcp": true,
        // Whether the calling device may approve changes to the peer: on (with its PIN), off, locked.
        "device_approvals": approvals,
        // `docker` is kept for older clients; it describes whichever engine was found.
        "docker": match &engine {
            Ok(d) => json!({"available": true, "version": d.version, "engine": d.cli.flavor, "path": d.cli.program}),
            Err(e) => json!({"available": false, "error": e}),
        },
        "execution": {
            "default": super::AgentHarness::default_execution(&cfg, remote, engine.is_ok()),
            // False on phones: the UI hides every container option.
            "container_supported": workspace.is_none(),
            // The only folder agents may use there.
            "workspace_root": workspace,
            "host_allowed": host_allowed,
            "host_available": host_allowed && host_shell.is_ok(),
            "host_error": host_shell.as_ref().err(),
            // How sessions on the computer are confined; null when they are not (switched off, phones).
            "host_protection": protection.as_ref().and_then(|p| p.as_ref().ok()),
            "host_protection_error": protection.as_ref().and_then(|p| p.as_ref().err()),
            "remote_host_allowed": cfg.allow_host_for_remote,
        },
        "default_image": cfg.default_image,
        "default_network": cfg.default_network,
        "default_approval": cfg.default_approval,
        "default_model": cfg.default_model,
        "allowed_mount_roots": match &workspace {
            Some(w) => vec![w.to_string_lossy().to_string()],
            None => cfg.allowed_mount_roots.clone(),
        },
        "approval_modes": ["auto", "ask_writes", "read_only"],
        "mcp_servers": cfg.mcp_servers.iter().filter(|m| m.enabled).map(|m| m.name.clone()).collect::<Vec<_>>(),
        "multi_model_profiles": cfg.multi_model_profiles,
        "link_peer_id": super::link::get().map(|l| l.peer_id.to_string()),
        "link_error": super::link::get().and_then(|l| l.stopped_reason()),
        "speech": {
            "stt_local": own_stt.is_some(),
            "tts_local": cfg.speech.tts.is_configured(),
            "remote_fallback": has_remote_speech,
        }
    })))
}

async fn get_config(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    local_only(&headers)?;
    let h = harness(&state);
    let cfg = h.config.read().await.clone();
    Ok(Json(redacted_config(&cfg)))
}

/// Networks and engines behind the "Where it runs" settings.
async fn get_inference(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    local_only(&headers)?;
    Ok(Json(policy::overview(&state).await))
}

/// Try an MCP server before saving it.
async fn post_mcp_test(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(server): Json<super::mcp::McpServerConfig>,
) -> ApiResult {
    local_only(&headers)?;
    let tools = harness(&state).test_mcp(server).await.map_err(bad)?;
    let tools: Vec<_> = tools.iter().map(|t| json!({"name": t.name, "description": t.description})).collect();
    Ok(Json(json!({"tools": tools})))
}

async fn put_config(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(u): Json<ConfigUpdate>,
) -> ApiResult {
    local_only(&headers)?;
    let h = harness(&state);
    let mut cfg = h.config.read().await.clone();
    let mcp_before = cfg.mcp_servers.clone();
    settings::apply(&mut cfg, u).map_err(bad)?;
    // Networks left behind, or that turned public, must be ticked again on purpose.
    policy::prune_networks(&mut cfg.inference, &*state.client_config.read().await);
    h.save_config(cfg.clone())
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if cfg.mcp_servers != mcp_before {
        h.reconnect_mcp().await;
    }
    h.update_keep_awake().await;
    if let Some(link) = super::link::get() {
        link.refresh_relays();
    }
    // What this peer offers may have changed: announce it again.
    state.bump_cluster_state();
    Ok(Json(redacted_config(&cfg)))
}

#[derive(Deserialize)]
struct BrowseQuery {
    #[serde(default)]
    path: Option<String>,
}

/// Directory picker limited to allowed mount roots (used by the phone to choose folders).
async fn get_browse(State(state): State<ProxyState>, Query(q): Query<BrowseQuery>) -> ApiResult {
    let h = harness(&state);
    let roots = match super::device_workspace().map_err(bad)? {
        Some(w) => vec![w.to_string_lossy().to_string()],
        None => h.config.read().await.allowed_mount_roots.clone(),
    };
    let Some(path) = q.path.filter(|p| !p.trim().is_empty()) else {
        return Ok(Json(json!({"path": null, "roots": roots, "dirs": roots})));
    };
    let canon = std::fs::canonicalize(super::mounts::native_path(&path)).map_err(|e| bad(format!("{path}: {e}")))?;
    let inside = roots
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .any(|r| canon.starts_with(&r));
    if !inside {
        return Err(err(StatusCode::FORBIDDEN, "path is outside the allowed mount roots"));
    }
    let mut dirs = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&canon) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                dirs.push(e.path().to_string_lossy().to_string());
            }
        }
    }
    dirs.sort();
    dirs.truncate(500);
    Ok(Json(json!({"path": canon.to_string_lossy(), "roots": roots, "dirs": dirs})))
}

// ------------------------------------------------------------------ sessions

async fn list_sessions(State(state): State<ProxyState>) -> ApiResult {
    let h = harness(&state);
    Ok(Json(json!({"sessions": h.list_sessions().await})))
}

async fn create_session(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<CreateSessionRequest>,
) -> ApiResult {
    let h = harness(&state);
    let meta = h
        .create_session(req, remote_device(&headers))
        .await
        .map_err(bad)?;
    Ok(Json(json!({"session": meta})))
}

async fn get_session(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    let h = harness(&state);
    let s = h.get(&id).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "session not found"))?;
    let d = s.data.lock().await;
    let pending: Vec<String> = s.approvals.lock().await.keys().cloned().collect();
    Ok(Json(json!({
        "session": d.meta,
        "last_seq": d.last_seq(),
        "pending_approvals": pending,
        "plans": d.plans,
    })))
}

#[derive(Deserialize)]
struct Protection {
    protected: bool,
}

/// Switch the protection of this computer for one session. Applies from its next command batch.
async fn put_protection(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(p): Json<Protection>,
) -> ApiResult {
    local_only(&headers)?;
    let meta = harness(&state).set_protection(&id, p.protected).await.map_err(bad)?;
    Ok(Json(json!({"session": meta})))
}

/// Another model for a session that already started. Paired devices may choose it, as they do for
/// the sessions they create.
async fn put_model(
    State(state): State<ProxyState>,
    Path(id): Path<String>,
    Json(req): Json<super::SetModelRequest>,
) -> ApiResult {
    let meta = harness(&state).set_model(&id, req).await.map_err(bad)?;
    Ok(Json(json!({"session": meta})))
}

#[derive(Deserialize)]
struct Ports {
    ports: Vec<super::ports::PortSpec>,
}

/// Choose which ports of this computer lead to a session.
async fn put_ports(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(p): Json<Ports>,
) -> ApiResult {
    local_only(&headers)?;
    let meta = harness(&state).set_ports(&id, p.ports).await.map_err(bad)?;
    Ok(Json(json!({"session": meta})))
}

/// Change the folders, image, network and ports of a project's container. `session` is null when the
/// project has no container yet.
async fn put_project_sandbox(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<super::project_sandbox::ProjectSandboxRequest>,
) -> ApiResult {
    local_only(&headers)?;
    let meta = harness(&state).set_project_sandbox(&id, req).await.map_err(bad)?;
    Ok(Json(json!({"session": meta})))
}

async fn list_projects(State(state): State<ProxyState>) -> ApiResult {
    Ok(Json(json!(harness(&state).list_projects().await)))
}

async fn put_project(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<Project>,
) -> ApiResult {
    let all = harness(&state).save_project(&id, req, remote_device(&headers).is_some()).await.map_err(bad)?;
    Ok(Json(json!(all)))
}

async fn delete_project(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    Ok(Json(json!(harness(&state).delete_project(&id).await.map_err(bad)?)))
}

#[derive(Deserialize)]
struct MoveToProject {
    /// Null for no project.
    project: Option<String>,
}

async fn put_session_project(State(state): State<ProxyState>, Path(id): Path<String>, Json(req): Json<MoveToProject>) -> ApiResult {
    let all = harness(&state).move_to_project(Member::Session, &id, req.project.as_deref()).await.map_err(bad)?;
    Ok(Json(json!(all)))
}

async fn put_schedule_project(State(state): State<ProxyState>, Path(id): Path<String>, Json(req): Json<MoveToProject>) -> ApiResult {
    let all = harness(&state).move_to_project(Member::Schedule, &id, req.project.as_deref()).await.map_err(bad)?;
    Ok(Json(json!(all)))
}

async fn delete_session(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    let h = harness(&state);
    h.delete(&id).await.map_err(|e| err(StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    after: u64,
    #[serde(default)]
    wait: u64,
}

async fn get_events(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<EventsQuery>,
) -> ApiResult {
    let h = harness(&state);
    let s = h.get(&id).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "session not found"))?;
    // Remote calls share one P2P stream per device; keep long-polls short there.
    let max_wait = if remote_device(&headers).is_some() { 3 } else { 25 };
    let (events, last_seq) = s
        .events_after(q.after, Duration::from_secs(q.wait.min(max_wait)))
        .await;
    let meta = s.meta().await;
    Ok(Json(json!({
        "events": events,
        "last_seq": last_seq,
        "status": meta.status,
        "approval_mode": meta.approval_mode,
    })))
}

#[derive(Deserialize)]
struct MessageBody {
    text: String,
    #[serde(default)]
    via_voice: bool,
    /// Files sent to `/uploads` before.
    #[serde(default)]
    attachments: Vec<super::uploads::Attachment>,
}

/// One chunk of a file for the agent (see [`super::uploads`]).
async fn post_upload(
    State(state): State<ProxyState>,
    Path(id): Path<String>,
    Json(chunk): Json<super::uploads::Chunk>,
) -> ApiResult {
    let session = harness(&state).get(&id).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "session not found"))?;
    let dir = super::uploads::session_dir(&session.id);
    let saved = tokio::task::spawn_blocking(move || super::uploads::receive(&dir, &chunk))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(saved.map_err(bad)?))
}

async fn post_message(
    State(state): State<ProxyState>,
    Path(id): Path<String>,
    Json(b): Json<MessageBody>,
) -> ApiResult {
    let h = harness(&state);
    h.send_message(&id, b.text, b.via_voice, b.attachments).await.map_err(bad)?;
    Ok(Json(json!({"ok": true})))
}

async fn post_cancel(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    harness(&state).cancel(&id).await.map_err(bad)?;
    Ok(Json(json!({"ok": true})))
}

async fn post_stop(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    let h = harness(&state);
    let _ = h.cancel(&id).await;
    h.stop_container(&id).await.map_err(bad)?;
    Ok(Json(json!({"ok": true})))
}

async fn post_approval(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path((id, call_id)): Path<(String, String)>,
    Json(answer): Json<Answer>,
) -> ApiResult {
    let device = remote::verified_device(&headers).map_err(|e| err(StatusCode::UNAUTHORIZED, e))?;
    harness(&state).resolve_approval(&id, &call_id, answer, device.as_deref()).await.map_err(bad)?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ schedules & skills

async fn list_schedules(State(state): State<ProxyState>) -> ApiResult {
    let h = harness(&state);
    Ok(Json(json!({"schedules": super::schedule::list(&h).await})))
}

async fn create_schedule(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<super::schedule::ScheduleRequest>,
) -> ApiResult {
    let h = harness(&state);
    let t = super::schedule::create(&h, req, remote_device(&headers)).await.map_err(bad)?;
    Ok(Json(json!({"schedule": t})))
}

async fn update_schedule(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<super::schedule::ScheduleRequest>,
) -> ApiResult {
    let h = harness(&state);
    let t = super::schedule::update(&h, &id, req, remote_device(&headers)).await.map_err(bad)?;
    Ok(Json(json!({"schedule": t})))
}

async fn delete_schedule(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    let h = harness(&state);
    super::schedule::delete(&h, &id).await.map_err(|e| err(StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!({"ok": true})))
}

async fn run_schedule(State(state): State<ProxyState>, Path(id): Path<String>) -> ApiResult {
    let h = harness(&state);
    let sid = super::schedule::run_now(&h, &id).await.map_err(bad)?;
    Ok(Json(json!({"session_id": sid})))
}

/// Peer-wide skills (project skills are discovered per session inside the sandbox).
async fn get_skills(State(state): State<ProxyState>) -> ApiResult {
    let h = harness(&state);
    let dir = h.config.read().await.effective_skills_dir();
    let skills = super::context::peer_skills(&dir);
    Ok(Json(json!({"dir": dir.to_string_lossy(), "skills": skills})))
}

// ------------------------------------------------------------------ pairing (desktop side)

#[derive(Deserialize, Default)]
struct PairingBody {
    #[serde(default)]
    name: Option<String>,
}

async fn post_pairing(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    body: Option<Json<PairingBody>>,
) -> ApiResult {
    local_only(&headers)?;
    let name = body.and_then(|b| b.0.name);
    let (code, device) = remote::create_pairing(&state, name).await.map_err(bad)?;
    Ok(Json(json!({
        "code": code,
        "device_id": device.device_id,
        "name": device.name,
        "expires_in_secs": 1800,
    })))
}

/// Whether this computer is kept from suspending, and why.
async fn get_keep_awake(State(state): State<ProxyState>) -> ApiResult {
    Ok(Json(json!(harness(&state).update_keep_awake().await)))
}

#[derive(Deserialize)]
struct HoldBody {
    /// Stay awake for this long; 0 lets the computer sleep when nothing needs it.
    minutes: u64,
}

async fn post_keep_awake(State(state): State<ProxyState>, Json(b): Json<HoldBody>) -> ApiResult {
    Ok(Json(json!(harness(&state).hold_awake(b.minutes).await.map_err(bad)?)))
}

async fn get_devices(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    local_only(&headers)?;
    let cfg = harness(&state).config.read().await.clone();
    let mut v = redacted_config(&cfg);
    for (d, device) in cfg.paired_devices.iter().enumerate() {
        v["paired_devices"][d]["approvals"] = json!(pin_state(device));
    }
    Ok(Json(json!({
        "devices": v["paired_devices"],
        // Whether they reach this computer from another network.
        "relay": super::link::get().map(|l| l.relay_status()),
    })))
}

#[derive(Deserialize)]
struct PinBody {
    /// `null` takes the permission away.
    pin: Option<String>,
}

/// Let a paired device approve every change with a PIN, or stop it.
async fn put_approval_pin(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<PinBody>,
) -> ApiResult {
    local_only(&headers)?;
    harness(&state).set_approval_pin(&id, b.pin).await.map_err(bad)?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_device(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult {
    local_only(&headers)?;
    let h = harness(&state);
    let mut cfg = h.config.read().await.clone();
    let before = cfg.paired_devices.len();
    cfg.paired_devices.retain(|d| d.device_id != id);
    if cfg.paired_devices.len() == before {
        return Err(err(StatusCode::NOT_FOUND, "device not found"));
    }
    h.save_config(cfg).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ remotes (phone side)

async fn get_remotes(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    local_only(&headers)?;
    let cfg = harness(&state).config.read().await.clone();
    let v = redacted_config(&cfg);
    Ok(Json(json!({"remotes": v["remotes"]})))
}

#[derive(Deserialize)]
struct AddRemoteBody {
    code: String,
    #[serde(default)]
    name: Option<String>,
}

async fn post_remote(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(b): Json<AddRemoteBody>,
) -> ApiResult {
    local_only(&headers)?;
    let (r, warning) = remote::add_remote(&state, &b.code, b.name).await.map_err(bad)?;
    Ok(Json(json!({
        "remote": {"remote_id": r.remote_id, "name": r.name, "peer_id": r.peer_id, "link_peer_id": r.link_peer_id},
        "warning": warning,
    })))
}

async fn delete_remote(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult {
    local_only(&headers)?;
    let h = harness(&state);
    let mut cfg = h.config.read().await.clone();
    let before = cfg.remotes.len();
    cfg.remotes.retain(|r| r.remote_id != id);
    if cfg.remotes.len() == before {
        return Err(err(StatusCode::NOT_FOUND, "remote not found"));
    }
    h.save_config(cfg).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct RemoteCallBody {
    method: String,
    path: String,
    #[serde(default)]
    body: Option<Value>,
}

/// Proxy an allow-listed agent API call to a paired remote peer over P2P.
async fn post_remote_call(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<RemoteCallBody>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    local_only(&headers)?;
    if !remote::remote_route_allowed(&b.method, &b.path, true) {
        return Err(err(StatusCode::FORBIDDEN, "this call is not allowed remotely"));
    }
    let h = harness(&state);
    let remote = {
        let cfg = h.config.read().await;
        cfg.remotes
            .iter()
            .find(|r| r.remote_id == id)
            .cloned()
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "remote not found"))?
    };
    let res = remote::call_remote(&state, &remote, &b.method, &b.path, b.body.as_ref())
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    let status = StatusCode::from_u16(res.status).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok((status, Json(res.body)))
}

// ------------------------------------------------------------------ speech

async fn get_speech_status(State(state): State<ProxyState>) -> ApiResult {
    let cfg = harness(&state).config.read().await.clone();
    let own_stt = speech::own_stt(&state, &cfg.speech.stt).await;
    Ok(Json(json!({
        "stt_local": own_stt.is_some(),
        "stt": own_stt.as_ref().map(|s| s.view()),
        // Voice could use the attached cell, if it had a model for speech.
        "cell_lacks_speech_model": own_stt.is_none() && speech::has_cell(&state).await,
        "tts_local": cfg.speech.tts.is_configured(),
        "paired_remotes": cfg.remotes.len(),
        "remote_peers": cfg.speech.remote_peers.len(),
        "use_paired_remotes": cfg.speech.use_paired_remotes,
        "share_with_swarm": cfg.speech.share_with_swarm,
        "language": cfg.speech.language,
    })))
}

async fn post_transcribe(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<TranscribeRequest>,
) -> ApiResult {
    let r = speech::transcribe(&state, req, Caller::from_headers(&headers))
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

async fn post_synthesize(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<SynthesizeRequest>,
) -> ApiResult {
    let r = speech::synthesize(&state, req, Caller::from_headers(&headers))
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

// ------------------------------------------------------------------ vision

/// Bad input (size, encoding) is the caller's fault; anything else is an upstream failure.
fn vision_err(e: String) -> (StatusCode, Json<Value>) {
    let status = if e.starts_with("image ") || e.starts_with("unsupported image") {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::BAD_GATEWAY
    };
    err(status, e)
}

async fn get_vision_status(State(state): State<ProxyState>) -> ApiResult {
    Ok(Json(vision::status(&state).await))
}

async fn post_vision_prepare(State(state): State<ProxyState>, headers: HeaderMap) -> ApiResult {
    local_only(&headers)?;
    let v = vision::prepare(&state).await.map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(v))
}

/// Raw model file upload (the browser sends the file as the request body). Returns an id for
/// `POST /api/client/vision/models`.
async fn put_vision_upload(State(state): State<ProxyState>, headers: HeaderMap, body: axum::body::Body) -> ApiResult {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    local_only(&headers)?;
    let cfg = super::harness(&state).config.read().await.vision.clone();
    let dir = vision::catalog::vision_dir(&cfg);
    let (id, path) = vision::custom::new_upload(&dir).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut file = tokio::fs::File::create(&path)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut stream = body.into_data_stream();
    let mut bytes = 0u64;
    let result: Result<(), (StatusCode, Json<Value>)> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| bad(format!("upload interrupted: {e}")))?;
            bytes += chunk.len() as u64;
            if bytes > vision::custom::MAX_MODEL_BYTES {
                return Err(err(StatusCode::PAYLOAD_TOO_LARGE, "the file is larger than 2 GB"));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        file.flush()
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    }
    .await;
    drop(file);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(e);
    }
    if bytes == 0 {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(bad("the file is empty"));
    }
    Ok(Json(json!({"upload_id": id, "bytes": bytes})))
}

async fn post_vision_import(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<vision::custom::ImportRequest>,
) -> ApiResult {
    local_only(&headers)?;
    let v = vision::import(&state, req).await.map_err(bad)?;
    Ok(Json(v))
}

async fn delete_vision_model(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> ApiResult {
    local_only(&headers)?;
    let v = vision::delete_model(&state, &id).await.map_err(bad)?;
    Ok(Json(v))
}

async fn post_vision_detect(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<DetectRequest>,
) -> ApiResult {
    let r = vision::detect(&state, req, Caller::from_headers(&headers))
        .await
        .map_err(vision_err)?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

async fn post_vision_ocr(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<OcrRequest>,
) -> ApiResult {
    let r = vision::ocr(&state, req, Caller::from_headers(&headers))
        .await
        .map_err(vision_err)?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

async fn post_vision_analyze(
    State(state): State<ProxyState>,
    headers: HeaderMap,
    Json(req): Json<AnalyzeRequest>,
) -> ApiResult {
    let r = vision::analyze(&state, req, Caller::from_headers(&headers))
        .await
        .map_err(vision_err)?;
    Ok(Json(serde_json::to_value(r).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::super::config::AgentHarnessConfig;
    use super::*;

    #[test]
    fn redaction_hides_secrets() {
        let mut cfg = AgentHarnessConfig::default();
        cfg.paired_devices.push(super::super::config::PairedDevice {
            device_id: "d".into(),
            name: "n".into(),
            secret: "topsecret".into(),
            created_at: 0,
            last_seen_at: None,
            claimed: true,
            link_peer_id: None,
            approval_pin: Some(super::super::approval::ApprovalPin::new("482913").unwrap()),
        });
        cfg.speech.stt.api_key = Some("k".into());
        cfg.vision.endpoint.api_key = Some("visionsecret".into());
        let v = redacted_config(&cfg).to_string();
        assert!(!v.contains("topsecret"));
        assert!(!v.contains("visionsecret"));
        assert!(!v.contains("approval_pin"));
        assert!(v.contains("********"));
    }
}
