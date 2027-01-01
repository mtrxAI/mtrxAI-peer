//! Editing the harness settings: the update request shared by the settings page (`PUT
//! /api/client/agent/config`) and the agents' own configuration tools (see [`super::self_config`]),
//! and the view of the settings without secrets.

use super::config::{AgentHarnessConfig, ApprovalMode, SpeechConfig, VisionConfig};
use super::policy::InferencePolicy;
use super::vision;
use serde::Deserialize;
use serde_json::{json, Value};

/// What replaces a stored secret in every view of the settings.
pub const REDACTED: &str = "********";

/// Settings as JSON, without pairing secrets and API keys.
pub fn redacted_config(cfg: &AgentHarnessConfig) -> Value {
    let mut v = serde_json::to_value(cfg).unwrap_or(Value::Null);
    if let Some(devs) = v.get_mut("paired_devices").and_then(|d| d.as_array_mut()) {
        for d in devs {
            if let Some(o) = d.as_object_mut() {
                o.remove("secret");
                o.remove("approval_pin");
            }
        }
    }
    if let Some(rs) = v.get_mut("remotes").and_then(|d| d.as_array_mut()) {
        for r in rs {
            r.as_object_mut().map(|o| o.remove("secret"));
        }
    }
    for k in ["/speech/stt", "/speech/tts", "/vision/endpoint"] {
        if let Some(ep) = v.pointer_mut(k).and_then(|e| e.as_object_mut()) {
            if ep.get("api_key").map(|k| !k.is_null()).unwrap_or(false) {
                ep.insert("api_key".into(), json!(REDACTED));
            }
        }
    }
    v
}

/// Editable settings (pairings/remotes are managed through their own endpoints).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ConfigUpdate {
    pub enabled: Option<bool>,
    pub self_configuration: Option<bool>,
    pub preference_embeddings: Option<bool>,
    pub docker_bin: Option<String>,
    pub docker_runtime: Option<String>,
    pub container_engine: Option<super::runtime::Engine>,
    pub default_execution: Option<super::runtime::ExecutionMode>,
    pub protect_computer: Option<bool>,
    pub git_repositories: Option<Vec<String>>,
    pub allow_host_for_remote: Option<bool>,
    pub host_shell: Option<String>,
    pub default_image: Option<String>,
    pub default_network: Option<String>,
    pub run_as_host_user: Option<bool>,
    pub memory_limit: Option<String>,
    pub cpu_limit: Option<String>,
    pub pids_limit: Option<u32>,
    pub allowed_mount_roots: Option<Vec<String>>,
    pub default_approval: Option<ApprovalMode>,
    pub max_steps: Option<u32>,
    pub command_timeout_secs: Option<u64>,
    pub default_model: Option<String>,
    pub system_prompt_extra: Option<String>,
    pub speech: Option<SpeechConfig>,
    pub vision: Option<VisionConfig>,
    pub inference: Option<InferencePolicy>,
    pub mcp_servers: Option<Vec<super::mcp::McpServerConfig>>,
    pub skills_dir: Option<String>,
    pub lobby_relay: Option<bool>,
    pub relay_addrs: Option<Vec<String>>,
    pub keep_awake: Option<super::keep_awake::KeepAwakeConfig>,
    pub multi_model_profiles: Option<Vec<super::multi_model::MultiModelProfile>>,
}

