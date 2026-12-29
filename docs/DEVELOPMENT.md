# Build, structure, and coding standards

How this repository is built and how changes are expected to fit the existing code. Day-to-day use of a running client (start, attach an LLM, join a cluster, point tools at the proxy) is the [repository README](../README.md).

## Build

### Layout you need on disk

`peer` path-depends on crates in the sibling checkout `mtrxAI-common`. Clone that repo next to this one:

```
mtrxAI-org/
  mtrxAI-common/     # required
  mtrxAI-peer/       # this repo
  mtrxAI-server/     # lobby, only if you run one locally
  mtrxAI-icell/      # inference cell, only if you build that image
  mtrxAI-infra/      # Compose and Kubernetes
```

Rust is **edition 2021**, toolchain **stable**. There is no `rustfmt.toml` or `clippy.toml` in this repo; formatting is default rustfmt.

### Workspace

[`Cargo.toml`](../Cargo.toml) members:

| Member | Artifact |
|--------|----------|
| `peer` | Library + `peer` binary. This is the client. |
| `peer-tests` | Integration tests. One binary per file under `peer-tests/tests/`. |
| `desktop/src-tauri` | Tauri shell. It calls `peer::run()` in-process. |

From this repository:

```bash
cargo build -p peer
cargo test -p peer --all-targets
cargo test -p peer-tests
```

One integration suite:

```bash
cargo test -p peer-tests --test llm_proxy -- --nocapture
```

Run the client from source:

```bash
cargo run -p peer -- 11345 127.0.0.1:8080 http://127.0.0.1:11434
```

Arguments are optional and positional: proxy port, lobby host, Ollama-compatible base URL. The same values are `MTRXAI_PROXY_PORT`, `MTRXAI_LOBBY_HOST`, and `MTRXAI_OLLAMA_HOST`. Environment wins over the config file; see `apply_cli_overrides` in `peer/src/client_config.rs`.

Release version is `peer` in `peer/Cargo.toml` (currently aligned with the desktop `package.json`). `scripts/sync_release_version.py` copies that version into the release workflows.

### Desktop and Android

```bash
cd desktop
npm install
npm run dev          # tauri dev
npm run build        # installers via tauri build
```

OS helper scripts live in `scripts/` (`build-tauri.sh`, `build-tauri-windows.ps1`, `build-tauri-android.sh`). The webview loads the peer HTTP server; it does not grow a second API. Details: [desktop/README.md](../desktop/README.md).

### Container image

Build from the **org root** (the directory that contains both `mtrxAI-peer/` and `mtrxAI-common/`), because the Dockerfile copies both:

```bash
docker build -f mtrxAI-peer/Dockerfile -t mtrxai/mtrx-peer .
```

`Dockerfile.vault` is the variant used when the image must carry attestation material. Publishing, the allowlist manifest, and the multi-arch release are the workflows under `.github/workflows/` and the scripts next to them (`build-client-docker-attestation.sh`, `register-allowed-build.sh`). Do not invent a second image tag scheme; release CI reads `MTRXAI_VERSION`.

### What CI runs

[`.github/workflows/test.yml`](../.github/workflows/test.yml), on push and pull request:

- `cargo test -p peer --all-targets`
- `cargo test -p peer-tests --test <suite>` once per file in the matrix (`agent_compat`, `llm_proxy`, `llm_registry`, `swarm_mode`, `attestation`, …)

Peer CI does not run `cargo fmt` or `cargo clippy`. The sibling repos `mtrxAI-common` and `mtrxAI-icell` do (`cargo fmt --check`, `cargo clippy --all-targets`). New peer changes still have to pass those commands locally so shared crates and this crate stay formatted the same way.

Release workflows build the attested container (linux amd64/arm64) and the desktop installers. They need `mtrxAI-common` at the ref in `MTRXAI_COMMON_REF`.

## Project structure

