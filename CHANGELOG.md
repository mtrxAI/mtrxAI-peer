# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed
- Branding in the UI shows only **mtrxAI** (no Client / Chat title suffix).
- Dashboard styles now come from the shared UI kit in `mtrxAI-common/ui` (generated `mtrxai-shared-*` blocks, synced with `sync_ui.py`), so peer and server share the same tokens, focus ring, table headers, scrollbars and icon buttons.
- First-time setup matches the server sign-in screens: centered logo tile, step indicator (Account, Clusters, LLM server), form in a card, `text-sm` controls.
- Lobby reachability probe uses `/api/public/config` instead of `/api/public/clusters`.
- Lobby monitor skips HTTP probes while any cluster WebSocket is up, and backs off to 60s when HTTP succeeds.
- Dashboard status path refreshes service credits at most once per minute and skips swarm-only mode.

### Fixed
- Removed the extra empty band above the first card on every dashboard tab (hidden `x-show` siblings no longer add a top margin).
- Pause status polling while the browser tab is hidden to reduce idle lobby load.
