//! Container runtimes of this computer, and the inference cell the peer runs in one of them.

use super::{attach_server, detach_server, remove_server};
use crate::agent_harness::{harness, runtime};
use crate::client_config::{effective_ollama_tls_insecure, save_client_config, LlmServerEntry};
use crate::llm_proxy::ProxyState;
use crate::managed_cell::{self, ManagedCell};
use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};

type ApiError = (StatusCode, String);

fn internal(e: impl ToString) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn runtimes(state: &ProxyState) -> (Vec<runtime::RuntimeInfo>, Option<&'static str>) {
    let (engine, bin) = {
        let h = harness(state);
        let c = h.config.read().await;
        (c.container_engine, c.docker_bin.clone())
    };
    let list = runtime::installed(engine, &bin).await;
    let default = runtime::default_id(engine, &bin, &list);
    (list, default)
}

pub async fn get_containers(State(state): State<ProxyState>) -> Json<Value> {
    let (list, default) = runtimes(&state).await;
    let h = harness(&state);
    let cfg = h.config.read().await;
    Json(json!({
        "supported": runtime::containers_supported(),
        "runtimes": list,
        // The runtime used when nothing else is asked for.
        "default": default,
        // The setting behind it (`PUT /api/client/agent/config`).
        "container_engine": cfg.container_engine,
        "custom_path": runtime::explicit_cli(&cfg.docker_bin),
    }))
}

pub async fn get_cell(State(state): State<ProxyState>) -> Json<Value> {
    let cell = state.client_config.read().await.managed_cell.clone();
    let cell = match cell {
        Some(c) => {
            let status = managed_cell::state(&c).await;
            json!({
                "server_id": c.server_id, "container": c.container, "image": c.image, "gpu": c.gpu,
                "runtime": c.flavor, "state": status,
            })
        }
        None => Value::Null,
    };
    Json(json!({
        "supported": runtime::containers_supported(),
        "gpu_available": managed_cell::gpu_available(),
        "job": state.cell_job.get(),
        "cell": cell,
    }))
}

#[derive(Deserialize)]
pub struct RunCellBody {
    /// Id from `GET /api/client/containers`; the default runtime when absent.
    runtime: Option<String>,
    /// Use the NVIDIA GPU; when absent, if there is one.
    gpu: Option<bool>,
}

const BUSY: &str = "The inference cell is already being started.";

async fn check_tls(state: &ProxyState) -> Result<(), ApiError> {
    if effective_ollama_tls_insecure(&*state.client_config.read().await) {
        return Ok(());
    }
    Err((
        StatusCode::BAD_REQUEST,
        "The inference cell makes its own certificate: turn on “Accept self-signed TLS on LLM servers” in Settings first.".into(),
    ))
}

/// Download, start and attach a cell. Answers at once; `GET /api/client/llm/cell` has the progress.
pub async fn post_cell(
    State(state): State<ProxyState>,
    Json(body): Json<RunCellBody>,
) -> Result<StatusCode, ApiError> {
    check_tls(&state).await?;
    let (list, default) = runtimes(&state).await;
    let id = body.runtime.as_deref().filter(|r| !r.is_empty()).or(default).ok_or((
        StatusCode::BAD_REQUEST,
        match list.iter().find_map(|r| r.error.clone()) {
            Some(e) => e,
            None => "No container runtime found: install Docker or Podman.".to_string(),
        },
    ))?;
    let found = list
        .iter()
        .find(|r| r.id == id)
        .ok_or((StatusCode::BAD_REQUEST, format!("{id} is not installed on this computer")))?;
    let cli = found
        .cli
        .clone()
        .ok_or((StatusCode::BAD_REQUEST, found.error.clone().unwrap_or_default()))?;
    let gpu = body.gpu.unwrap_or(true) && managed_cell::gpu_available();

    if !state.cell_job.begin("Downloading the inference cell. The first time takes a few minutes.") {
        return Err((StatusCode::CONFLICT, BUSY.into()));
    }
    // Checked after `begin`, so that two requests cannot both pass.
    if state.client_config.read().await.managed_cell.is_some() {
        state.cell_job.finish(Ok(()));
        return Err((StatusCode::CONFLICT, "This peer already runs an inference cell. Remove it to run another one.".into()));
    }
    tokio::spawn(async move {
        let result = run_cell(&state, cli, gpu).await;
        if let Err(e) = &result {
            eprintln!("❌ Inference cell: {e}");
        }
        state.cell_job.finish(result);
    });
    Ok(StatusCode::ACCEPTED)
}

