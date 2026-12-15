# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added
- Sealed inference over swarms and clusters (`mtrxai-sealed-v1`): providers advertise their inference cell's key (swarm catalog, or the cluster connect approval relayed by the lobby); consumers encrypt requests to the cell, so the provider peer only relays ciphertext. Policy via `MTRXAI_SEALED_INFERENCE` (`auto` default, `require`, `attested`, `off`). See [docs/SEALED_INFERENCE.md](docs/SEALED_INFERENCE.md).
- Trust-on-first-use pinning of the cell's TPM identity and measured-boot digest per provider; a change (or a downgrade to no evidence) makes the consumer refuse to send.
- `MTRXAI_INFERENCE_CELL_TOKEN` / `MTRXAI_INFERENCE_CELL_ADMIN_TOKEN` (and `_FILE`) for the cell set by `MTRXAI_INFERENCE_CELL_URL`.

### Changed
- Branding in the UI shows only **mtrxAI** (no Client / Chat title suffix).
- Lobby reachability probe uses `/api/public/config` instead of `/api/public/clusters`.
- Lobby monitor skips HTTP probes while any cluster WebSocket is up, and backs off to 60s when HTTP succeeds.
- Dashboard status path refreshes service credits at most once per minute and skips swarm-only mode.

### Fixed
- Pause status polling while the browser tab is hidden to reduce idle lobby load.
