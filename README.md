# mtrxAI peer

**Peer-to-peer AI inference: share your computer when you aren't using it, and use other people's when you need more.**

mtrxAI connects computers ("peers") that run open language models, so that each user can go beyond the limits of their own hardware.

- **Go further when you need to.** Without a GPU, or with a small one, you can use the models that other peers offer.
- **Get better answers, not only faster ones.** In a cluster, running a small model for others, for example a 7B one, earns credits. You can spend them on a larger model, such as a 35B one, that your computer could not run well or at all.
- **Or keep it private.** A [private cluster](#connect-your-own-devices-or-your-office) connects only your own devices, or the workstations of your office.

This app is what you install to take part. It gives you a dashboard to chat with models, and a local address that other AI tools can use as if it were Ollama or OpenAI. It also has [AI agents, a camera and voice](#what-else-it-can-do), and works with [icell](#who-can-read-my-prompts), a container that keeps prompts sealed from the peer that serves them.

![The mtrxAI dashboard, open on a chat](docs/images/chat.png)

## Get started

### 1. Install the app

Download the file for your system from the **[latest release](https://github.com/mtrxAI/mtrxAI-peer/releases/latest)**, unzip it and open the installer inside.

| Your system | Download | Open |
|-------------|----------|------|
| Windows (most PCs) | [desktop-windows-amd64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/desktop-windows-amd64.zip) | `*-setup.exe` or `.msi` |
| Windows on ARM | [desktop-windows-arm64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/desktop-windows-arm64.zip) | `*-setup.exe` or `.msi` |
| Mac with Apple silicon (M1 or later) | [desktop-macos-arm64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/desktop-macos-arm64.zip) | `.dmg` |
| Linux (Intel/AMD) | [desktop-linux-amd64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/desktop-linux-amd64.zip) | `.AppImage` or `.deb` |
| Linux on ARM | [desktop-linux-arm64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/desktop-linux-arm64.zip) | `.AppImage` or `.deb` |
| Android | [android-aarch64.zip](https://github.com/mtrxAI/mtrxAI-peer/releases/latest/download/android-aarch64.zip) | `.apk` (allow installs from unknown sources) |

There is no ready-made app for Intel Macs; you can [build it from source](#build-from-source). For a server, see [Docker](#run-with-docker).

### 2. Follow the setup

The first time you open the app, keep the suggested lobby, `api.mtrxai.net`. Then the setup guides you:

1. **Account.** Create a *service*: a name and a password that identify you. Save them, because you need them to add your other devices. If registration is closed, you can request beta access from the same screen or use the credentials you were given.
2. **Clusters.** Keep **Public**, the cluster open to everyone, or join a private one. You can be in several.
3. **Local models** (optional, not on phones). Connect a model server that runs on this computer, or skip this step.

### 3. Chat

Open **Chat**, pick a model from the list and write. The list shows the models on your computer and those shared by your networks. If it is empty, no peer in your clusters is offering a model right now: join another cluster or [add a model of your own](#use-your-own-models).

You can attach documents and images to a message. When it needs to, the model can also [search the internet](docs/WEB_SEARCH.md); you can turn that off in **Settings > General**. To give it more tools, connect [MCP servers](docs/MCP.md) in **Settings > MCP servers**.

## Words you will meet

| Word | Meaning |
|------|---------|
| **Peer** | A device running this app. It can use models, share them, or both. |
| **Lobby** | The server that registers peers and helps them find each other. It is a directory: prompts and answers travel between peers, not through it. |
| **Cluster** | A group of peers that share models, organised by the lobby. It can be public or private, and usage is counted in credits. |
| **Swarm** | A private group without credits. Anyone who has its token can join, so treat the token like a password. |
| **Attested** | Checked to be an official mtrxAI build. Clusters and swarms can accept only attested peers. |
| **LLM server** | The program that actually runs a model, such as Ollama or LM Studio. mtrxAI connects to it. |
| **Inference cell** ([icell](https://github.com/mtrxAI/mtrxAI-icell)) | A container based on llama.cpp that lets a peer serve prompts it cannot read. |

## Use your own models

mtrxAI does not run models by itself: it uses an LLM server on your computer. If you have none, there are two easy ways to get one.

**Ollama.** [Ollama](https://ollama.com/download) is the simplest. Install it, then download a model, for example:

```bash
ollama pull llama3.2
```

Then, in mtrxAI, open **Servers** and choose **Add server**. The app scans your computer and lists what it finds. You can also enter an address by hand.

**Inference cell.** If you have Docker, Podman or nerdctl, open **Servers** and choose **Run icell**. The app downloads the cell, starts it and connects it. Use this if you want to serve prompts you cannot read. [More about cells](docs/SEALED_INFERENCE.md#running-a-cell-from-the-dashboard).

mtrxAI also works with LM Studio, llama.cpp, vLLM, SGLang, LocalAI, TGI, TensorRT-LLM and any OpenAI-compatible service.

> **Your models are shared by default** with the clusters and swarms you join. To keep a server to yourself, turn off **Share models with my clusters and swarms** on its card in **Servers**.

## Connect your own devices or your office

You can create a private cluster that is not listed publicly. Only its members can see and use the models shared in it.

- **Your own devices.** Connect your desktop, laptop and phone, and use the models on the most powerful one from all the others.
- **An office.** Put the workstations together and let everyone use their combined capacity. Each request runs on one of the machines that offer the model, so work can go to those that are free.

To make one, open **Clusters** on the first computer, create a cluster and set a password. The password is optional, but it keeps strangers out and turns on end-to-end encryption inside the cluster. On the others, join with the cluster's name, ID and password.

## Use it from other apps

Once you have finished the setup, and while mtrxAI is running, point any tool that supports Ollama or OpenAI at it:

| The tool asks for | Enter |
|-------------------|-------|
| An OpenAI-compatible base URL (Continue, coding agents, SDKs) | `http://127.0.0.1:11345/v1` |
| An Ollama URL (Open WebUI and others) | `http://127.0.0.1:11345` |
| An API key | Any text, unless you set `MTRXAI_PROXY_TOKEN` |

If the tool runs in a Docker container, use `host.docker.internal` instead of `127.0.0.1` (Docker Desktop).

Try it from a terminal. First list the models, then use one of those names exactly as shown, including the part after the colon:

```bash
curl http://127.0.0.1:11345/v1/models

curl http://127.0.0.1:11345/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"model": "llama3.2:latest", "messages": [{"role": "user", "content": "Hello"}]}'
```

All routes and settings are in [Local API and settings](docs/LOCAL_API.md).

## Who can read my prompts?

- **Model on your computer:** the prompt stays there.
- **Model on another peer:** the connection is encrypted, but the person who runs that computer could read the prompt, unless the peer uses an inference cell. In that case the app encrypts the prompt for the cell automatically. Only someone with full control of that computer could still read the cell's memory, unless it runs in a confidential virtual machine. You can also [require a cell every time](docs/SEALED_INFERENCE.md).
- **Internet search in Chat:** the search words and your IP address go to a search service, Exa. The rest of the chat does not.
- **Cloud service you connected** (for example OpenAI): the prompt goes to that company.

Don't send sensitive data to peers you don't trust. **Settings > Where it runs** controls [where each kind of data may go](docs/WHERE_IT_RUNS.md).

### Who can be in a cluster or swarm

Whoever creates a cluster or swarm can require **attested peers** (official mtrxAI builds) and **attested icells** to serve models. Then nobody else is accepted, whatever your settings are. Where there is no such rule, your own **Allow unattested peers** setting decides; it is off by default.

During the beta, the Public cluster requires attested peers only. Later it will require attested icells too. See [cluster and swarm rules](docs/ATTESTATION.md#cluster-and-swarm-rules).

## What else it can do

- **[Agents](docs/AGENT_HARNESS.md):** assistants that carry out tasks such as coding on folders you choose, in a sandbox, and ask before making changes. They remember what matters about a project, and you can start, follow and approve them from your phone, from any network.
- **[Camera](docs/CAMERA_VISION.md):** point your phone at something, similar to Google Lens. It recognises objects live, reads text, and lets you ask a model about what it sees. Your computer can do the heavy work.
- **[Voice](docs/AGENT_HARNESS.md):** speak to a model and hear the answer, with a speech server you connect.

## Run with Docker

The image is [mtrxai/mtrx-peer](https://hub.docker.com/r/mtrxai/mtrx-peer), for Intel/AMD and ARM:

```bash
docker run -d --name mtrxai-peer \
  -p 127.0.0.1:11345:11345 \
  -v mtrxai_peer_data:/data \
  -e MTRXAI_CONFIG_PATH=/data/client_config.json \
  -e MTRXAI_LOBBY_HOST=api.mtrxai.net \
  --add-host host.docker.internal:host-gateway \
  mtrxai/mtrx-peer:latest
```

Open [http://127.0.0.1:11345](http://127.0.0.1:11345) and follow the same setup. The volume keeps your identity and settings.

To use Ollama on the same machine, add it in **Servers** as `http://host.docker.internal:11434`, because scanning from inside the container does not find it. On Linux, Ollama must also [listen on more than localhost](https://docs.ollama.com/faq).

> Keep the `127.0.0.1:` in front of the port. The dashboard has no password, so anyone who can reach the port controls your peer.

## If something doesn't work

| Problem | What to check |
|---------|---------------|
| "Trying to reach the lobby" | Your connection, and that the lobby is `api.mtrxai.net`. Models on your own computer keep working. |
| No models in the list | You are connected to a cluster or swarm (**Clusters**, **Swarms**), or have a server attached (**Servers**). |
| My LLM server is not found | It is running, and its address opens from this computer. Then add it by hand in **Servers**. |
| Another tool can't connect | mtrxAI is running: [http://127.0.0.1:11345/health](http://127.0.0.1:11345/health) should answer. If it says "Setup not complete", finish the setup in the app. |

Still stuck? [Open an issue](https://github.com/mtrxAI/mtrxAI-peer/issues).

## Build from source

You need [Rust](https://rustup.rs) (stable), Git and, for the desktop app, Node.js. The code needs [mtrxAI-common](https://github.com/mtrxAI/mtrxAI-common) in the folder next to it:

```bash
git clone https://github.com/mtrxAI/mtrxAI-common.git
git clone https://github.com/mtrxAI/mtrxAI-peer.git
cd mtrxAI-peer
MTRXAI_LOBBY_HOST=api.mtrxai.net cargo run -p peer
```

Then open [http://127.0.0.1:11345](http://127.0.0.1:11345). In Windows PowerShell, set the variable first with `$env:MTRXAI_LOBBY_HOST = "api.mtrxai.net"`. Without it, the peer looks for a lobby on your own computer.

A build of your own is not attested, so clusters that require official builds, such as Public, refuse it. Use it with a private cluster or swarm that has no such rule, where the other members have turned on **Allow unattested peers**.

## More documentation

| Topic | Document |
|-------|----------|
| Local API, scripts and settings | [docs/LOCAL_API.md](docs/LOCAL_API.md) |
| Desktop and Android builds | [desktop/README.md](desktop/README.md) |
| Working on the code | [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) |
| Attestation, and the rules of clusters and swarms | [docs/ATTESTATION.md](docs/ATTESTATION.md) |
| Encrypted requests to inference cells | [docs/SEALED_INFERENCE.md](docs/SEALED_INFERENCE.md) |
| Security design | [docs/SECURITY_ARCHITECTURE.md](docs/SECURITY_ARCHITECTURE.md) |
| What changed in each version | [CHANGELOG.md](CHANGELOG.md) |
| Reporting a vulnerability | [SECURITY.md](SECURITY.md) |

Website: [mtrxai.net](https://mtrxai.net) · [Terms and privacy](https://mtrxai.net/terms.html) · License: [Apache 2.0](LICENSE)