```
mtrxAI-peer/
  Cargo.toml                 # workspace
  Dockerfile                 # peer image; context is the org root
  Dockerfile.vault
  peer/
    Cargo.toml               # binary and library "peer"
    build.rs                 # build id baked into the binary
    src/                     # all client logic
    ui/v2/index.html         # dashboard, served by the peer HTTP server
    ui/assets/
  peer-tests/
    tests/<suite>.rs         # one integration binary each
    tests/common/mod.rs
  desktop/                   # Tauri shell only
    src-tauri/src/           # bootstrap, settings, window
    package.json
  scripts/                   # release, attestation, desktop packaging
  docs/                      # this file, security, attestation, design notes
  .github/workflows/         # test, release, release-container
```

`peer/src/main.rs` is only the process entry: it calls `peer::run()` and exits non-zero on error. Everything else is the library, so the desktop shell and the tests link the same code.

### What `peer::run` starts

`peer/src/lib.rs` loads `client_config.json`, applies CLI and env overrides, then runs concurrent tasks:

| Task | Module | Role |
|------|--------|------|
| HTTP server | `llm_proxy`, `api` | Dashboard, `/api/client/*` control API, Ollama and OpenAI proxy |
| Lobby watch | `lobby_monitor` | Reachability of the lobby |
| LLM watch | `llm_monitor`, `llm_registry` | Attached backends and the merged local catalog |
| Clusters | `cluster_manager`, `webrtc_manager` | Lobby WebSocket, WebRTC data channels, model routing |
| Swarms | `swarm_manager`, `p2p_manager` | libp2p mesh when `p2p_mode` is `swarm` or `both` |
| GPU | `gpu`, `gpu_history`, `gpu_thermal_guard` | Vendor probes and thermal pause |
| Usage | `tx_db`, `token_usage` | Local ledger and token counts |

### Modules

Grouped by the job they own. Paths are under `peer/src/`.

**Process and config**

| Module | Owns |
|--------|------|
| `lib.rs` | `run()`, task spawn, shared wiring |
| `main.rs` | Binary entry |
| `client_config.rs` | `ClientConfig`, `client_config.json`, env overrides, lobby registration helpers |
| `shared.rs` | `AppState`, `NetworkMode`, proxy and model-start commands |
| `lobby_url.rs` | Lobby HTTP/WebSocket URLs and TLS rules |
| `security/` | Local proxy bearer token, peer auth, log redaction, libp2p keys |

**HTTP surface**

| Module | Owns |
|--------|------|
| `api/mod.rs` | `/api/client/*`: setup, clusters, swarms, LLM servers, chat sessions, settings |
| `llm_proxy.rs` | `/api/*` Ollama routes, `/v1/*` OpenAI routes, `/health` |
| `agent_compat.rs` | Rewrite agent and Responses payloads into chat completions |
| `chat_models.rs` | Chat session persistence for the dashboard |

**Backends**

| Module | Owns |
|--------|------|
| `llm_backend/` | `Ollama`, OpenAI-compatible, and custom endpoints. Kind strings are parsed here. |
| `llm_registry.rs` | Which servers are attached, catalog merge, advertisement filter |
| `llm_discovery.rs` | Local port scan |
| `llm_monitor.rs` | Re-poll attached servers |
| `ollama_client.rs` | Tag polling, GPU enrichment, generation defaults |
| `inference_cell_run.rs`, `inference_ipc.rs`, `inference_sidecar.rs` | Sealed-cell process and IPC |
| `hf_catalog.rs`, `model_run.rs` | Hugging Face catalog and local model load |

**Networks**

