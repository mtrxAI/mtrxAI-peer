# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- **Internet search in Chat**: the model can search the internet when it needs to, and the reply shows the searches and their pages. On by default; Settings, General turns it off. The search words and your IP address go to Exa, free without a key within its daily limit. See [docs/WEB_SEARCH.md](docs/WEB_SEARCH.md).
- **Change the model of a running agent**: the model at the top of an agent session is now a menu, also from a paired phone. The conversation stays, and while the agent works the new model takes over at its next step. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#changing-the-model-of-a-session).
- **Open ports for agents**: choose TCP and UDP ports of a project or session, and open on your computer what the agent starts in its container, such as a web page to try. Only this computer can connect. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#open-ports).
- **Attach files in Chat and Agents**: with the paperclip, by dropping them on the page or by pasting. Chat reads text and code, PDF, Word, Excel, PowerPoint and images (images need a model that can see them). Agents take any file up to 50 MB, also from a paired phone; the files stay outside the project folder and are deleted with the session. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#attached-files).
- **My devices** in Settings, Where it runs, also on the phone: choose whether camera and voice may use your paired computer, and pick the computer that analyzes camera images. The Camera page has the same choice. See [docs/WHERE_IT_RUNS.md](docs/WHERE_IT_RUNS.md#my-devices).
- **Genuine TPMs**: where attested icells are required, the TPM that signs an icell's evidence must be certified by its manufacturer. The peer registers its icell's TPM at the lobby by itself and shows the result under LLM servers. Needs the next icell version on the provider. See [docs/ATTESTATION.md](docs/ATTESTATION.md#genuine-tpms).
- **Attestation per cluster and swarm**: when you create one you can require attested peers, and attested icells to serve models. A requirement wins over your own "Allow unattested peers" setting, which decides everywhere else and stays off by default. The service that created a cluster can change its rule later. See [docs/ATTESTATION.md](docs/ATTESTATION.md#cluster-and-swarm-rules).
- Swarm peers prove who they are and that they run an official build. Before, swarms accepted every holder of the token; now unattested peers are refused unless you allow them, including peers older than this version.
- Clusters show which service created them, and why the lobby refused the connection.
- **Run an icell from the dashboard**: LLM servers has a "Run icell" button that downloads the mtrxAI inference cell, starts it in a container on this computer and attaches it, with its access tokens made and stored for you. It can be stopped, started and removed from the same page. With more than one container runtime (Docker, Podman, nerdctl) you choose which one to use. See [docs/SEALED_INFERENCE.md](docs/SEALED_INFERENCE.md#running-a-cell-from-the-dashboard).
- Settings, General: the default container runtime, among those found on this computer or a custom program. It applies to the icell and to agents in containers, and replaces "Container CLI" in the Agents tab.
- Usage reports to the lobby carry a receipt signed with the peer's device key, for both consumer and provider (clusters only).
- Agents remember the user's preferences in the project folder (plain text in `.mtrxai/`, kept out of Git), through the new tools `read_preferences`, `save_preference` and `delete_preference`. Every later session on that folder starts with them. Optionally (Settings, Agents; off by default) an embedding model finds them by meaning. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#user-preferences).
- Agents can read their own configuration and ask to change it through a built-in MCP server (`mtrxai`): add a folder, switch model, connect an MCP server, save a skill, change settings and more. You approve every change, also in sessions that run without asking. It can be turned off in Settings. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#agents-changing-their-own-configuration).
- A paired phone can approve everything an agent asks for on the computer, including changes to its settings. Every approval is signed, tied to one request and usable once; changes beyond the session also need an approval PIN that you set per device on the computer. The session shows which device answered. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#approving-from-a-paired-device).
- The computer no longer suspends while an agent works or a paired phone is using it (Windows, macOS, Linux). From the phone you can keep it awake for up to 24 hours or let it sleep; on the computer, Agents → Devices sets it to automatic (default), always or never. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#keeping-the-computer-awake).
- **Camera vision GPU acceleration** (`vision.accelerator`, default `auto`): DirectML on Windows, CUDA 12 on Linux/Windows with NVIDIA (CUDA/cuDNN libraries downloaded on Linux when missing), CoreML on Mac, ROCm/MIGraphX/OpenVINO with a custom ONNX Runtime; automatic CPU fallback with the reason shown in Settings, download progress.
- More camera models: RF-DETR Small/Medium/Large (int8 and fp32), D-FINE S/M; PP-OCRv5 Latin (Italian, French, German…), Chinese/English/Japanese, Cyrillic, Korean and the server model.
- **Custom vision models**: import ONNX detectors (DETR family or YOLO-style, format and class names detected from the file) and PaddleOCR recognizers by upload or link; delete imports or free the space of downloaded models (`/api/client/vision/{uploads,models}`).
- **Camera vision** (`docs/CAMERA_VISION.md`, target 0.6.0): new **Camera** tab with live object detection on the camera video (RF-DETR, 80 COCO classes) and OCR (PP-OCRv5, English). Tap a box to read its text, ask a vision LLM about it, or both, or send only the recognized text to any chat model. Inference runs on peers with ONNX Runtime (downloaded on first use, SHA-256 checked); the phone uses its paired desktop over the device link. Never shared with swarms.
- `/api/client/vision/{status,prepare,detect,ocr,analyze}`; chat model list marks models that accept images (`vision`).
- Sealed inference over swarms and clusters (`mtrxai-sealed-v1`): providers advertise their inference cell's key (swarm catalog, or the cluster connect approval relayed by the lobby); consumers encrypt requests to the cell, so the provider peer only relays ciphertext. Policy via `MTRXAI_SEALED_INFERENCE` (`auto` default, `require`, `attested`, `off`). See [docs/SEALED_INFERENCE.md](docs/SEALED_INFERENCE.md).
- **Fresh cell attestation and quarantine**: before sending prompts (and every `MTRXAI_CELL_ATTEST_TTL_SECS`, default 300 s) consumers challenge the provider's cell with a nonce and verify a TPM quote with the IMA log; a replaced `mtrxai-icell`/`llama-server`, a debugger run on the host, or forged evidence quarantines the provider (`sealed_cell_quarantine.json`). New `MTRXAI_CELL_ALLOWED_DIGESTS`, `MTRXAI_CELL_DENIED_EXECUTABLES`, `MTRXAI_CELL_REQUIRE_IMA`.
- **Official icell builds**: cells are checked against the SHA-256 of `mtrxai-icell` and `llama-server` of every official icell release, fetched from the lobby. A newer official release is recognised as an update instead of a change since first use; an executable that is not official is refused and reported.
- **Network-wide block of tampered cells**: providers sign the attestation answers they relay; a consumer that finds tampering reports the signed evidence to the lobby, which checks it and blocks the provider for everyone, in both directions (it can neither send nor serve). Peers apply lobby blocks at once and poll `/api/public/peers/blocked`; requests from blocked peers are refused. An admin unblocks from the console. See [docs/SEALED_INFERENCE.md](docs/SEALED_INFERENCE.md#blocking-a-tampered-cell-for-the-whole-network).
- Trust-on-first-use pinning of the cell's TPM identity and measured-boot digest per provider; a change (or a downgrade to no evidence) makes the consumer refuse to send.
- `MTRXAI_INFERENCE_CELL_TOKEN` / `MTRXAI_INFERENCE_CELL_ADMIN_TOKEN` (and `_FILE`) for the cell set by `MTRXAI_INFERENCE_CELL_URL`.
- **Agent harness** (`docs/AGENT_HARNESS.md`): coding agents with file/shell/grep/web tools running in a dedicated Docker sandbox per session, Docker-style `ro`/`rw` mounts, approvals, skills, `AGENTS.md`, MCP servers (stdio in sandbox, Streamable HTTP), todos and task scheduling. New **Agents** tab in the UI.
- Dedicated libp2p **device link** (`/mtrxai/agent-link/1.0.0`) to drive desktop agents from the mobile app: QR pairing, HMAC-signed requests, relay + hole punching.
- **Voice**: speech-to-text and text-to-speech through OpenAI-compatible backends, served locally, by the paired desktop, or by swarm peers that opt in.
- Android: microphone and camera permissions (voice commands, pairing QR scan).

### Changed
- One default public cluster, **Public**, replaces the continent clusters. Memberships move to it at the next start.
- Swarm peers stay connected between requests, so the first request after a pause no longer has to dial.
- Without Docker or Podman, new agent sessions run directly on the computer by default when it can be protected.
- Swarm peer selection sums load, measured latency and requests in flight instead of comparing latency first, so a busy nearby peer no longer wins over an idle one slightly farther away. Consecutive requests for a model stay on the same peer unless a clearly better one exists; peers that disconnected no longer rank by their old latency.
- Camera on phones: the running camera fills the whole screen, with the actions (mode, live detection, analyze, flip) over the video and the other options (fill or fit, confidence, AI model) in a panel on top of it. Analyze sends only the part of the picture that is on screen.
- Branding in the UI shows only **mtrxAI** (no Client / Chat title suffix).
- Dashboard styles now come from the shared UI kit in `mtrxAI-common/ui` (generated `mtrxai-shared-*` blocks, synced with `sync_ui.py`), so peer and server share the same tokens, focus ring, table headers, scrollbars and icon buttons.
- First-time setup matches the server sign-in screens: centered logo tile, step indicator (Account, Clusters, LLM server), form in a card, `text-sm` controls.
- Lobby reachability probe uses `/api/public/config` instead of `/api/public/clusters`.
- Lobby monitor skips HTTP probes while any cluster WebSocket is up, and backs off to 60s when HTTP succeeds.
- Dashboard status path refreshes service credits at most once per minute and skips swarm-only mode.

### Security
- **Protect this computer**: agents that run without a container are confined by the operating system (Landlock on Linux, Seatbelt on macOS, Microsoft Execution Containers on Windows 11 24H2 and later). They reach only their folders and the installed programs, so they can no longer read the peer's settings or approve their own requests. On by default, nothing to set up; where the system cannot do it, these sessions do not start. It can be switched off for everything, or for a single session, project or scheduled task. See `docs/AGENT_HARNESS.md`.
- **Git for protected agents**: clone, pull and push work with private repositories too, over HTTPS and SSH, with your own access. The agent never sees your keys or passwords, and you approve each private repository once.
- Approvals from paired devices must name the exact request they answer; update the app on the phone together with the computer.
- Calls over the device link with an encoded path (`%2e%2e`, `\`) could reach local routes outside the allowed list; they are refused.

### Fixed
- A paired phone reaches the computer from any network, not only from the same Wi-Fi: both now use the lobby's relay by themselves, also for devices paired before. Agents, Devices shows whether the computer is reachable from other networks, and Settings, Agents can turn the relay off. Update both devices. See [docs/AGENT_HARNESS.md](docs/AGENT_HARNESS.md#from-another-network).
- Agents: the task list no longer stays on the tasks of an earlier request. A new request starts with an empty list, the agent is reminded to keep it up to date, and a long list scrolls to the task in progress.
- An agent running on the computer no longer waits forever after starting a program in the background, such as a web server.
- Phone app layout: the top bar and the menu no longer sit under the status bar, and a chat reply with a table or code no longer pushes the page wider than the screen (cut-off text and Send/Stop button). Wide tables scroll sideways on their own.
- A vision model loaded in an icell is no longer listed twice, by file name and by its path inside the container (`/models/…`).
- Agents, and any client of `/v1/chat/completions` or `/v1/embeddings`, can use an icell's models: requests with the listed name (`x.gguf`) no longer fail with "model not found".
- Windows: Docker Desktop is found also when it is installed only for the current user, in a folder of your choice, or after the peer started, even if an update left an old `docker.exe` behind. When the installation itself is broken (`com.docker.cli.exe` not found), the message says to repair it and names the current setting, Container runtime.
- Reloading the dashboard, or going back to it, no longer fails with a 404: the app stays on its own address and keeps the phone layout. Old `/ui/#/...` links open the same page.
- Agents on Android no longer look for Docker or Podman, which cannot exist there: sessions run directly on the phone, only inside the agents' own folder, and the container, image and network options are hidden. File tools refuse paths outside the session's folders.
- Removed the extra empty band above the first card on every dashboard tab (hidden `x-show` siblings no longer add a top margin).
- Pause status polling while the browser tab is hidden to reduce idle lobby load.
