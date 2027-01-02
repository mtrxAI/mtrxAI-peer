//! Settings of each model on a llama.cpp based server: context size, layers on the GPU, MoE
//! cache and so on. An icell shows and changes them (`/mtrxai/v1/models/config`, which ends up in
//! llama-server's `--models-preset` file); a plain llama.cpp server only tells them.

use crate::client_config::is_inference_cell_kind;
use crate::inference_cell_run::resolve_inference_cell_server;
use crate::llm_proxy::ProxyState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use reqwest::{Client, Method};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;

type ApiError = (StatusCode, String);

const CELL_PATH: &str = "/mtrxai/v1/models/config";
/// Changing how many models may be loaded restarts the engine.
const TIMEOUT: Duration = Duration::from_secs(150);
pub(crate) const OLD_CELL: &str =
    "This icell is too old for model settings. Remove it and run it again to get the newest one; its models stay.";

fn gateway(e: impl std::fmt::Display) -> ApiError {
    (StatusCode::BAD_GATEWAY, e.to_string())
}

/// One call to the cell. `Err` has the cell's own words when it refused.
pub(crate) async fn call_cell(
    client: &Client,
    base_url: &str,
    admin_token: Option<&str>,
    change: Option<&Value>,
) -> Result<Value, ApiError> {
    let method = if change.is_some() { Method::PUT } else { Method::GET };
    let mut req = client.request(method, format!("{base_url}{CELL_PATH}")).timeout(TIMEOUT);
    if let Some(token) = admin_token.filter(|t| !t.is_empty()) {
        req = req.bearer_auth(token);
    }
    if let Some(change) = change {
        req = req.json(change);
    }
    let resp = req.send().await.map_err(gateway)?;
    let status = resp.status();
    let text = resp.text().await.map_err(gateway)?;
    let body: Value = serde_json::from_str(&text).unwrap_or_default();
    if status.is_success() {
        return Ok(body);
    }
    Err(match status.as_u16() {
        401 => (
            StatusCode::BAD_REQUEST,
            "The icell needs its admin token: set it in LLM servers, under API key and admin token.".into(),
        ),
        404 => (StatusCode::NOT_IMPLEMENTED, OLD_CELL.into()),
        code => (
            if code == 400 { StatusCode::BAD_REQUEST } else { StatusCode::BAD_GATEWAY },
            body["error"].as_str().map(str::to_string).unwrap_or(format!("the icell answered {status}")),
        ),
    })
}

async fn server_kind(state: &ProxyState, id: &str) -> Result<String, ApiError> {
    let cfg = state.client_config.read().await;
    cfg.llm_servers
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.kind.clone())
        .ok_or((StatusCode::NOT_FOUND, "server not found".into()))
}

pub async fn get_settings(
    State(state): State<ProxyState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let kind = server_kind(&state, &id).await?;
    if is_inference_cell_kind(&kind) {
        return cell(&state, &id, None).await.map(Json);
    }
    if !matches!(kind.to_ascii_lowercase().as_str(), "llamacpp" | "llama.cpp" | "llama-cpp") {
        return Err((StatusCode::NOT_IMPLEMENTED, "This kind of server does not show its model settings.".into()));
    }
    llamacpp(&state, &id).await.map(Json)
}

pub async fn put_settings(
    State(state): State<ProxyState>,
    Path(id): Path<String>,
    Json(change): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    if !is_inference_cell_kind(&server_kind(&state, &id).await?) {
        return Err((StatusCode::BAD_REQUEST, "Only the settings of an icell can be changed from here.".into()));
    }
    let out = cell(&state, &id, Some(&change)).await?;
    // A model whose settings changed was unloaded.
    super::refresh_local_models(&state).await;
    Ok(Json(out))
}

async fn cell(state: &ProxyState, id: &str, change: Option<&Value>) -> Result<Value, ApiError> {
    let (base_url, token) = resolve_inference_cell_server(&Arc::new(state.clone()), id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let client = state.ollama_http_client.read().await.clone();
    let mut out = call_cell(&client, &base_url, token.as_deref(), change).await?;
    out["editable"] = json!(true);
    Ok(out)
}

/// A llama.cpp server with several models lists what each one starts with.
async fn llamacpp(state: &ProxyState, id: &str) -> Result<Value, ApiError> {
    let (url, key) = {
        let cfg = state.client_config.read().await;
        let url = cfg.llm_servers.iter().find(|s| s.id == id).map(|s| s.url.clone()).unwrap_or_default();
        let key = state
            .tx_store
            .get_server_api_key(id, cfg.peer_id.as_deref(), cfg.service_id.as_deref())
            .await
            .map_err(gateway)?;
        (url, key)
    };
    let base = url.trim_end_matches('/').trim_end_matches("/v1");
    let client = state.ollama_http_client.read().await.clone();
    let mut req = client.get(format!("{base}/models")).timeout(Duration::from_secs(20));
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(gateway)?;
    let body: Value = resp.error_for_status().map_err(gateway)?.json().await.map_err(gateway)?;
    let models: Vec<Value> = body["data"].as_array().into_iter().flatten().filter_map(describe).collect();
    Ok(json!({ "editable": false, "models": models }))
}

fn describe(entry: &Value) -> Option<Value> {
    let status = &entry["status"];
    let mut out = json!({
        "model": entry["id"].as_str()?,
        // A server started with one model has no status: that model is always loaded.
        "status": status["value"].as_str().unwrap_or("loaded"),
        "settings": preset(status["preset"].as_str().unwrap_or("")),
    });
    if let Some(n) = entry["context_length"].as_u64().or(entry["meta"]["n_ctx"].as_u64()) {
        out["context"] = json!(n);
    }
    Some(out)
}

/// The `key = value` lines that llama.cpp writes for a model, without secrets.
fn preset(ini: &str) -> Map<String, Value> {
    ini.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, _)| !k.contains("key") && !k.contains("token") && *k != "log-colors")
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llamacpp_models_show_their_preset_without_secrets() {
        let m = describe(&json!({
            "id": "qwen", "context_length": 8192,
            "status": { "value": "unloaded", "preset": "[qwen]\nctx-size = 8192\napi-key = s\nhf-token = t\noverride-tensor = a=CPU\n\n" },
        }))
        .unwrap();
        assert_eq!(
            m,
            json!({ "model": "qwen", "status": "unloaded", "context": 8192,
                "settings": { "ctx-size": "8192", "override-tensor": "a=CPU" } })
        );
        assert_eq!(describe(&json!({ "id": "one", "meta": { "n_ctx": 4096 } })).unwrap()["context"], 4096);
    }
}
