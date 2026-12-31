//! Persistent configuration for the coding-agent harness, remote control pairing and speech.
//!
//! Stored in `agent_harness.json` next to `client_config.json` so the main client config (and its
//! IaC export) stays unchanged.

use super::runtime::{Engine, ExecutionMode};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The latest stable Debian, with long term support until June 2030. The peer adds the usual tools to
/// it, see `sandbox::prepared_image`.
pub const DEFAULT_SANDBOX_IMAGE: &str = "debian:13";
/// Default up to 0.7.0, found in settings saved by those versions.
const FORMER_DEFAULT_IMAGE: &str = "node:22-bookworm";
const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    /// Every tool call runs without asking.
    Auto,
    /// Read-only tools run directly; writes, edits and shell commands wait for approval.
    #[default]
    AskWrites,
    /// Only read-only tools are offered to the model.
    ReadOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHarnessConfig {
    /// Which defaults the file was saved with, see [`parse`].
    #[serde(default = "settings_version")]
    pub settings_version: u32,
    /// Master switch for the harness on this peer.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Give agents the built-in `mtrxai` MCP server: they can read their configuration and ask for
    /// changes (add a folder, switch model, ...), each one approved by the user.
    #[serde(default = "default_true")]
    pub self_configuration: bool,
    /// Find saved preferences by meaning, with an embedding model of an attached server (see
    /// [`super::preferences`]). Off: they are plain text, matched by their words.
    #[serde(default)]
    pub preference_embeddings: bool,
    /// Container engine to use: `auto` (Docker, then Podman, then nerdctl), or a specific one.
    #[serde(default)]
    pub container_engine: Engine,
    /// Container CLI name or full path. The default `docker` means "detect": with
    /// `container_engine: auto` every supported engine is tried.
    #[serde(default = "default_docker_bin")]
    pub docker_bin: String,
    /// Where new sessions run by default: `container` (isolated) or `host` (directly on this
    /// computer). Without a container engine new sessions run on the computer, when it is protected.
    #[serde(default)]
    pub default_execution: ExecutionMode,
    /// Confine sessions that run directly on this computer with what the system offers (see the
    /// `agent-sandbox` crate): agents only reach their folders and the installed programs, never
    /// the user's other files or this peer's approvals and settings. No effect on phones.
    #[serde(default = "default_true")]
    pub protect_computer: bool,
    /// Repositories that confined agents may use with the user's own Git access, like
    /// `github.com/owner/name` or `github.com/owner/*`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub git_repositories: Vec<String>,
    /// Let paired devices (phones) start sessions that run directly on this computer.
    #[serde(default)]
    pub allow_host_for_remote: bool,
    /// POSIX shell for host sessions (default `/bin/sh`; on Windows Git for Windows' `sh.exe`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_shell: Option<String>,
    /// Optional OCI runtime (e.g. `runsc` for gVisor, `sysbox-runc`, `kata`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_runtime: Option<String>,
    #[serde(default = "default_image")]
    pub default_image: String,
    /// `bridge` (default) or `none` to cut network access from the sandbox.
    #[serde(default = "default_network")]
    pub default_network: String,
    /// Run the sandbox process as the host user's uid:gid (unix) so files written to rw mounts
    /// keep the right owner.
    #[serde(default = "default_true")]
    pub run_as_host_user: bool,
    #[serde(default = "default_memory")]
    pub memory_limit: String,
    #[serde(default = "default_cpus")]
    pub cpu_limit: String,
    #[serde(default = "default_pids")]
    pub pids_limit: u32,
    /// Host directories under which bind mounts are allowed. Empty = any path for local
    /// requests; remote (mobile) requests always require a match.
    #[serde(default)]
    pub allowed_mount_roots: Vec<String>,
    #[serde(default)]
    pub default_approval: ApprovalMode,
    #[serde(default = "default_max_steps")]
    pub max_steps: u32,
    #[serde(default = "default_cmd_timeout")]
    pub command_timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_extra: Option<String>,
    /// Devices (e.g. phones) allowed to drive this peer's agents over P2P.
    #[serde(default)]
    pub paired_devices: Vec<PairedDevice>,
    /// Keeps this computer from suspending while agents or paired devices need it.
    #[serde(default)]
    pub keep_awake: super::keep_awake::KeepAwakeConfig,
    /// Remote peers (e.g. the user's desktop) this peer can drive.
    #[serde(default)]
    pub remotes: Vec<RemotePeer>,
    /// Use the lobby's relay so that paired devices reach each other from different networks.
    #[serde(default = "default_true")]
    pub lobby_relay: bool,
    /// More libp2p circuit relays for the device link (`/ip4/…/tcp/…/p2p/<relay id>`), used when the
    /// devices cannot reach each other directly.
    #[serde(default)]
    pub relay_addrs: Vec<String>,
    #[serde(default)]
    pub speech: SpeechConfig,
    /// Camera vision: object detection, OCR and image questions.
    #[serde(default)]
    pub vision: VisionConfig,
    /// Where camera, voice and text may be processed, and what this peer offers to others.
    #[serde(default)]
    pub inference: super::policy::InferencePolicy,
    /// MCP servers offered to agent sessions.
    #[serde(default)]
    pub mcp_servers: Vec<super::mcp::McpServerConfig>,
    /// Multi-model mode: named task-type → model configurations sessions can run with.
    #[serde(default)]
    pub multi_model_profiles: Vec<super::multi_model::MultiModelProfile>,
    /// Peer-wide skills folder (default `<data dir>/skills`), mounted read-only at `/skills`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<String>,
}

