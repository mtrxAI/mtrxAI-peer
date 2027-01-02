# Local API and settings

Reference for scripts and unattended setups. To install the app and use it from the dashboard, start with the [README](../README.md).

All addresses assume the default port, `11345`. There are two groups of routes on it:

- **Model API** (`/api/*` and `/v1/*`): what other programs use to talk to models.
- **Client API** (`/api/client/*`): what the dashboard uses to manage this peer. `MTRXAI_PROXY_TOKEN` does **not** protect it, so never expose the port to people you do not trust.

## Model API

| Style | Routes |
|-------|--------|
| Ollama | `/api/tags`, `/api/chat`, `/api/generate`, `/api/embed`, `/api/embeddings`, `/api/show`, `/api/pull`, `/api/push`, `/api/create`, `/api/delete`, `/api/version` |
| OpenAI | `/v1/models`, `/v1/chat/completions`, `/v1/embeddings`, `/v1/responses` |
| Checks | `/health` (never needs a token), `/debug/agent` (last request received from a coding tool) |

If `MTRXAI_PROXY_TOKEN` is set, send `Authorization: Bearer <token>` on every call except `/health`.

Model calls answer `503 Setup not complete` until the device is registered and has joined a cluster or swarm. Use model names exactly as `/v1/models` lists them, tag included (`llama3.2:latest`, not `llama3.2`).

A model that is not on this machine is routed to a peer in the clusters and swarms you joined. If none of them offers it, the call returns an error.

## LLM servers

**Scan** in the dashboard, or `GET /api/client/llm/scan`, looks at these addresses:

| URL | Recognised as |
|-----|---------------|
| `http://127.0.0.1:11434` | Ollama |
| `http://127.0.0.1:8000` | vLLM or TensorRT-LLM |
| `http://127.0.0.1:8080` | llama.cpp, LocalAI or TGI |
| `http://127.0.0.1:80` | TGI |
| `http://127.0.0.1:30000` | SGLang |
| `http://127.0.0.1:1234` | LM Studio |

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

## Inference cell

`GET /api/client/llm/cell` shows the icell run from the dashboard, `POST` starts one, and `POST /api/client/llm/cell/start` and `/stop` control it. See [Running a cell from the dashboard](SEALED_INFERENCE.md#running-a-cell-from-the-dashboard).

`GET` and `PUT /api/client/llm/servers/SERVER_ID/models-config` read and change the settings of each model. See [Settings for each model](MODEL_SETTINGS.md#api).

## Clusters

The lobby has one default public cluster, **Public**. This client can create private clusters only. The service that created a cluster can change who it accepts with `PUT /api/client/clusters/CLUSTER_ID/rules`; see [Cluster and swarm rules](ATTESTATION.md#cluster-and-swarm-rules).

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

## Unattended registration

For containers and scripts, set both `MTRXAI_SERVICE_NAME` and `MTRXAI_SERVICE_PASSWORD`. The password is used once and is not written to the config file. An identity issued in advance can be passed as `MTRXAI_PEER_ID`.

## Settings

| Variable | Default | Effect |
|----------|---------|--------|
| `MTRXAI_PROXY_PORT` | `11345` | Dashboard and proxy port. First CLI argument. |
| `MTRXAI_LOBBY_HOST` | `127.0.0.1:8080` (CLI). Desktop defaults to `api.mtrxai.net`. | Lobby address. `*.mtrxai.net` uses HTTPS. Second CLI argument. |
| `MTRXAI_LOBBY_TLS` | off, except port 443 and `*.mtrxai.net` | Set to `1` to force HTTPS. |
| `MTRXAI_OLLAMA_HOST` | unset | Ollama-compatible URL to attach at startup. Third CLI argument. |
| `MTRXAI_CLUSTER_NAME` | unset | Public cluster to join at startup, for example `Public`. `MTRXAI_ROOM_NAME` is its older name. |
| `MTRXAI_SERVICE_NAME` and `MTRXAI_SERVICE_PASSWORD` | unset | Register on boot when both are set. |
| `MTRXAI_PROXY_BIND` | `127.0.0.1` (`0.0.0.0` in the Docker image) | Address the port listens on. |
| `MTRXAI_PROXY_TOKEN` | unset | Bearer token required on the model API. |
| `MTRXAI_CONFIG_PATH` | `client_config.json` | Where identity, clusters, and LLM servers are stored. The local database, which holds keys, sits next to it. |

Command-line arguments, in order, are the port, the lobby and the Ollama-compatible URL. Environment variables win over them.