| Module | Owns |
|--------|------|
| `cluster_manager.rs` | Cluster sessions and membership changes |
| `webrtc_manager.rs` | Signaling, data channel, forwarding to the local backend |
| `cluster_dc_e2ee.rs`, `crypto/`, `proxy_e2ee.rs` | Cluster payload encryption |
| `swarm_manager.rs`, `p2p_manager.rs`, `p2p_protocol.rs`, `p2p_proxy.rs` | Swarm mesh |
| `network_actions.rs`, `network_catalog.rs`, `network_scheduler.rs` | Cross-network model catalog and schedules |
| `peer_discovery.rs`, `peer_ranking.rs`, `peer_stats.rs` | Geo, ranking inputs, stats |
| `connect_allowance.rs` | Whether a remote peer may open inference |

**Host**

| Module | Owns |
|--------|------|
| `gpu/` | nvidia, amd, intel, apple probes and aggregation |
| `attestation.rs` | Build measurement reported to the lobby |
| `tx_db/` | SQLite-style native DB: transactions, encrypted API keys |

The dashboard is one file, `peer/ui/v2/index.html`, embedded and served by the peer. UI changes ship with the binary; there is no separate frontend build for the dashboard.

Two routers must stay separate:

- **Control API** (`api/mod.rs`): `/api/client/...`. Used by the dashboard. Not gated by `MTRXAI_PROXY_TOKEN`.
- **Model proxy** (`llm_proxy.rs`): Ollama and OpenAI paths, plus `/health`. This is what external tools call. The bearer token applies here when set.

### Config and secrets

| Store | Contents |
|-------|----------|
| `client_config.json` (`MTRXAI_CONFIG_PATH`) | Peer and service ids, clusters, swarms, LLM server list, settings. Legacy `peer_config.json` is read once if the new file is missing. |
| Transaction DB (`tx_db`) | Encrypted backend API keys and admin tokens, ledger. |
| Desktop app config dir | `desktop_settings.json` (lobby host, port) plus the same client config. |

`LlmServerEntry.kind` is a string on disk. `llm_backend::parse_kind` maps it onto `Ollama`, `OpenAiCompat`, `LocalAi`, or `Custom`. Adding a kind means updating that parser, the health check, and a `peer-tests` case — not only the UI label.

JSON field names in Rust are snake_case. The wire format stays compatible through serde `rename` and `alias` (`rooms` → `clusters`, `room_id` → `cluster_id`, `toolCalling`, `apiType`). New fields need a `#[serde(default)]` so old config files still load.

### Tests

| Kind | Where | Run |
|------|--------|-----|
| Unit | `#[cfg(test)]` in the module | `cargo test -p peer --all-targets` |
| Integration | `peer-tests/tests/<name>.rs` | `cargo test -p peer-tests --test <name>` |

Shared HTTP fixtures live in `peer-tests/tests/common/mod.rs`. A new proxy route or config field that changes routing belongs in an integration suite (`llm_proxy`, `llm_registry`, `llm_backend`, `network_controls`, `agent_compat`, …), not only in a unit test that never binds the router.

## Coding standards

Match the surrounding module. The rules below are the ones the tree already follows.

### Language and format

- Edition 2021, stable Rust. Do not bump the edition or pin a nightly feature in this repo.
- Format with `cargo fmt` before sending a change. Default rustfmt options; do not add a `rustfmt.toml` for a local preference.
- `cargo clippy --all-targets -p peer` should be clean for the code you touched. Peer CI will not catch a miss; common and icell CI will, on those crates.
- Dependencies are declared on the crate that uses them (`peer` or `peer-tests` or `desktop/src-tauri`). A new crate in this repo is a workspace member with a reason, not a path dropped into `peer/src`.

### Modules

- One concern per file. A file grows a directory (`gpu/`, `llm_backend/`, `security/`, `tx_db/`) when it has more than one backend or storage type.
- Export the module from `peer/src/lib.rs`. Integration tests and the desktop shell use the library, so a `pub` item is part of that surface.
- `main.rs` stays a thin `peer::run()` call.
- The desktop crate may set environment variables and open a window. Feature work goes in `peer`, then both entry points pick it up.

### Errors and logs

