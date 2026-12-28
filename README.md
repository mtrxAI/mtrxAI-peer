# mtrxAI peer

The peer is the mtrxAI client: a local dashboard plus an HTTP proxy that speaks the Ollama and OpenAI APIs. Attach a local LLM, join a cluster, and point other tools at this process. Prompts stay on the peer-to-peer path; the lobby is only the directory.

Dashboard and proxy (default): [http://127.0.0.1:11345/](http://127.0.0.1:11345/)

Build layout, module map, and coding standards: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

| You want to… | Start here |
|--------------|------------|
| Run the app and use models | This page |
| Ship a node with Docker and a sealed inference cell | [mtrxAI-infra peer deploy guide](../mtrxAI-infra/deploy/production/peer/README.md) |
| Package the desktop or Android app | [desktop/README.md](desktop/README.md) |
| Change the code | [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) |

## What has to be running

| Piece | Required to launch? | What it is |
|-------|---------------------|------------|
| **This client** | Yes | Dashboard, proxy, and cluster connection. |
| **Lobby** | For registration and clusters | Directory of peers, clusters, and model routing. Managed lobby: `api.mtrxai.net`. A local lobby is usually `127.0.0.1:8080`. |
| **LLM backend** | Only if this machine should serve models | Ollama, an inference cell, vLLM, llama.cpp, LM Studio, or another OpenAI-compatible server. A phone or a chat-only desktop can join a cluster and use other people's models. |

The client always boots. An amber banner means the lobby or the LLM is not reachable yet.

## 1. Start the client

Pick one of these. All three run the same `peer` binary and the same UI.

### Desktop app

Needs Rust 1.77+, Node.js 18+, and `npm install` inside `desktop/`.

```bash
cd desktop
npm install
npm run dev
```

The first window defaults to the managed lobby `api.mtrxai.net`. For a lobby on this machine, enter `127.0.0.1:8080` in the setup form, or start with:

```bash
# macOS / Linux
export MTRXAI_LOBBY_HOST=127.0.0.1:8080
npm run dev
```

```powershell
# Windows PowerShell
$env:MTRXAI_LOBBY_HOST = "127.0.0.1:8080"
npm run dev
```

The window opens at `http://127.0.0.1:11345` after `/health` answers. Installers and the Android chat APK are in [desktop/README.md](desktop/README.md).

### Command line

Checkout `mtrxAI-common` as a sibling of this repo (the peer crate path-depends on it), then from this repository:

```bash
cargo run -p peer
```

Arguments, in order, override the port, the lobby, and a local Ollama-compatible URL:

```bash
cargo run -p peer -- 11345 127.0.0.1:8080 http://127.0.0.1:11434
```

`api.mtrxai.net` is treated as HTTPS on port 443. A bare `host:8080` stays HTTP. Force TLS with `MTRXAI_LOBBY_TLS=1` when the lobby is HTTPS on another port.

Open [http://127.0.0.1:11345/](http://127.0.0.1:11345/). `GET /health` is the process check and does not require a token.

### Docker

Official images, the inference cell, GPU notes, and first-boot registration are in the [production peer guide](../mtrxAI-infra/deploy/production/peer/README.md). From `mtrxAI-infra/deploy/production/peer`:

```bash
cp .env.example .env
docker compose up -d
```

Set `MTRXAI_LOBBY_HOST` and `MTRXAI_P2P_ANNOUNCE_HOST` in `.env` before the first start. The dashboard is the same URL, `http://localhost:11345/`.

### First screen

The wizard stays up until this device is registered and has joined at least one cluster or swarm.

1. **Register.** Create a service (name + password) or join one you already have. Save the password; every later device on that service needs it. Invitation-only lobbies ask for credentials or a beta signup instead of open registration.
2. **Join a network.** Pick a public cluster, join a private one, or create a private cluster. Swarm membership counts as well.
3. **Attach an LLM**, or finish without one if this device only consumes remote models (`POST /api/client/setup/complete`).

Settings are written to `client_config.json` in the working directory, or to `MTRXAI_CONFIG_PATH`. API keys for backends are stored in the local transaction database, not in that JSON file.

Unattended registration (containers, scripts): set both `MTRXAI_SERVICE_NAME` and `MTRXAI_SERVICE_PASSWORD`. The password is used once and is not written into the config file. A pre-issued identity can be passed as `MTRXAI_PEER_ID`.

## 2. Attach an LLM

An attached server is a backend this peer will call for local inference and, unless you turn advertisement off, publish to clusters you have joined.

### In the dashboard

Use **LLM servers**:

- **Scan** probes this machine and lists anything already listening.
- **Add** takes a kind and a base URL. The peer health-checks the URL before it saves the server. Attach it if the add step left it detached.

Scan looks at:

| URL | Treated as |
|-----|------------|
| `http://127.0.0.1:11434` | Ollama (`/api/tags`) |
| `http://127.0.0.1:8000` | vLLM or TensorRT-LLM (`/v1/models`) |
| `http://127.0.0.1:8080` | llama.cpp, LocalAI, or TGI |
| `http://127.0.0.1:1234` | LM Studio |
| `http://127.0.0.1:80` | TGI |

Kinds you can type yourself: `ollama`, `vllm`, `llamacpp`, `lmstudio`, `localai`, `tgi`, `openai`, `tensorrt`, `inference-cell`, `custom`.

- **Ollama** and **inference-cell** (when the cell reports an Ollama engine) use the Ollama HTTP API.
- **vLLM, llama.cpp, LM Studio, TGI, TensorRT-LLM, OpenAI** use `/v1/chat/completions`.
- **custom** is an OpenAI-compatible endpoint you describe yourself. It needs `apiType: "chat-completions"` and at least one model `id`. Put the provider key in `api_key`; it is encrypted in the local database.
- **inference-cell** is the sealed engine used by the Docker stack. From inside that compose network the URL is `https://ollama:8443`, not `127.0.0.1`. If the cell admin API is protected, set the admin token on that server in the UI (or `CELL_ADMIN_TOKEN` in the deploy `.env`).

`advertise_to_cluster` defaults to on. Turn it off on a server whose models must stay on this machine.

Passing an Ollama-compatible URL at startup attaches it for you:

```bash
cargo run -p peer -- 11345 127.0.0.1:8080 http://127.0.0.1:11434
```

The same value is `MTRXAI_OLLAMA_HOST`.

### With the local API

These routes are on the peer itself (`/api/client/...`). They are not the model proxy, and they are not covered by `MTRXAI_PROXY_TOKEN`.

```bash
# What is listening on the usual local ports
curl http://127.0.0.1:11345/api/client/llm/scan

# Health-check, save, and attach in one call
curl -X POST http://127.0.0.1:11345/api/client/llm/select \
  -H "Content-Type: application/json" \
  -d "{\"kind\":\"ollama\",\"url\":\"http://127.0.0.1:11434\"}"

# Save without attaching
curl -X POST http://127.0.0.1:11345/api/client/llm/servers \
  -H "Content-Type: application/json" \
  -d "{\"kind\":\"ollama\",\"url\":\"http://127.0.0.1:11434\",\"label\":\"local\"}"

# Attach a saved server (id comes back from the list above)
curl -X POST http://127.0.0.1:11345/api/client/llm/servers/SERVER_ID/attach
```

Custom endpoint:

```bash
curl -X POST http://127.0.0.1:11345/api/client/llm/servers \
  -H "Content-Type: application/json" \
  -d "{\"kind\":\"custom\",\"url\":\"https://api.example.com/v1\",\"api_key\":\"SECRET\",\"api_type\":\"chat-completions\",\"models\":[{\"id\":\"gpt-4o\",\"name\":\"GPT-4o\"}]}"
```

`GET /api/client/llm/servers` lists servers. `POST .../detach` and `DELETE .../SERVER_ID` remove one from use. `PATCH` with `{"advertise_to_cluster": false}` keeps that server's models off the cluster catalog.

## 3. Join clusters

A cluster is the group of peers that can see each other's advertised models and route inference to each other. You can belong to more than one. The lobby has one default public cluster, **Public**; this client can create **private** clusters only. The dashboard shows which service created each cluster.

**Who is accepted.** A cluster or swarm can require attested peers (official mtrxAI builds) and attested icells to serve models. Where it does, nobody else is accepted, whatever your settings are. Where it does not, your own **Allow unattested peers** setting decides; it is off by default. During the beta, the Public cluster requires attested peers only, so Windows and macOS computers can serve there too. Later it will require attested icells as well. The service that created a cluster can change its rule at any time; a swarm's rule is part of its token and is fixed at creation. See [docs/ATTESTATION.md](docs/ATTESTATION.md#cluster-and-swarm-rules).

### In the dashboard

After registration, join a public cluster by name, join a private cluster with its id and name, or create a private cluster and set a password. Connected clusters are remembered in `client_config.json` and rejoined on the next start.

To enter a public cluster before the UI is up, set `MTRXAI_CLUSTER_NAME` (for example `Public`). `MTRXAI_ROOM_NAME` is the older name of the same variable.

### With the local API

```bash
# Public clusters the lobby is advertising
curl http://127.0.0.1:11345/api/client/clusters/public

# Join a public cluster by name
curl -X POST http://127.0.0.1:11345/api/client/clusters/join \
  -H "Content-Type: application/json" \
  -d "{\"name\":\"Public\"}"

# Join a private cluster (id and name together)
curl -X POST http://127.0.0.1:11345/api/client/clusters/join \
  -H "Content-Type: application/json" \
  -d "{\"cluster_id\":\"CLUSTER_UUID\",\"name\":\"lab\",\"password\":\"secret\"}"

# Create a private cluster and join it
curl -X POST http://127.0.0.1:11345/api/client/clusters/create \
  -H "Content-Type: application/json" \
  -d "{\"name\":\"lab\",\"password\":\"secret\"}"
```

Membership you already have:

| Action | Call |
|--------|------|
| List | `GET /api/client/clusters` |
| Connect again | `POST /api/client/clusters/CLUSTER_ID/connect` |
| Stay joined but stop the session | `POST /api/client/clusters/CLUSTER_ID/disconnect` |
| Stop accepting other people's jobs | `POST /api/client/clusters/CLUSTER_ID/maintenance` with `{"enabled": true}` |
| Forget the cluster | `DELETE /api/client/clusters/CLUSTER_ID` |

A model that is not loaded on this machine is sent to another peer in a shared cluster. The lobby ranks candidates; the prompt and the completion travel on a WebRTC data channel between the two peers.

**Swarms** are the other network mode (libp2p instead of lobby WebRTC). The same wizard accepts a swarm in place of a cluster. Day-to-day setup on the managed lobby is a cluster. `p2p_mode` in the client config is `cluster` (default), `swarm`, or `both`.

## 4. Connect the API to other tools

Point any Ollama or OpenAI client at this peer. The base URL is `http://127.0.0.1:11345` with no `/v1` suffix for Ollama clients, and `http://127.0.0.1:11345/v1` for OpenAI clients. Use another host or `MTRXAI_PROXY_PORT` if you changed them.

If `MTRXAI_PROXY_TOKEN` is set, send `Authorization: Bearer <token>` on proxy calls. `/health` and `/api/client/*` stay open so the dashboard on the same machine keeps working. Set the token whenever the proxy port is reachable beyond localhost.

### Ollama-compatible

```bash
curl http://127.0.0.1:11345/api/tags

curl http://127.0.0.1:11345/api/chat \
  -H "Content-Type: application/json" \
  -d "{\"model\":\"llama3\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello\"}]}"
```

Also implemented: `/api/generate`, `/api/embed`, `/api/embeddings`, `/api/show`, `/api/pull`, `/api/push`, `/api/create`, `/api/delete`, `/api/version`.

In Open WebUI, set the Ollama base URL to `http://127.0.0.1:11345` from the host, or `http://host.docker.internal:11345` from another container on Docker Desktop.

### OpenAI-compatible

```bash
curl http://127.0.0.1:11345/v1/models

curl http://127.0.0.1:11345/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d "{\"model\":\"llama3\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello\"}]}"
```

`/v1/embeddings` and `/v1/responses` are on the same host. The model id must be one returned by `/v1/models` or `/api/tags` (a local model, or a model advertised by a peer in a cluster you have joined).

### Cursor, VS Code, and other agents

Set the OpenAI-compatible base URL to `http://127.0.0.1:11345/v1` and pick a model from `/v1/models`. The proxy rewrites Responses-style and tool-calling payloads onto chat completions before they hit the backend, and it streams them back in the shape those agents expect. `GET /debug/agent` shows the last normalized agent request if a call is not landing.

Typical client settings:

| Client | Base URL | API style |
|--------|----------|-----------|
| Cursor / Continue / other OpenAI agents | `http://127.0.0.1:11345/v1` | OpenAI |
| Anything that expects Ollama | `http://127.0.0.1:11345` | Ollama |
| Open WebUI | `http://127.0.0.1:11345` | Ollama connection |

A request for a model this peer does not have locally is routed inside your clusters. If nothing in those clusters advertises it, the proxy returns an error rather than calling a peer outside them.

## Settings you will actually change

| Variable | Default | Effect |
|----------|---------|--------|
| `MTRXAI_PROXY_PORT` | `11345` | Dashboard and proxy port. First CLI argument. |
| `MTRXAI_LOBBY_HOST` | `127.0.0.1:8080` (CLI). Desktop defaults to `api.mtrxai.net`. | Lobby address. `*.mtrxai.net` uses HTTPS. Second CLI argument. |
| `MTRXAI_LOBBY_TLS` | off, except port 443 and `*.mtrxai.net` | Set to `1` to force HTTPS. |
| `MTRXAI_OLLAMA_HOST` | unset | Ollama-compatible URL to attach at startup. Third CLI argument. |
| `MTRXAI_CLUSTER_NAME` | unset | Public cluster name to join at startup. |
| `MTRXAI_SERVICE_NAME` and `MTRXAI_SERVICE_PASSWORD` | unset | Register on boot when both are set. |
| `MTRXAI_PROXY_TOKEN` | unset | Bearer token required on the model proxy. |
| `MTRXAI_CONFIG_PATH` | `client_config.json` | Where identity, clusters, and LLM servers are stored. |

## Further reading

| Doc | Topic |
|-----|--------|
| [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) | Build, repository layout, coding standards |
| [desktop/README.md](desktop/README.md) | Desktop shell and Android APK |
| [peer/README.md](peer/README.md) | Proxy routes, ICE/TURN, runtime environment |
| [docs/ATTESTATION.md](docs/ATTESTATION.md) | What an official build proves |
| [docs/SECURITY_ARCHITECTURE.md](docs/SECURITY_ARCHITECTURE.md) | Lobby, cluster, and payload paths |
| [SECURITY.md](SECURITY.md) | How to report a vulnerability |
