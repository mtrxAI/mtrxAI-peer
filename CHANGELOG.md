# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed
- Branding in the UI shows only **mtrxAI** (no Client / Chat title suffix).
- Lobby reachability probe uses `/api/public/config` instead of `/api/public/clusters`.
- Lobby monitor skips HTTP probes while any cluster WebSocket is up, and backs off to 60s when HTTP succeeds.
- Dashboard status path refreshes service credits at most once per minute and skips swarm-only mode.

### Fixed
- Pause status polling while the browser tab is hidden to reduce idle lobby load.