async fn run_cell(state: &ProxyState, cli: runtime::ContainerCli, gpu: bool) -> Result<(), String> {
    let image = managed_cell::image(gpu);
    managed_cell::pull(&cli, &image).await?;

    state.cell_job.step("Starting the inference cell");
    let urls: Vec<String> = state.client_config.read().await.llm_servers.iter().map(|s| s.url.clone()).collect();
    let port = managed_cell::free_port(&urls)?;
    let url = format!("https://127.0.0.1:{port}");
    let (admin, inference) = (managed_cell::random_token(), managed_cell::random_token());
    let mut cell = ManagedCell {
        server_id: String::new(),
        container: managed_cell::new_container_name(),
        image,
        gpu,
        flavor: cli.flavor,
        program: cli.program,
    };
    managed_cell::run(&cell, port, &admin, &inference).await?;

    let res = async {
        // Saved before the cell is ready: if the peer stops now, the container is not forgotten.
        cell.server_id = register(state, &cell, &url, &admin, &inference).await.map_err(|(_, e)| e)?;
        ready_and_attach(state, &cell, &url).await
    }
    .await;
    if res.is_err() {
        let _ = managed_cell::remove(&cell).await;
        if !cell.server_id.is_empty() {
            let _ = remove_server(state, &cell.server_id).await;
        }
    }
    res
}

async fn register(
    state: &ProxyState,
    cell: &ManagedCell,
    url: &str,
    admin: &str,
    inference: &str,
) -> Result<String, ApiError> {
    let mut cfg = state.client_config.write().await;
    let entry = LlmServerEntry {
        id: String::new(),
        kind: "inference-cell".into(),
        url: url.into(),
        label: Some("icell".into()),
        attached: false,
        order: 0,
        source: "managed".into(),
        api_type: None,
        models: Vec::new(),
        advertise_to_cluster: true,
    };
    let id = state.llm_registry.inner.find_or_add_entry(&mut cfg, entry).await;
    cfg.managed_cell = Some(ManagedCell { server_id: id.clone(), ..cell.clone() });
    save_client_config(&cfg).map_err(internal)?;
    let (peer, service) = (cfg.peer_id.as_deref(), cfg.service_id.as_deref());
    state.tx_store.put_server_admin_token(&id, admin, peer, service).await.map_err(internal)?;
    state.tx_store.put_server_api_key(&id, inference, peer, service).await.map_err(internal)?;
    Ok(id)
}

async fn ready_and_attach(state: &ProxyState, cell: &ManagedCell, url: &str) -> Result<(), String> {
    let client = state.ollama_http_client.read().await.clone();
    managed_cell::wait_ready(cell, &client, url).await?;
    state.cell_job.step("Attaching the inference cell");
    attach_server(state, &cell.server_id).await.map_err(|(_, e)| e)?;
    state.bump_cluster_state();
    Ok(())
}

async fn managed(state: &ProxyState) -> Result<(ManagedCell, String), ApiError> {
    let cfg = state.client_config.read().await;
    let cell = cfg.managed_cell.clone();
    let url = cell.as_ref().and_then(|c| cfg.llm_servers.iter().find(|s| s.id == c.server_id)).map(|s| s.url.clone());
    cell.zip(url).ok_or((StatusCode::NOT_FOUND, "This peer runs no inference cell.".into()))
}

pub async fn post_cell_start(State(state): State<ProxyState>) -> Result<StatusCode, ApiError> {
    check_tls(&state).await?;
    let (cell, url) = managed(&state).await?;
    if !state.cell_job.begin("Starting the inference cell") {
        return Err((StatusCode::CONFLICT, BUSY.into()));
    }
    tokio::spawn(async move {
        let result = async {
            managed_cell::start(&cell).await?;
            ready_and_attach(&state, &cell, &url).await
        }
        .await;
        state.cell_job.finish(result);
    });
    Ok(StatusCode::ACCEPTED)
}

pub async fn post_cell_stop(State(state): State<ProxyState>) -> Result<StatusCode, ApiError> {
    let (cell, _) = managed(&state).await?;
    if state.cell_job.get().running {
        return Err((StatusCode::CONFLICT, BUSY.into()));
    }
    managed_cell::stop(&cell).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    detach_server(&state, &cell.server_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Before server `id` is removed: delete its container, when this peer runs it.
pub async fn remove_container_of(state: &ProxyState, id: &str) -> Result<(), ApiError> {
    let Ok((cell, _)) = managed(state).await else { return Ok(()) };
    if cell.server_id != id {
        return Ok(());
    }
    if state.cell_job.get().running {
        return Err((StatusCode::CONFLICT, BUSY.into()));
    }
    managed_cell::remove(&cell).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))
}