/// Validate `u` and apply it to `cfg` (which may be left half changed on error).
pub fn apply(cfg: &mut AgentHarnessConfig, u: ConfigUpdate) -> Result<(), String> {
    if let Some(v) = u.enabled {
        cfg.enabled = v;
    }
    if let Some(v) = u.self_configuration {
        cfg.self_configuration = v;
    }
    if let Some(v) = u.preference_embeddings {
        cfg.preference_embeddings = v;
    }
    if let Some(v) = u.docker_bin.filter(|s| !s.trim().is_empty()) {
        // Quotes are common when a path is copied from Explorer or `where.exe`.
        let v = v.trim().trim_matches('"').trim().to_string();
        let looks_like_path = v.contains('/') || v.contains('\\');
        if looks_like_path && !std::path::Path::new(&v).is_file() {
            return Err(format!("container runtime '{v}' does not exist"));
        }
        cfg.docker_bin = v;
    }
    if let Some(v) = u.container_engine {
        cfg.container_engine = v;
    }
    if let Some(v) = u.default_execution {
        cfg.default_execution = v;
    }
    if let Some(v) = u.protect_computer {
        cfg.protect_computer = v;
    }
    if let Some(v) = u.git_repositories {
        let list = v.iter().filter(|r| !r.trim().is_empty()).map(|r| super::git_access::parse_entry(r));
        cfg.git_repositories = list.collect::<Result<_, _>>()?;
        cfg.git_repositories.sort();
        cfg.git_repositories.dedup();
    }
    if let Some(v) = u.allow_host_for_remote {
        cfg.allow_host_for_remote = v;
    }
    if let Some(v) = u.host_shell {
        cfg.host_shell = Some(v.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = u.docker_runtime {
        cfg.docker_runtime = Some(v.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = u.default_image.filter(|s| !s.trim().is_empty()) {
        cfg.default_image = v.trim().to_string();
    }
    if let Some(v) = u.default_network {
        if !matches!(v.as_str(), "bridge" | "none") {
            return Err("default_network must be 'bridge' or 'none'".into());
        }
        cfg.default_network = v;
    }
    if let Some(v) = u.run_as_host_user {
        cfg.run_as_host_user = v;
    }
    if let Some(v) = u.memory_limit.filter(|s| !s.trim().is_empty()) {
        cfg.memory_limit = v.trim().to_string();
    }
    if let Some(v) = u.cpu_limit.filter(|s| !s.trim().is_empty()) {
        cfg.cpu_limit = v.trim().to_string();
    }
    if let Some(v) = u.pids_limit {
        cfg.pids_limit = v.max(16);
    }
    if let Some(roots) = u.allowed_mount_roots {
        let mut clean = Vec::new();
        for r in roots.into_iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()) {
            let native = super::mounts::native_path(&r);
            let p = std::path::Path::new(&native);
            if !p.is_absolute() {
                return Err(super::mounts::not_absolute(&r));
            }
            let canon = std::fs::canonicalize(p)
                .map_err(|e| format!("mount root '{r}' is not accessible: {e}"))?;
            clean.push(canon.to_string_lossy().to_string());
        }
        cfg.allowed_mount_roots = clean;
    }
    if let Some(v) = u.default_approval {
        cfg.default_approval = v;
    }
    if let Some(v) = u.max_steps {
        cfg.max_steps = v.clamp(1, 500);
    }
    if let Some(v) = u.command_timeout_secs {
        cfg.command_timeout_secs = v.clamp(5, 3600);
    }
    if let Some(v) = u.default_model {
        cfg.default_model = Some(v.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = u.system_prompt_extra {
        cfg.system_prompt_extra = Some(v).filter(|s| !s.trim().is_empty());
    }
    if let Some(mut sp) = u.speech {
        // Keep stored API keys when the UI sends back the redacted placeholder.
        for (new, old) in [(&mut sp.stt, &cfg.speech.stt), (&mut sp.tts, &cfg.speech.tts)] {
            if new.api_key.as_deref() == Some(REDACTED) {
                new.api_key = old.api_key.clone();
            }
        }
        cfg.speech = sp;
    }
    if let Some(mut vi) = u.vision {
        if vi.endpoint.api_key.as_deref() == Some(REDACTED) {
            vi.endpoint.api_key = cfg.vision.endpoint.api_key.clone();
        }
        vi.score_threshold = vi.score_threshold.clamp(0.05, 0.99);
        vi.threads = vi.threads.min(64);
        let vdir = vision::catalog::vision_dir(&vi);
        if vision::catalog::detect_model(&vdir, &vi.detect_model).is_none() {
            return Err(format!("unknown detection model '{}'", vi.detect_model));
        }
        vi.accelerator = vi.accelerator.trim().to_lowercase();
        if !vision::accel::valid(&vi.accelerator) {
            return Err(format!(
                "unknown accelerator '{}' (one of {})",
                vi.accelerator,
                vision::accel::CHOICES.join(", ")
            ));
        }
        vi.gpu_device = vi.gpu_device.min(64);
        if vision::catalog::ocr_model(&vdir, &vi.ocr_model).is_none() {
            return Err(format!("unknown OCR model '{}'", vi.ocr_model));
        }
        for m in [&mut vi.chat_model, &mut vi.text_model] {
            *m = m.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        }
        // Forget a device that is no longer paired.
        vi.run_on_remote = vi.run_on_remote.filter(|id| cfg.remotes.iter().any(|r| &r.remote_id == id));
        cfg.vision = vi;
    }
    if let Some(inf) = u.inference {
        cfg.inference = inf;
    }
    if let Some(servers) = u.mcp_servers {
        let mut names = std::collections::HashSet::new();
        for sc in &servers {
            super::mcp::validate_config(sc)?;
            if !names.insert(sc.name.clone()) {
                return Err(format!("duplicate MCP server name '{}'", sc.name));
            }
        }
        cfg.mcp_servers = servers;
    }
    if let Some(mut profiles) = u.multi_model_profiles {
        super::multi_model::validate_profiles(&mut profiles)?;
        cfg.multi_model_profiles = profiles;
    }
    if let Some(mut k) = u.keep_awake {
        k.idle_minutes = k.idle_minutes.clamp(5, super::keep_awake::MAX_HOLD_MINUTES);
        cfg.keep_awake = k;
    }
    if let Some(d) = u.skills_dir {
        cfg.skills_dir = Some(d.trim().to_string()).filter(|d| !d.is_empty());
    }
    if let Some(v) = u.lobby_relay {
        cfg.lobby_relay = v;
    }
    if let Some(r) = u.relay_addrs {
        for a in &r {
            if a.parse::<libp2p::Multiaddr>().is_err() {
                return Err(format!("relay address '{a}' is not a valid multiaddr"));
            }
        }
        cfg.relay_addrs = r.into_iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    }
    Ok(())
}