impl AgentHarnessConfig {
    pub fn effective_skills_dir(&self) -> PathBuf {
        self.skills_dir
            .as_ref()
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir().join("skills"))
    }

    pub fn model_profile(&self, id: &str) -> Result<super::multi_model::MultiModelProfile, String> {
        let found = self.multi_model_profiles.iter().find(|p| p.id == id).cloned();
        found.ok_or_else(|| format!("unknown multi-model profile '{id}'"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub device_id: String,
    pub name: String,
    /// Hex shared secret used for HMAC request signing.
    pub secret: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<u64>,
    /// Set on first use; codes that are never claimed expire.
    #[serde(default)]
    pub claimed: bool,
    /// Device-link identity bound on first use; later calls must come from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_peer_id: Option<String>,
    /// Set by the owner on this computer: lets the device approve changes that reach beyond a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_pin: Option<super::approval::ApprovalPin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePeer {
    pub remote_id: String,
    pub name: String,
    /// mtrxAI peer id of the remote (desktop) peer (informational).
    #[serde(default)]
    pub peer_id: String,
    /// Device-link libp2p identity of the remote peer.
    pub link_peer_id: String,
    /// Dialable device-link addresses (refreshed from identify after each contact).
    #[serde(default)]
    pub addrs: Vec<String>,
    pub device_id: String,
    pub secret: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpeechEndpoint {
    /// OpenAI-compatible base URL (e.g. `http://127.0.0.1:8000` for speaches / LocalAI /
    /// Kokoro-FastAPI / whisper.cpp server with `--inference-path /v1/audio/transcriptions`).
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// TTS only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

impl SpeechEndpoint {
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeechConfig {
    #[serde(default)]
    pub stt: SpeechEndpoint,
    #[serde(default)]
    pub tts: SpeechEndpoint,
    /// Serve STT/TTS to any member of the same swarm (paired devices are always served).
    #[serde(default)]
    pub share_with_swarm: bool,
    /// Swarm peers (`{peer_id, swarm_id}`) that share speech services — like LLMs, speech is
    /// inference and may come from the mesh.
    #[serde(default)]
    pub remote_peers: Vec<SpeechPeer>,
    /// Fall back to paired remotes (e.g. the desktop) when no local backend is configured.
    #[serde(default = "default_true")]
    pub use_paired_remotes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl Default for SpeechConfig {
    fn default() -> Self {
        serde_json::from_str("{}").expect("defaults")
    }
}

/// Camera vision engines (see `super::vision`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionConfig {
    /// Run the built-in ONNX engines (detection + OCR) on this peer. On devices without a
    /// supported ONNX Runtime (e.g. Android) requests go to paired peers instead.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Download ONNX Runtime and the models on first use (pinned URLs, SHA-256 checked).
    #[serde(default = "default_true")]
    pub auto_download: bool,
    /// Folder for the runtime and models (default `<data dir>/vision`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_dir: Option<String>,
    /// Use this ONNX Runtime library instead of downloading one (`ORT_DYLIB_PATH` also works).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ort_library: Option<String>,
    /// Detection model id from the catalog.
    #[serde(default = "default_detect_model")]
    pub detect_model: String,
    /// OCR model id from the catalog.
    #[serde(default = "default_ocr_model")]
    pub ocr_model: String,
    /// Minimum detection confidence.
    #[serde(default = "default_score_threshold")]
    pub score_threshold: f32,
    /// CPU threads per inference (0 = ONNX Runtime default).
    #[serde(default)]
    pub threads: usize,
    /// Hardware for the built-in engines: `auto` (GPU when there is one, else CPU), `cpu`,
    /// `cuda`, `directml`, `coreml`, or `rocm` / `migraphx` / `openvino` with a matching
    /// `ort_library`. Falls back to the CPU when the GPU cannot be used.
    #[serde(default = "default_accelerator")]
    pub accelerator: String,
    /// GPU index for CUDA / DirectML / ROCm when there are several.
    #[serde(default)]
    pub gpu_device: u32,
    /// External server implementing the same `/detect` and `/ocr` JSON contract (takes
    /// precedence over the built-in engines when set).
    #[serde(default)]
    pub endpoint: VisionEndpoint,
    /// Chat model for questions about images (must accept images); auto-picked when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_model: Option<String>,
    /// Chat model for questions about recognized text only; auto-picked when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_model: Option<String>,
    /// Fall back to paired remotes (e.g. the desktop) when this peer cannot serve a request.
    #[serde(default = "default_true")]
    pub use_paired_remotes: bool,
    /// `remote_id` of the paired remote that handles every camera request of this device, with no
    /// fallback. Empty: this peer first, then any paired remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_on_remote: Option<String>,
}

impl Default for VisionConfig {
    fn default() -> Self {
        serde_json::from_str("{}").expect("defaults")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VisionEndpoint {
    /// Base URL; the peer calls `<url>/detect` and `<url>/ocr`.
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

impl VisionEndpoint {
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty()
    }
}

fn default_detect_model() -> String {
    "rfdetr-nano-int8".to_string()
}
fn default_ocr_model() -> String {
    "ppocrv5-mobile-en".to_string()
}
fn default_accelerator() -> String {
    "auto".to_string()
}
fn default_score_threshold() -> f32 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeechPeer {
    pub peer_id: String,
    pub swarm_id: String,
}

fn default_true() -> bool {
    true
}
fn default_docker_bin() -> String {
    std::env::var("MTRXAI_AGENT_DOCKER_BIN").unwrap_or_else(|_| "docker".to_string())
}
fn settings_version() -> u32 {
    SETTINGS_VERSION
}
fn default_image() -> String {
    std::env::var("MTRXAI_AGENT_IMAGE").unwrap_or_else(|_| DEFAULT_SANDBOX_IMAGE.to_string())
}
fn default_network() -> String {
    "bridge".to_string()
}
fn default_memory() -> String {
    "4g".to_string()
}
fn default_cpus() -> String {
    "2".to_string()
}
fn default_pids() -> u32 {
    512
}
fn default_max_steps() -> u32 {
    40
}
fn default_cmd_timeout() -> u64 {
    300
}

impl Default for AgentHarnessConfig {
    fn default() -> Self {
        serde_json::from_str("{}").expect("defaults")
    }
}

/// Directory holding `client_config.json`; harness state lives next to it.
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MTRXAI_AGENT_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let cfg = PathBuf::from(crate::client_config::client_config_path());
    match cfg.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

pub fn config_path() -> PathBuf {
    data_dir().join("agent_harness.json")
}

pub fn sessions_dir() -> PathBuf {
    data_dir().join("agent_sessions")
}

/// What single agents remember, one file each.
pub fn memory_dir() -> PathBuf {
    data_dir().join("agent_memory")
}

/// Files of this peer that agents must never see, wherever they are. Most of them live in
/// [`data_dir`], which is closed as a whole when it is a folder of its own.
pub fn secret_files() -> Vec<PathBuf> {
    let client = PathBuf::from(crate::client_config::client_config_path());
    let beside_client = ["peer_config.json", "sealed_cell_pins.json"].map(|f| client.with_file_name(f));
    let mut out = vec![config_path(), sessions_dir(), memory_dir(), data_dir().join("agent_schedules.json"), data_dir().join("agent_projects.json"), data_dir().join("agent_link.key")];
    out.extend(beside_client);
    out.push(client);
    out.push(PathBuf::from(crate::tx_db::TX_DB_PATH));
    out
}

/// Folder for agent files on this computer: scratch folders of host sessions started without a
/// folder and, where containers do not exist (phones), every folder agents may use.
pub fn workspaces_dir() -> PathBuf {
    data_dir().join("agent_workspaces")
}

pub fn load() -> AgentHarnessConfig {
    match std::fs::read_to_string(config_path()) {
        Ok(s) => parse(&s).unwrap_or_else(|e| {
            eprintln!("⚠️  agent_harness.json is invalid ({e}); using defaults");
            AgentHarnessConfig::default()
        }),
        Err(_) => AgentHarnessConfig::default(),
    }
}

fn parse(s: &str) -> serde_json::Result<AgentHarnessConfig> {
    let raw: serde_json::Value = serde_json::from_str(s)?;
    let has_policy = raw.get("inference").is_some();
    let old_defaults = raw.get("settings_version").is_none();
    let mut cfg: AgentHarnessConfig = serde_json::from_value(raw)?;
    if !has_policy {
        super::policy::migrate(&mut cfg);
    }
    // Every saved file holds the default image of its time, chosen by nobody.
    if old_defaults && cfg.default_image == FORMER_DEFAULT_IMAGE {
        cfg.default_image = default_image();
    }
    Ok(cfg)
}

pub fn save(cfg: &AgentHarnessConfig) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cfg)?)?;
    restrict_permissions(&tmp);
    std::fs::rename(tmp, path)
}

#[cfg(unix)]
fn restrict_permissions(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &std::path::Path) {}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let cfg = AgentHarnessConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.default_approval, ApprovalMode::AskWrites);
        assert!(cfg.allowed_mount_roots.is_empty());
        assert!(cfg.paired_devices.is_empty());
        assert!(!cfg.speech.share_with_swarm);
        assert!(cfg.speech.use_paired_remotes);
        assert!(cfg.vision.enabled && cfg.vision.use_paired_remotes);
        assert!(!cfg.vision.endpoint.is_configured());
        assert_eq!(cfg.vision.detect_model, "rfdetr-nano-int8");
    }

    #[test]
    fn older_files_get_a_policy_once() {
        let old = r#"{"speech": {"stt": {"url": "https://api.openai.com/v1"}}}"#;
        let cfg = parse(old).unwrap();
        assert!(cfg.inference.voice.cloud && !cfg.inference.camera.cloud);
        // A saved choice is never overridden.
        let saved = r#"{"speech": {"stt": {"url": "https://api.openai.com/v1"}}, "inference": {}}"#;
        assert!(!parse(saved).unwrap().inference.voice.cloud);
    }

    #[test]
    fn the_former_default_image_is_replaced_once() {
        let image = |s: &str| parse(s).unwrap().default_image;
        assert_eq!(image(r#"{"default_image": "node:22-bookworm"}"#), DEFAULT_SANDBOX_IMAGE);
        assert_eq!(image(r#"{"default_image": "python:3.12"}"#), "python:3.12");
        // Chosen later on purpose.
        let mut cfg = AgentHarnessConfig::default();
        cfg.default_image = FORMER_DEFAULT_IMAGE.into();
        assert_eq!(image(&serde_json::to_string(&cfg).unwrap()), FORMER_DEFAULT_IMAGE);
    }

    #[test]
    fn approval_mode_serde() {
        let m: ApprovalMode = serde_json::from_str("\"read_only\"").unwrap();
        assert_eq!(m, ApprovalMode::ReadOnly);
    }
}
