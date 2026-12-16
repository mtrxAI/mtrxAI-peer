# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- **Camera vision** (`docs/CAMERA_VISION.md`, target 0.6.0): new **Camera** tab with live object detection on the camera video (RF-DETR, 80 COCO classes) and OCR (PP-OCRv5, English). Tap a box to read its text, ask a vision LLM about it, or both, or send only the recognized text to any chat model. Inference runs on peers with ONNX Runtime (downloaded on first use, SHA-256 checked); the phone uses its paired desktop over the device link. Never shared with swarms.
- `/api/client/vision/{status,prepare,detect,ocr,analyze}`; chat model list marks models that accept images (`vision`).
- **Agent harness** (`docs/AGENT_HARNESS.md`): coding agents with file/shell/grep/web tools running in a dedicated Docker sandbox per session, Docker-style `ro`/`rw` mounts, approvals, skills, `AGENTS.md`, MCP servers (stdio in sandbox, Streamable HTTP), todos and task scheduling. New **Agents** tab in the UI.
- Dedicated libp2p **device link** (`/mtrxai/agent-link/1.0.0`) to drive desktop agents from the mobile app: QR pairing, HMAC-signed requests, relay + hole punching.
- **Voice**: speech-to-text and text-to-speech through OpenAI-compatible backends, served locally, by the paired desktop, or by swarm peers that opt in.
- Android: microphone and camera permissions (voice commands, pairing QR scan).

### Changed
- Branding in the UI shows only **mtrxAI** (no Client / Chat title suffix).
- Lobby reachability probe uses `/api/public/config` instead of `/api/public/clusters`.
- Lobby monitor skips HTTP probes while any cluster WebSocket is up, and backs off to 60s when HTTP succeeds.
- Dashboard status path refreshes service credits at most once per minute and skips swarm-only mode.

### Fixed
- Pause status polling while the browser tab is hidden to reduce idle lobby load.