- Startup and I/O return `anyhow::Result`. Add context at the boundary that can name the file, URL, or lobby call.
- Axum handlers return `Result<Json<T>, (StatusCode, String)>` (or `StatusCode` for empty responses). Map a missing peer, a bad body, or a failed health check to 4xx; map a lobby or backend failure to 502. Do not unwrap on the request path.
- User-facing strings are short and say what to fix (`"cluster_id or name required"`). Library errors can wrap the source with `?`.
- Runtime status uses `println!` / `eprintln!`. Do not log secrets, bearer tokens, service passwords, or prompt bodies. Redaction helpers live in `security/log_redact.rs`.
- `tracing` is available for spans. Do not introduce a second logging facade.

### Data and HTTP

- Config structs derive `Serialize` + `Deserialize` and use `#[serde(default)]` on every new field. Optional wire fields use `skip_serializing_if`.
- Keep legacy aliases when renaming (`room` / `cluster`). Callers and old `client_config.json` files still send the old name.
- Secrets (LLM API keys, cell admin tokens) go through `tx_db`, keyed by server id. They do not gain a field on `LlmServerEntry`.
- New dashboard operations are `/api/client/...` routes in `api/mod.rs`, next to the existing resource (`clusters`, `llm/servers`, `settings`).
- New model-client operations are routes on the proxy router in `llm_proxy.rs`, in the Ollama shape (`/api/...`) or the OpenAI shape (`/v1/...`). Do not add a third dialect.
- Agent-only fixes go through `agent_compat` so Ollama and OpenAI handlers share one normalization path.
- Cluster and swarm state changes persist with `save_client_config` and then notify the running manager (`notify_clusters_changed` and the swarm equivalent). A write that only mutates memory is lost on restart and leaves the live session stale.

### Concurrency

- Shared runtime state is `SharedState` (`tokio::sync::Mutex` / `RwLock` behind `Arc`), already held by `ProxyState`. Take the lock, copy what the next `.await` needs, and drop the guard before awaiting network I/O.
- Cross-task work uses the existing channels (`ProxyRequestCommand`, model-start and moderation actions, `RuntimeEvent`). Do not spawn a detached task that closes over `&ClientConfig` and writes the file on its own.
- Background loops check the same shutdown and setup gates as `spawn_cluster_manager` / `spawn_swarm_manager`: no network task until `peer_id` is set and `setup_complete` is true.

### Tests and docs

- Unit-test pure functions next to the code (`parse_kind`, URL parsing, auth MAC, config load). Prefer table-style cases over one long test.
- Integration-test anything that builds the axum router, talks to a fake lobby, or merges catalogs. Use the helpers in `peer-tests/tests/common`.
- A behavior change updates the [repository README](../README.md) or [LOCAL_API.md](LOCAL_API.md) when a user command, port, kind string, or proxy path changes, and this file when a module boundary or a standard changes.
- Design notes that are not current behavior (`docs/NEXT_FEATURES.md`, `docs/CONFIG_IAC.md`, `docs/A2A_INFERENCE.md`) stay marked as proposals. Do not describe an unbuilt endpoint as something the client already serves.
- Comments say what a caller cannot see: a protocol constraint, a legacy alias, a security invariant. Do not restate the function name.

### Security invariants

These are properties, not style nits. `docs/SECURITY_ARCHITECTURE.md` is the long form.

- Inference payloads are not sent to the lobby. The lobby sees signaling, catalogs, and token counts.
- Cluster proxy traffic is encrypted when E2EE is on (the default). Do not add a plaintext fallback on the provider path.
- `MTRXAI_PROXY_TOKEN` gates the model proxy only. Do not put the dashboard control API behind that token, and do not leave a new proxy route outside `local_proxy_auth_middleware`.
- Attestation may be skipped for a local lobby (`MTRXAI_ATTESTATION_SKIP`). Production lobby hosts (`api.mtrxai.net`, port 443) do not skip it in the desktop shell. Do not default-skip in a release build.
