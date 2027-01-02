//! Coding-agent harness: chat sessions whose tools (read/write/edit files, grep, shell) run in a
//! dedicated Docker sandbox with user-selected bind mounts. Models are reached through this peer's
//! own OpenAI-compatible endpoint, so local backends and remote mesh peers both work.
//!
//! Sessions can be driven from the local UI or, over the swarm P2P transport, from a paired
//! device (e.g. the Android app) — see [`remote`]. Voice input/output lives in [`speech`].

pub mod api;
pub mod approval;
pub mod config;
pub mod context;
mod context_fit;
pub mod keep_awake;
pub mod link;
pub mod chat_mcp;
pub mod mcp;
pub mod memory;
pub mod mounts;
pub mod multi_model;
pub mod policy;
pub mod ports;
pub mod project_sandbox;
pub mod projects;
pub mod preferences;
pub mod remote;
pub mod runtime;
pub mod git_access;
pub mod sandbox;
pub mod schedule;
pub mod self_config;
pub mod session;
pub mod settings;
pub mod speech;
pub mod todos;
pub mod tools;
pub mod uploads;
pub mod vision;

use crate::llm_proxy::ProxyState;
use config::{now_secs, AgentHarnessConfig, ApprovalMode};
use mounts::{validate_container_path, validate_mounts, MountPolicy, MountRequest};
use once_cell::sync::OnceCell;
use sandbox::{container_name_for, SandboxSpec};
use serde::Deserialize;
use serde_json::{json, Value};
use session::{Decision, EventKind, PendingApproval, Session, SessionData, SessionMeta, SessionStatus};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{oneshot, RwLock};

static HARNESS: OnceCell<Arc<AgentHarness>> = OnceCell::new();

/// Process-wide harness bound to the running peer's proxy state.
pub fn harness(state: &ProxyState) -> Arc<AgentHarness> {
    HARNESS
        .get_or_init(|| Arc::new(AgentHarness::new(state.clone())))
        .clone()
}

/// The agents' own folder on devices without containers (created, canonical); `None` elsewhere.
pub fn device_workspace() -> Result<Option<std::path::PathBuf>, String> {
    if runtime::containers_supported() {
        return Ok(None);
    }
    let dir = config::workspaces_dir();
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::canonicalize(&dir))
        .map(Some)
        .map_err(|e| format!("agent folder '{}' is not usable: {e}", dir.display()))
}

/// Sessions on devices without containers always run on the device, whatever was asked for (the
/// request may come from a project or schedule saved with a container).
fn effective_execution(wanted: runtime::ExecutionMode) -> runtime::ExecutionMode {
    if runtime::containers_supported() {
        wanted
    } else {
        runtime::ExecutionMode::Host
    }
}

/// See [`agent_sandbox::run_helper_if_requested`]: call it first thing in `main`.
pub fn run_sandbox_helper_if_requested() {
    agent_sandbox::run_helper_if_requested();
}

/// Whether sessions on this computer (not in a container) are confined under `cfg`: `None` where
/// that does not apply (phones, or switched off by the user), else what does it or why it cannot.
pub fn host_protection(cfg: &AgentHarnessConfig) -> Option<Result<agent_sandbox::Support, String>> {
    let phone = cfg!(any(target_os = "android", target_os = "ios"));
    (cfg.protect_computer && !phone).then(runtime::protection)
}

/// `cfg` as it applies to a session, which can go without the protection of this computer.
fn for_session(mut cfg: AgentHarnessConfig, unprotected: bool) -> AgentHarnessConfig {
    cfg.protect_computer &= !unprotected;
    cfg
}

/// Only the computer itself may take the protection off a session or a scheduled task.
fn may_unprotect(cfg: &AgentHarnessConfig, unprotected: bool, remote: bool) -> Result<(), String> {
    if unprotected && remote && cfg.protect_computer {
        return Err("the protection of this computer can only be switched off on the computer itself".into());
    }
    Ok(())
}

/// Fails when sessions on this computer should be confined and cannot be.
fn require_host_protection(cfg: &AgentHarnessConfig) -> Result<(), String> {
    match host_protection(cfg) {
        Some(Err(e)) => Err(format!(
            "agents cannot run directly on this computer: {e}. Use a container session, or turn off \"Protect this computer\" \
in Agent settings to run them with access to everything"
        )),
        _ => Ok(()),
    }
}

/// What commands of a host session may use: the session's folders and installed programs, but not
/// this peer's data (settings, pairings, sessions) nor its API, where approvals are given.
fn confinement(workdir: &str, mounts: &[mounts::MountSpec], peer_port: u16) -> Result<agent_sandbox::Policy, String> {
    let canonical = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let folders = |mode: mounts::MountMode| {
        mounts.iter().filter(move |m| m.mode == mode).map(|m| std::path::PathBuf::from(&m.host))
    };
    let read: Vec<_> = folders(mounts::MountMode::Ro).collect();
    let mut write: Vec<_> = folders(mounts::MountMode::Rw).collect();
    let workdir = std::path::Path::new(workdir);
    if !read.iter().chain(&write).any(|m| workdir.starts_with(m)) {
        // The scratch folder of a session without folders.
        std::fs::create_dir_all(workdir).map_err(|e| format!("working directory '{}' is not usable: {e}", workdir.display()))?;
        write.push(canonical(workdir));
    }
    std::fs::create_dir_all(config::data_dir()).map_err(|e| format!("data folder: {e}"))?;
    let data = canonical(&config::data_dir());
    let mut protected = config::secret_files().iter().map(|p| canonical(p)).collect::<Vec<_>>();
    if data.parent().is_some() {
        protected.push(data.clone());
    }
    Ok(agent_sandbox::Policy { read, write, protected, private: data.join("agent_home"), blocked_ports: vec![peer_port] })
}

fn validate_network(network: &str) -> Result<(), String> {
    if !matches!(network, "bridge" | "none") {
        return Err("network must be 'bridge' or 'none'".into());
    }
    Ok(())
}

fn default_workdir(mounts: &[mounts::MountSpec]) -> String {
    mounts.first().map_or_else(|| "/workspace".to_string(), |m| m.container.clone())
}

/// Folder of host sessions without one: shared by the sessions of a project.
fn scratch_dir(meta: &SessionMeta) -> std::path::PathBuf {
    let name = meta.project.as_ref().map_or_else(|| meta.id.clone(), |p| format!("project-{p}"));
    config::workspaces_dir().join(name)
}

fn validate_image(image: &str) -> Result<(), String> {
    if image.starts_with('-') || image.chars().any(char::is_whitespace) {
        return Err("invalid image name".into());
    }
    Ok(())
}

pub struct AgentHarness {
    pub state: ProxyState,
    pub config: RwLock<AgentHarnessConfig>,
    sessions: RwLock<HashMap<String, Arc<Session>>>,
    pub schedules: RwLock<Vec<schedule::ScheduledTask>>,
    projects: RwLock<projects::Projects>,
    pub http: reqwest::Client,
    pub(crate) nonces: tokio::sync::Mutex<HashMap<String, u64>>,
    /// Wrong approval PINs in a row, per paired device.
    pin_failures: tokio::sync::Mutex<HashMap<String, u32>>,
    keep_awake: keep_awake::KeepAwake,
    /// Last container CLI that answered (cleared when the settings change or it stops working).
    container_cli: RwLock<Option<runtime::ContainerCli>>,
    /// See [`AgentHarness::lock_container`].
    container_locks: tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Held while a new session looks for a container to share, so that two do not miss each other.
    joining: tokio::sync::Mutex<()>,
    chat_mcp: chat_mcp::ChatMcp,
}

#[derive(Debug, Deserialize, Default)]
pub struct CreateSessionRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub mounts: Vec<MountRequest>,
    /// Ports to open on this computer: `3000`, `8080:3000` or `5353/udp`.
    #[serde(default)]
    pub ports: Vec<ports::PortSpec>,
    /// Project of the user interface. Its sessions share one container: when there is one already,
    /// its folders, image, network and ports are used instead of the ones above.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub approval_mode: Option<ApprovalMode>,
    /// `container` (default from settings) or `host` (directly on this computer).
    #[serde(default)]
    pub execution: Option<runtime::ExecutionMode>,
    /// Without "Protect this computer", when the session runs on it.
    #[serde(default)]
    pub unprotected: bool,
    /// Optional first prompt.
    #[serde(default)]
    pub prompt: Option<String>,
    /// MCP server names to enable (default: those of the project, else all enabled servers).
    #[serde(default)]
    pub mcp_servers: Option<Vec<String>>,
    #[serde(skip)]
    pub schedule_id: Option<String>,
    /// Multi-model profile id: plan the work into subtasks and route each to its model.
    #[serde(default)]
    pub multi_model: Option<String>,
}

/// What answers in a session: one model, or a multi-model profile (then `model` is its fallback).
#[derive(Debug, Deserialize, Default)]
pub struct SetModelRequest {
    #[serde(default)]
    pub model: Option<String>,
    /// Profile id; empty or missing for a single model.
    #[serde(default)]
    pub multi_model: Option<String>,
}

const LLM_TIMEOUT: Duration = Duration::from_secs(900);
const MAX_TRANSCRIPT_CHARS: usize = 160_000;

/// How long to wait before asking the model again after `failures` failed answers; `None` when
/// another try is no use. A model server that crashed needs up to a minute to load again.
fn llm_retry_delay(status: u16, body: &str, failures: u32, retry_500: bool) -> Option<Duration> {
    let seconds: &[u64] = match status {
        // The peer itself says this; it stays true until the user does something.
        503 if body.contains("No LLM servers attached") => &[],
        502..=504 => &[2, 4, 8, 16, 30],
        // Often an answer that the server could not read (a malformed tool call): ask again.
        500 if retry_500 => &[1, 3],
        _ => &[],
    };
    seconds.get(failures.checked_sub(1)? as usize).copied().map(Duration::from_secs)
}

impl AgentHarness {
    pub fn new(state: ProxyState) -> Self {
        let cfg = config::load();
        let dir = config::sessions_dir();
        let mut sessions = HashMap::new();
        for mut d in session::load_all(&dir) {
            if effective_execution(d.meta.execution) != d.meta.execution {
                d.meta.execution = runtime::ExecutionMode::Host;
                d.meta.network = "host".into();
            }
            let id = d.meta.id.clone();
            sessions.insert(id, Arc::new(Session::new(d, &dir)));
        }
        Self {
            state,
            config: RwLock::new(cfg),
            sessions: RwLock::new(sessions),
            schedules: RwLock::new(schedule::load()),
            projects: RwLock::new(projects::load()),
            http: reqwest::Client::builder()
                .timeout(LLM_TIMEOUT)
                .build()
                .unwrap_or_default(),
            nonces: tokio::sync::Mutex::new(HashMap::new()),
            pin_failures: tokio::sync::Mutex::new(HashMap::new()),
            keep_awake: Default::default(),
            container_cli: RwLock::new(None),
            container_locks: Default::default(),
            joining: Default::default(),
            chat_mcp: Default::default(),
        }
    }

    pub async fn save_config(&self, cfg: AgentHarnessConfig) -> Result<(), String> {
        config::save(&cfg).map_err(|e| e.to_string())?;
        *self.config.write().await = cfg;
        *self.container_cli.write().await = None;
        Ok(())
    }

    /// Probe the configured container engine (always fresh) and remember the result.
    pub async fn detect_container_engine(&self) -> Result<runtime::Detected, String> {
        let (engine, bin) = {
            let c = self.config.read().await;
            (c.container_engine, c.docker_bin.clone())
        };
        let res = runtime::detect(engine, &bin).await;
        *self.container_cli.write().await = res.as_ref().ok().map(|d| d.cli.clone());
        res
    }

    /// Container CLI to use, detecting it on first use.
    pub async fn container_cli(&self) -> Result<runtime::ContainerCli, String> {
        if let Some(c) = self.container_cli.read().await.clone() {
            return Ok(c);
        }
        self.detect_container_engine().await.map(|d| d.cli)
    }

    /// Where a session runs when the request does not say. Without a container engine that is this
    /// computer, as long as it is protected: nothing has to be installed to use agents.
    pub fn default_execution(cfg: &AgentHarnessConfig, remote: bool, has_engine: bool) -> runtime::ExecutionMode {
        let wanted = effective_execution(cfg.default_execution);
        let fallback = !has_engine
            && matches!(host_protection(cfg), Some(Ok(_)))
            && Self::host_allowed(cfg, remote)
            && runtime::check_host_shell(cfg.host_shell.as_deref(), true).is_ok();
        if fallback {
            runtime::ExecutionMode::Host
        } else {
            wanted
        }
    }

    /// Whether a caller may start a host session.
    pub fn host_allowed(cfg: &AgentHarnessConfig, remote: bool) -> bool {
        !remote || cfg.allow_host_for_remote
    }

    /// Host folder a host session works in: the mount holding the requested container workdir,
    /// else a private scratch folder.
    fn host_workdir(meta: &SessionMeta) -> String {
        let wd = meta.workdir.trim_end_matches('/');
        let hit = meta
            .mounts
            .iter()
            .filter(|m| !m.is_builtin())
            .filter_map(|m| {
                let c = m.container.trim_end_matches('/');
                let rest = if wd == c {
                    Some("")
                } else {
                    wd.strip_prefix(c).and_then(|r| r.strip_prefix('/'))
                }?;
                Some((c.len(), m, rest))
            })
            .max_by_key(|(len, _, _)| *len);
        match hit {
            Some((_, m, "")) => m.host.clone(),
            Some((_, m, rest)) => std::path::Path::new(&m.host)
                .join(rest.replace('/', std::path::MAIN_SEPARATOR_STR))
                .to_string_lossy()
                .to_string(),
            None => scratch_dir(meta).to_string_lossy().to_string(),
        }
    }

    /// Base URL of this peer's own HTTP server (UI API + OpenAI-compatible proxy).
    pub fn local_base_url(&self) -> String {
        let bind = self.state.proxy_bind.trim();
        let host = match bind {
            "" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1".to_string(),
            h if h.contains(':') && !h.starts_with('[') => format!("[{h}]"),
            h => h.to_string(),
        };
        format!("http://{host}:{}", self.state.proxy_port)
    }

    pub async fn local_proxy_token(&self) -> Option<String> {
        crate::security::local_auth::local_proxy_token()
            .or(self.state.client_config.read().await.proxy_token.clone())
    }

    pub async fn sandbox_spec(&self, meta: &SessionMeta) -> Result<SandboxSpec, String> {
        let backend = match meta.execution {
            runtime::ExecutionMode::Host => {
                let cfg = for_session(self.config.read().await.clone(), meta.unprotected);
                if !Self::host_allowed(&cfg, meta.origin_device.is_some()) {
                    return Err("running agents directly on this computer is not allowed for paired devices \
(enable it in Agent settings on the desktop)"
                        .into());
                }
                require_host_protection(&cfg)?;
                sandbox::Backend::Host(runtime::ready_host_shell(cfg.host_shell.as_deref(), host_protection(&cfg).is_some()).await?)
            }
            runtime::ExecutionMode::Container => sandbox::Backend::Container(self.container_cli().await?),
        };
        let workspace = device_workspace()?;
        let cfg = for_session(self.config.read().await.clone(), meta.unprotected);
        let mut mounts = meta.mounts.clone();
        let skills = cfg.effective_skills_dir();
        if skills.is_dir() && !mounts.iter().any(|m| m.container == context::SKILLS_MOUNT) {
            if let Ok(canon) = std::fs::canonicalize(&skills) {
                mounts.push(mounts::MountSpec {
                    host: canon.to_string_lossy().to_string(),
                    container: context::SKILLS_MOUNT.to_string(),
                    mode: mounts::MountMode::Ro,
                });
            }
        }
        if matches!(backend, sandbox::Backend::Host(_)) {
            let dir = uploads::session_dir(&meta.id);
            std::fs::create_dir_all(&dir).map_err(|e| format!("folder for attached files: {e}"))?;
            mounts.push(mounts::MountSpec {
                host: uploads::host_dir(&meta.id),
                container: uploads::CONTAINER_DIR.to_string(),
                mode: mounts::MountMode::Ro,
            });
        }
        let workdir = match backend {
            sandbox::Backend::Host(_) => Self::host_workdir(meta),
            sandbox::Backend::Container(_) => meta.workdir.clone(),
        };
        let confine = match &backend {
            sandbox::Backend::Host(shell) if host_protection(&cfg).is_some() => {
                let mut policy = confinement(&workdir, &mounts, self.state.proxy_port)?;
                // The downloaded shell sits inside the peer's own data.
                policy.read.extend(shell.extra_path.iter().filter(|p| p.starts_with(config::data_dir())).cloned());
                Some(policy)
            }
            _ => None,
        };
        Ok(SandboxSpec {
            confine,
            env: Vec::new(),
            backend,
            runtime: cfg.docker_runtime.clone(),
            container_name: meta.container.clone(),
            session_id: meta.id.clone(),
            image: meta.image.clone(),
            saved_image: meta.saved_image.clone(),
            network: meta.network.clone(),
            ports: meta.ports.clone(),
            mounts,
            workdir,
            memory: cfg.memory_limit.clone(),
            cpus: cfg.cpu_limit.clone(),
            pids_limit: cfg.pids_limit,
            run_as_host_user: cfg.run_as_host_user,
            workspace,
        })
    }

    pub async fn list_sessions(&self) -> Vec<SessionMeta> {
        let sessions: Vec<Arc<Session>> = self.sessions.read().await.values().cloned().collect();
        let mut out = Vec::with_capacity(sessions.len());
        for s in sessions {
            out.push(s.meta().await);
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        out
    }

    pub async fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.read().await.get(id).cloned()
    }

    pub async fn create_session(
        self: &Arc<Self>,
        req: CreateSessionRequest,
        remote_device: Option<String>,
    ) -> Result<SessionMeta, String> {
        let cfg = self.config.read().await.clone();
        if !cfg.enabled {
            return Err("the agent harness is disabled on this peer".into());
        }
        may_unprotect(&cfg, req.unprotected, remote_device.is_some())?;
        let cfg = for_session(cfg, req.unprotected);
        let model = req
            .model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .or(cfg.default_model.clone())
            .ok_or("model is required")?;
        let multi_model = match req.multi_model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            Some(pid) => Some(cfg.model_profile(pid)?),
            None => None,
        };
        let project = project_sandbox::validate_project(req.project.as_deref())?;
        // Decided here and not by the caller: a scheduled task follows its project as it is when it runs.
        let mcp_servers = match (&req.mcp_servers, &project) {
            (None, Some(p)) => self.projects.read().await.mcp_servers_of(p),
            (asked, _) => asked.clone(),
        };
        let workspace = device_workspace()?;
        let execution = match req.execution {
            Some(e) => effective_execution(e),
            None => Self::default_execution(&cfg, remote_device.is_some(), self.container_cli().await.is_ok()),
        };
        if execution == runtime::ExecutionMode::Host {
            if !Self::host_allowed(&cfg, remote_device.is_some()) {
                return Err("this peer does not let paired devices run agents directly on the computer; \
use a container session or enable it in Agent settings on the desktop"
                    .into());
            }
            require_host_protection(&cfg)?;
            runtime::check_host_shell(cfg.host_shell.as_deref(), host_protection(&cfg).is_some())?;
        }
        let joining = self.joining.lock().await;
        let existing = match execution {
            runtime::ExecutionMode::Container => self.in_project(project.as_deref()).await,
            runtime::ExecutionMode::Host => None,
        };
        let mounts = if existing.is_some() {
            Vec::new()
        } else {
            validate_mounts(
                &req.mounts,
                &MountPolicy {
                    allowed_roots: &cfg.allowed_mount_roots,
                    remote: remote_device.is_some(),
                    workspace: workspace.as_deref(),
                },
            )?
        };
        let workdir = match req.workdir.as_deref().filter(|w| !w.trim().is_empty()) {
            Some(w) => validate_container_path(w)?,
            None => default_workdir(&mounts),
        };
        let network = match execution {
            // Host sessions share the computer's network; there is nothing to cut.
            runtime::ExecutionMode::Host => "host".to_string(),
            runtime::ExecutionMode::Container => {
                let n = req
                    .network
                    .clone()
                    .filter(|n| n != "host")
                    .unwrap_or_else(|| cfg.default_network.clone());
                validate_network(&n)?;
                n
            }
        };
        let image = req
            .image
            .clone()
            .filter(|i| !i.trim().is_empty())
            .unwrap_or_else(|| cfg.default_image.clone());
        validate_image(&image)?;
        let id = uuid::Uuid::new_v4().to_string();
        let title = req
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| req.prompt.as_ref().map(|p| p.chars().take(60).collect()))
            .unwrap_or_else(|| "New agent session".to_string());
        let now = now_secs();
        let mut meta = SessionMeta {
            container: container_name_for(&id),
            id: id.clone(),
            title,
            model,
            image,
            saved_image: None,
            network,
            mounts,
            ports: req.ports.clone(),
            project,
            workdir,
            execution,
            unprotected: req.unprotected && execution == runtime::ExecutionMode::Host,
            approval_mode: req.approval_mode.clone().unwrap_or(cfg.default_approval.clone()),
            created_at: now,
            updated_at: now,
            status: SessionStatus::Idle,
            last_error: None,
            origin_device: remote_device,
            tool_calls: 0,
            mcp_servers,
            schedule_id: req.schedule_id.clone(),
            todos: Vec::new(),
            multi_model,
        };
        let shared = match existing {
            Some(s) => Some(s),
            None => self.on_same_folders(&meta).await,
        };
        let mut container = None;
        let mut has_ports = Vec::new();
        if let Some(s) = shared {
            // Its settings do not change until this session is listed with them.
            container = Some(self.lock_container(&s.meta().await.container).await);
            let with = s.meta().await;
            if let Some(device) = &meta.origin_device {
                self.device_may_join(device, &with, &cfg.allowed_mount_roots).await?;
            }
            meta.adopt_sandbox(&with);
            if req.workdir.is_none() {
                meta.workdir = with.workdir.clone();
            }
            has_ports = with.ports;
        }
        self.check_ports(&cfg, &meta, &has_ports).await?;
        let session = Arc::new(Session::new(
            SessionData::new(meta.clone()),
            &config::sessions_dir(),
        ));
        session.persist().await;
        self.sessions.write().await.insert(id.clone(), session);
        drop((container, joining));
        if let Some(prompt) = req.prompt.filter(|p| !p.trim().is_empty()) {
            self.send_message(&id, prompt, false, Vec::new()).await?;
        }
        Ok(self.get(&id).await.ok_or("session vanished")?.meta().await)
    }

    pub async fn send_message(
        self: &Arc<Self>,
        id: &str,
        text: String,
        via_voice: bool,
        attachments: Vec<uploads::Attachment>,
    ) -> Result<(), String> {
        let session = self.get(id).await.ok_or("session not found")?;
        if text.trim().is_empty() && attachments.is_empty() {
            return Err("message is empty".into());
        }
        let attachments = uploads::check(&uploads::session_dir(id), attachments)?;
        {
            let mut d = session.data.lock().await;
            let dir = uploads::visible_dir(id, d.meta.execution == runtime::ExecutionMode::Host);
            d.messages.push(uploads::user_message(&text, &attachments, &dir));
        }
        session.refused_repositories.lock().await.clear();
        session.emit(EventKind::UserMessage { text, via_voice, attachments }).await;
        let mut task = session.task.lock().await;
        let running = task.as_ref().map(|h| !h.is_finished()).unwrap_or(false);
        if !running {
            session.retire_todos().await;
            let me = self.clone();
            let s = session.clone();
            *task = Some(me.spawn_run(s));
        }
        Ok(())
    }

    /// Not an async block in `send_message`: a run can start sessions itself, and the compiler
    /// cannot see through that cycle.
    fn spawn_run(self: Arc<Self>, session: Arc<Session>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(self.run_loop(session))
    }

    pub async fn cancel(&self, id: &str) -> Result<(), String> {
        let session = self.get(id).await.ok_or("session not found")?;
        if let Some(h) = session.task.lock().await.take() {
            h.abort();
            // Until it is really over, it could still change the session after this.
            let _ = h.await;
        }
        for (call_id, pending) in session.approvals.lock().await.drain() {
            let _ = pending.tx.send(Decision::default());
            session.emit(EventKind::ApprovalResolved { call_id, approved: false, by_device: None }).await;
        }
        session::repair_tool_messages(&mut session.data.lock().await.messages);
        let open_plan = {
            let mut d = session.data.lock().await;
            d.plans.last_mut().and_then(|p| {
                let open = matches!(
                    p.status,
                    multi_model::TaskStatus::Running | multi_model::TaskStatus::Planning | multi_model::TaskStatus::Pending
                );
                open.then(|| {
                    p.close_open(multi_model::TaskStatus::Cancelled, multi_model::TaskStatus::Cancelled);
                    p.roll_up();
                    p.clone()
                })
            })
        };
        if let Some(root) = open_plan {
            session.emit(EventKind::Plan { root }).await;
        }
        // Drop MCP connections (stdio servers are killed with their `docker exec`).
        *session.runtime.lock().await = None;
        session.emit(EventKind::Error { message: "Cancelled by user".into() }).await;
        session.set_status(SessionStatus::Idle).await;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<(), String> {
        let _ = self.cancel(id).await;
        let session = self.sessions.write().await.remove(id).ok_or("session not found")?;
        let meta = session.meta().await;
        if meta.execution == runtime::ExecutionMode::Container {
            self.leave_container(&meta).await;
        } else {
            // Scratch folder of host sessions started without a folder (if any).
            let scratch = scratch_dir(&meta);
            let used = self.list_sessions().await.iter().any(|m| m.execution == runtime::ExecutionMode::Host && scratch_dir(m) == scratch);
            if !used {
                let _ = tokio::fs::remove_dir_all(scratch).await;
            }
        }
        let _ = tokio::fs::remove_dir_all(uploads::session_dir(&meta.id)).await;
        session.delete_file().await;
        self.forget_agent(memory::agent_id(&meta)).await;
        self.forget_member(id).await;
        Ok(())
    }

    /// Put a session that runs on this computer under its protection, or take it off. Refused while
    /// it works, since commands already running would keep what they had.
    pub async fn set_protection(&self, id: &str, protected: bool) -> Result<SessionMeta, String> {
        let session = self.get(id).await.ok_or("session not found")?;
        let old = session.meta().await;
        if old.execution != runtime::ExecutionMode::Host {
            return Err("this session runs in a container".into());
        }
        if session.task.lock().await.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err("the agent is working: stop it first".into());
        }
        let new = SessionMeta { unprotected: !protected, ..old.clone() };
        let cfg = for_session(self.config.read().await.clone(), new.unprotected);
        require_host_protection(&cfg)?;
        self.check_ports(&cfg, &new, &old.ports).await?;
        self.apply_session(&session, &old, &new).await?;
        Ok(session.meta().await)
    }

    /// Choose what answers in a session from now on; the conversation stays. Also while it works: the
    /// next model step then uses the new model, while a multi-model plan already under way, and any
    /// change between the two modes, waits for the next message.
    pub async fn set_model(&self, id: &str, req: SetModelRequest) -> Result<SessionMeta, String> {
        let session = self.get(id).await.ok_or("session not found")?;
        let filled = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let model = filled(req.model);
        let profile = match filled(req.multi_model) {
            Some(pid) => Some(self.config.read().await.model_profile(&pid)?),
            None if model.is_none() => return Err("choose a model or a multi-model profile".into()),
            None => None,
        };
        if let Some(m) = &model {
            self.check_model(m).await?;
        }
        // Only these two fields, under the lock: a working agent may be changing others.
        let (meta, changed) = {
            let mut d = session.data.lock().await;
            let old = d.meta.model_label();
            if let Some(m) = model {
                d.meta.model = m;
            }
            d.meta.multi_model = profile;
            (d.meta.clone(), Some(d.meta.model_label()).filter(|m| *m != old))
        };
        session.emit(EventKind::SessionUpdated { model: changed }).await;
        Ok(meta)
    }

    pub async fn stop_container(&self, id: &str) -> Result<(), String> {
        let session = self.get(id).await.ok_or("session not found")?;
        let meta = session.meta().await;
        if meta.execution == runtime::ExecutionMode::Host {
            return Ok(());
        }
        let _container = self.lock_container(&meta.container).await;
        self.require_others_idle(&self.sharing(&meta.container, id).await).await?;
        sandbox::stop(&self.container_cli().await?, &meta.container).await
    }

    fn system_prompt(meta: &SessionMeta, spec: &SandboxSpec, extra: Option<&str>, rt: &session::SessionRuntime, self_config: bool, shared: bool) -> String {
        let host = spec.is_host();
        let mut mounts = String::new();
        if meta.mounts.is_empty() {
            mounts.push_str(if host {
                "- (no folder chosen; the working directory is a scratch folder)\n"
            } else {
                "- (no host folders mounted; files only live inside the sandbox)\n"
            });
        }
        for m in &meta.mounts {
            let mode = match m.mode {
                mounts::MountMode::Ro => "read-only",
                mounts::MountMode::Rw => "read-write",
            };
            mounts.push_str(&format!("- {} ({mode})\n", spec.visible_path(m)));
        }
        let approval = match meta.approval_mode {
            ApprovalMode::Auto => "Tool calls run without confirmation.",
            ApprovalMode::AskWrites => "File writes, edits and shell commands need the user's approval; if one is denied, adapt instead of retrying the same call.",
            ApprovalMode::ReadOnly => "This session is read-only: inspect and explain, do not try to modify files.",
        };
        let common = "Work in small, verifiable steps: explore with list_dir/find_files/grep, read files before editing, prefer edit_file for targeted changes, \
and run the project's build or tests with bash after changing code. The user may be following from a phone, \
so finish with a short plain-language summary of what you did and anything they need to decide.";
        let mut p = if spec.workspace.is_some() {
            let device = match std::env::consts::OS {
                "android" => "an Android phone or tablet. Only Android's own command-line tools exist (sh, toybox): \
no git, compilers, Python, Node.js or package manager, and downloaded programs cannot be executed",
                "ios" => "an iPhone or iPad",
                other => other,
            };
            format!(
                "You are an agent running on the user's own device through the mtrxAI app ({device}).\n\
Working directory: {wd}\nFolders you can use:\n{mounts}\
File tools only work inside these folders; keep shell commands inside them too, and never read or change the app's other files. \
Changes are real and immediate.\n\
{approval}\n{common}",
                wd = spec.workdir,
            )
        } else if host {
            let os = match std::env::consts::OS {
                "windows" if spec.confine.is_some() => "Windows (tools run in busybox sh, not bash; Windows paths like C:/Users/... and Windows programs work)",
                "windows" => "Windows (tools run in a POSIX sh from Git for Windows; Windows paths like C:/Users/... work)",
                "macos" => "macOS",
                other => other,
            };
            let how = if spec.confine.is_some() {
                format!(
                    "Your tools run directly on this computer ({os}), confined by the system: every change is real and immediate, but commands can only \
use the folders below, the installed programs, and a home and temporary folder of their own ($HOME and $TMPDIR; do not use /tmp). \
\"Permission denied\" anywhere else, on local sockets, on Docker or on this peer's own address is that protection: never try to get around it. \
If the task needs another folder, ask for it. \
Git works, also with private repositories: the peer signs in for you, without showing you any key or password. The first time a repository needs \
that, the command fails, the user is asked, and you run it again. Commits cannot be signed, and gh and other programs are not signed in."
                )
            } else {
                format!(
                    "Your tools run DIRECTLY on this computer ({os}) as the user, with no container or isolation: \
every change is real and immediate, and the network is the computer's own. \
Stay inside the folders below unless the user asks otherwise; treat read-only folders as read-only even though nothing enforces it."
                )
            };
            format!(
                "You are a coding agent running on the user's own computer through the mtrxAI peer. {how}\n\
Working directory: {wd}\nFolders the user chose:\n{mounts}\
Never touch credentials, SSH keys or system settings, and do not install software system-wide without asking.\n\
{approval}\n{common}",
                wd = spec.workdir,
            )
        } else {
            format!(
                "You are a coding agent running on the user's own computer through the mtrxAI peer. \
Your tools execute inside an isolated container (image `{image}`, network `{net}`).\n\
Working directory: {wd}\nMounted host folders:\n{mounts}\
Changes outside mounted read-write folders are lost when the sandbox is deleted; read-only mounts cannot be changed.\n\
{git}{shared}{approval}\n{common}",
                git = if meta.network == "none" {
                    ""
                } else {
                    "Git works also with private repositories, over HTTPS and SSH: the peer signs in for you, without showing you any key or password, \
while a command that contains the word `git` runs. The first time a repository needs it, the command fails and the user is asked; then run it again.\n"
                },
                shared = if shared {
                    "The user's other sessions of this project work in this same container: their files, installed tools and running programs \
are here too. Do not stop programs or delete files that you did not create unless the user asks.\n"
                } else {
                    ""
                },
                image = meta.image,
                net = meta.network,
                wd = meta.workdir,
            )
        };
        p.push_str(&ports::prompt(&meta.ports, host));
        if uploads::any(&meta.id) {
            p.push_str(&format!(
                "\nFiles the user attached are in {}. Copy one into the working directory before changing it or when it should stay in the project.",
                uploads::visible_dir(&meta.id, host)
            ));
        }
        p.push_str("\nFor work with several steps, keep a task list with todo_write: update it whenever a task starts or finishes, and write a new one when the user asks for something new.");
        if self_config {
            p.push_str(self_config::PROMPT);
        }
        if !rt.skills.is_empty() {
            p.push_str("\n\nSkills available (call load_skill before using one):\n");
            for sk in &rt.skills {
                p.push_str(&format!("- {}: {}\n", sk.name, sk.description));
            }
        }
        if !rt.mcp.is_empty() {
            let names: Vec<&str> = rt.mcp.iter().map(|c| c.config.name.as_str()).collect();
            p.push_str(&format!(
                "\nMCP servers connected: {} (their tools are prefixed mcp__<server>__).",
                names.join(", ")
            ));
        }
        if let Some(extra) = extra.filter(|e| !e.trim().is_empty()) {
            p.push_str("\n\n");
            p.push_str(extra);
        }
        if let Some(instr) = rt.instructions.as_deref() {
            p.push_str("\n\nProject instructions from the repository (follow them):\n");
            p.push_str(instr);
        }
        p
    }

    /// Discover skills/instructions and connect MCP servers once per run.
    async fn ensure_runtime(&self, session: &Arc<Session>, spec: &SandboxSpec) -> Arc<session::SessionRuntime> {
        if let Some(rt) = session.runtime.lock().await.clone() {
            return rt;
        }
        let (servers, wanted) = {
            let cfg = self.config.read().await;
            let wanted = session.data.lock().await.meta.mcp_servers.clone();
            (cfg.mcp_servers.clone(), wanted)
        };
        let mut warnings = Vec::new();
        let mut clients = Vec::new();
        for sc in servers.into_iter().filter(|s| s.enabled) {
            if let Some(w) = &wanted {
                if !w.iter().any(|n| n == &sc.name) {
                    continue;
                }
            }
            match mcp::McpClient::connect(sc.clone(), spec, &self.http).await {
                Ok(c) => clients.push(Arc::new(c)),
                Err(e) => warnings.push(format!("MCP '{}': {e}", sc.name)),
            }
        }
        let skills = context::discover_skills(spec).await;
        let instructions = context::discover_instructions(spec).await;
        let rt = Arc::new(session::SessionRuntime { mcp: clients, skills, instructions });
        session
            .emit(EventKind::Context {
                skills: rt.skills.iter().map(|s| s.name.clone()).collect(),
                mcp_tools: rt.mcp.iter().flat_map(|c| c.tools.iter().map(|t| t.qualified.clone())).collect(),
                instructions: rt.instructions.is_some(),
                warnings,
            })
            .await;
        *session.runtime.lock().await = Some(rt.clone());
        rt
    }

    /// The MCP servers changed: sessions connect again with their next message.
    async fn reconnect_mcp(&self) {
        for s in self.sessions.read().await.values() {
            *s.runtime.lock().await = None;
        }
    }

    /// The session's sandbox and connections as configured now.
    async fn environment(&self, session: &Arc<Session>) -> Result<(SandboxSpec, Arc<session::SessionRuntime>), String> {
        let spec = self.sandbox_spec(&session.meta().await).await?;
        let rt = self.ensure_runtime(session, &spec).await;
        Ok((spec, rt))
    }

    fn tool_list(mode: &ApprovalMode, spec: &SandboxSpec, rt: &session::SessionRuntime, self_config: bool) -> Vec<Value> {
        let mut defs = tools::tool_definitions(mode);
        let folder = preferences::project_folder(spec);
        if let Some(folder) = &folder {
            defs.extend(preferences::definitions(mode, folder));
        }
        defs.extend(memory::definitions(mode, folder.as_ref()));
        if self_config {
            defs.extend(self_config::definitions(runtime::containers_supported()));
        }
        if !rt.skills.is_empty() {
            let names: Vec<String> = rt.skills.iter().map(|s| s.name.clone()).collect();
            defs.push(tools::load_skill_definition(&names));
        }
        for c in &rt.mcp {
            for t in &c.tools {
                if *mode == ApprovalMode::ReadOnly && !t.trusted {
                    continue;
                }
                defs.push(t.definition());
            }
        }
        defs
    }

    /// Run one tool call (built-in, session-level or MCP). Returns None when the tool is unknown.
    async fn dispatch_tool(
        &self,
        session: &Arc<Session>,
        rt: &session::SessionRuntime,
        spec: &SandboxSpec,
        name: &str,
        args: &Value,
        timeout_secs: u64,
    ) -> tools::ToolOutcome {
        match name {
            "todo_write" => {
                let todos = match todos::parse(args) {
                    Ok(t) => t,
                    Err(e) => return tools::ToolOutcome { ok: false, output: e },
                };
                let output = format!("Task list updated:\n{}", todos::render(&todos));
                session.set_todos(todos).await;
                tools::ToolOutcome { ok: true, output }
            }
            "load_skill" => {
                let wanted = args.get("name").and_then(|n| n.as_str()).unwrap_or("");
                match rt.skills.iter().find(|s| s.name == wanted) {
                    Some(sk) => match tools::read_whole_file(spec, &sk.path).await {
                        Ok(text) => {
                            let dir = sk.path.trim_end_matches("/SKILL.md");
                            tools::ToolOutcome {
                                ok: true,
                                output: tools::truncate_chars(
                                    &format!("Skill folder: {dir}\n\n{text}"),
                                    tools::MAX_TOOL_OUTPUT_CHARS,
                                ),
                            }
                        }
                        Err(e) => tools::ToolOutcome { ok: false, output: e },
                    },
                    None => tools::ToolOutcome { ok: false, output: format!("unknown skill '{wanted}'") },
                }
            }
            "schedule_task" => {
                let meta = session.meta().await;
                let mut req: schedule::ScheduleRequest = match serde_json::from_value(args.clone()) {
                    Ok(r) => r,
                    Err(e) => return tools::ToolOutcome { ok: false, output: format!("invalid arguments: {e}") },
                };
                req.model = Some(meta.model.clone());
                req.image = Some(meta.image.clone());
                req.network = Some(meta.network.clone());
                req.execution = Some(meta.execution);
                req.unprotected = Some(meta.unprotected);
                req.project = meta.project.clone();
                req.mcp_servers = meta.mcp_servers.clone();
                req.ports = Some(meta.ports.clone());
                req.mounts = Some(
                    meta.mounts
                        .iter()
                        .map(|m| mounts::MountRequest::Object {
                            host: m.host.clone(),
                            container: Some(m.container.clone()),
                            mode: Some(m.mode),
                            readonly: None,
                        })
                        .collect(),
                );
                if req.approval_mode.is_none() {
                    req.approval_mode = Some(meta.approval_mode.clone());
                }
                if req.multi_model.is_none() {
                    req.multi_model = meta.multi_model.as_ref().map(|p| p.id.clone());
                }
                match schedule::create(self, req, meta.origin_device.clone()).await {
                    Ok(t) => tools::ToolOutcome {
                        ok: true,
                        output: format!(
                            "Scheduled '{}' (id {}). Next run: {}",
                            t.name,
                            t.id,
                            t.next_run_at
                                .and_then(|ts| chrono::DateTime::from_timestamp(ts as i64, 0))
                                .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M %Z").to_string())
                                .unwrap_or_else(|| "none".into())
                        ),
                    },
                    Err(e) => tools::ToolOutcome { ok: false, output: e },
                }
            }
            n if memory::is_tool(n) => {
                let agent = memory::agent_id(&session.meta().await).to_string();
                memory::run_tool(spec, &agent, n, args).await
            }
            n if preferences::is_tool(n) => self.run_preference_tool(spec, n, args).await,
            n if n.starts_with("mcp__") => {
                let hit = rt
                    .mcp
                    .iter()
                    .find_map(|c| c.tools.iter().find(|t| t.qualified == n).map(|t| (c.clone(), t.name.clone())));
                match hit {
                    Some((client, tool)) => match client.call_tool(&tool, args).await {
                        Ok((is_err, text)) => tools::ToolOutcome {
                            ok: !is_err,
                            output: tools::truncate_chars(&text, tools::MAX_TOOL_OUTPUT_CHARS),
                        },
                        Err(e) => tools::ToolOutcome { ok: false, output: e },
                    },
                    None => tools::ToolOutcome { ok: false, output: format!("unknown MCP tool '{n}'") },
                }
            }
            _ => tools::execute(spec, name, args, timeout_secs).await,
        }
    }

    fn mcp_server_of<'a>(rt: &'a session::SessionRuntime, name: &str) -> Option<&'a str> {
        rt.mcp.iter().flat_map(|c| &c.tools).find(|t| t.qualified == name).map(|t| t.server.as_str())
    }

    /// One chat completion through this peer's proxy; `tools: None` asks for plain text. A model
    /// server that is restarting or failed once gets more tries, so that it does not end the run.
    async fn call_llm(&self, model: &str, messages: Vec<Value>, tools: Option<Vec<Value>>) -> Result<Value, String> {
        // A 500 with pictures often means that the model takes none; the caller drops them.
        let retry_500 = !messages.iter().any(|m| m["content"].is_array());
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": false,
        });
        if let Some(tools) = tools {
            body["tools"] = Value::Array(tools);
            body["tool_choice"] = json!("auto");
        }
        let mut failures = 0;
        let (status, text) = loop {
            let mut req = self
                .http
                .post(format!("{}/v1/chat/completions", self.local_base_url()))
                .json(&body);
            if let Some(tok) = self.local_proxy_token().await {
                req = req.bearer_auth(tok);
            }
            let res = req.send().await.map_err(|e| format!("model request failed: {e}"))?;
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            failures += 1;
            match llm_retry_delay(status.as_u16(), &text, failures, retry_500) {
                Some(delay) => {
                    eprintln!("⚠️ Agent: {model} answered {status}, trying again in {}s", delay.as_secs());
                    tokio::time::sleep(delay).await;
                }
                None => break (status, text),
            }
        };
        if !status.is_success() {
            let preview: String = text.chars().take(400).collect();
            return Err(format!("model returned {status}: {preview}"));
        }
        let parsed = crate::agent_compat::parse_chat_response_body(&text);
        if let Some(err) = parsed.get("error") {
            return Err(format!("model error: {err}"));
        }
        parsed
            .pointer("/choices/0/message")
            .cloned()
            .ok_or_else(|| {
                let preview: String = text.chars().take(300).collect();
                format!("unexpected model response: {preview}")
            })
    }

    /// Ask again with less of the conversation when it is longer than the model's context. Only the
    /// request gets shorter: a model with a larger context gets everything again.
    async fn call_llm_fitting(
        &self,
        model: &str,
        messages: Vec<Value>,
        tools: &[Value],
        max_chars: &mut HashMap<String, usize>,
    ) -> Result<Value, String> {
        let tools_chars: usize = tools.iter().map(|t| t.to_string().len()).sum();
        let mut last_size = usize::MAX;
        loop {
            let mut request = messages.clone();
            if let Some(max) = max_chars.get(model) {
                context_fit::fit(&mut request, max.saturating_sub(tools_chars));
            }
            let size = context_fit::total_chars(&request) + tools_chars;
            let error = match self.call_llm(model, request, Some(tools.to_vec())).await {
                Err(e) => e,
                ok => return ok,
            };
            let Some(share) = context_fit::too_long(&error) else { return Err(error) };
            if size >= last_size {
                return Err(format!(
                    "This conversation is too long for {model}, even without its older part. Choose a model with a larger context. ({error})"
                ));
            }
            last_size = size;
            max_chars.insert(model.to_string(), (size as f64 * share) as usize);
            eprintln!("⚠️ Agent: the conversation is too long for {model}, sending less of it");
        }
    }

    async fn run_loop(self: Arc<Self>, session: Arc<Session>) {
        let (max_steps, timeout_secs) = {
            let c = self.config.read().await;
            (c.max_steps, c.command_timeout_secs)
        };
        session.set_status(SessionStatus::Starting).await;
        // Another session may be starting, replacing or removing the same container.
        let container = self.lock_container(&session.meta().await.container).await;
        let meta = session.meta().await;
        let spec = match self.sandbox_spec(&meta).await {
            Ok(s) => s,
            Err(e) => {
                session.emit(EventKind::Error { message: format!("Sandbox failed to start: {e}") }).await;
                session.set_status(SessionStatus::Error).await;
                return;
            }
        };
        if let Err(e) = sandbox::ensure_running(&spec).await {
            if !spec.is_host() {
                // The engine may have gone away (Docker Desktop quit): detect again next time.
                *self.container_cli.write().await = None;
            }
            session.emit(EventKind::Error { message: format!("Sandbox failed to start: {e}") }).await;
            session.set_status(SessionStatus::Error).await;
            return;
        }
        drop(container);
        session.set_status(SessionStatus::Running).await;
        let rt = self.ensure_runtime(&session, &spec).await;

        if let Some(profile) = meta.multi_model.as_ref() {
            if let Err(e) = self.run_multi(&session, &rt, profile).await {
                session.emit(EventKind::Error { message: e }).await;
                session.set_status(SessionStatus::Error).await;
                return;
            }
            session.set_status(SessionStatus::Idle).await;
            return;
        }

        let mut transcript = Transcript::Main;
        match self
            .agent_steps(&session, &meta.model, None, &mut transcript, None, max_steps, timeout_secs)
            .await
        {
            StepOutcome::Finished(_) => {}
            StepOutcome::StepLimit(_) => {
                session
                    .emit(EventKind::Error {
                        message: format!("Stopped after {max_steps} model steps; send a message to continue."),
                    })
                    .await;
            }
            StepOutcome::Failed(e) => {
                session.emit(EventKind::Error { message: e }).await;
                session.set_status(SessionStatus::Error).await;
                return;
            }
        }
        session.set_status(SessionStatus::Idle).await;
    }

    /// The model/tool loop. Works on the session's main transcript or, in multi-model mode, on a
    /// subtask's own transcript (`extra_system` then holds the subtask brief and events are tagged
    /// with `task_id`).
    #[allow(clippy::too_many_arguments)]
    async fn agent_steps(
        self: &Arc<Self>,
        session: &Arc<Session>,
        model: &str,
        extra_system: Option<&str>,
        transcript: &mut Transcript,
        task_id: Option<&str>,
        max_steps: u32,
        timeout_secs: u64,
    ) -> StepOutcome {
        // The agent can change both (folders, MCP servers) while it works.
        let (mut spec, mut rt) = match self.environment(session).await {
            Ok(e) => e,
            Err(e) => return StepOutcome::Failed(e),
        };
        let (meta, request) = {
            let d = session.data.lock().await;
            let messages = match transcript {
                Transcript::Main => &d.messages,
                Transcript::Sub(v) => v,
            };
            (d.meta.clone(), last_user_text(messages))
        };
        let preferences = self.preferences_prompt(&spec, &meta.approval_mode, &request).await;
        let mut memory_seen = memory::changes_by_others(memory::agent_id(&meta));
        let mut memory = memory::prompt(&spec, &meta, &request).await;
        let uploads_dir = uploads::session_dir(&session.id);
        let mut delivered = std::collections::HashSet::new();
        let mut pictures = HashMap::new();
        // Whether to try showing pictures to a model; off after it refused them.
        let mut show_images = HashMap::<String, bool>::new();
        // How long a request may be, for models that refused one as too long.
        let mut max_chars = HashMap::<String, usize>::new();
        let mut steps = 0u32;
        let mut last_text = String::new();
        loop {
            if steps >= max_steps {
                return StepOutcome::StepLimit(last_text);
            }
            steps += 1;
            let changes = memory::changes_by_others(memory::agent_id(&meta));
            if changes != memory_seen {
                memory_seen = changes;
                memory = memory::prompt(&spec, &meta, &request).await;
            }
            let (extra, self_config) = {
                let c = self.config.read().await;
                (c.system_prompt_extra.clone(), c.self_configuration)
            };
            let shared = {
                let m = session.meta().await;
                m.project.is_some() || !self.sharing(&m.container, &m.id).await.is_empty()
            };
            let (mode, messages, session_model) = {
                let mut d = session.data.lock().await;
                let mut system = Self::system_prompt(&d.meta, &spec, extra.as_deref(), &rt, self_config, shared);
                system.push_str(&preferences);
                system.push_str(&memory);
                if let Some(x) = extra_system {
                    system.push_str("\n\n");
                    system.push_str(x);
                }
                let mut msgs = vec![json!({"role": "system", "content": system})];
                match transcript {
                    Transcript::Main => {
                        session::repair_tool_messages(&mut d.messages);
                        context_fit::compact_messages(&mut d.messages, MAX_TRANSCRIPT_CHARS, 16);
                        msgs.extend(d.messages.iter().cloned());
                        todos::remind(&mut msgs, &d.meta.todos, &d.earlier_todos);
                    }
                    Transcript::Sub(v) => {
                        context_fit::compact_messages(v, MAX_TRANSCRIPT_CHARS, 16);
                        msgs.extend(v.iter().cloned());
                    }
                }
                (d.meta.approval_mode.clone(), msgs, d.meta.model.clone())
            };
            // A subtask keeps the model it was routed to.
            let model = if matches!(transcript, Transcript::Main) { session_model.as_str() } else { model };
            if let Err(e) = uploads::deliver(&spec, &mut delivered).await {
                return StepOutcome::Failed(e);
            }
            let has_images = uploads::has_images(&messages);
            if has_images && !show_images.contains_key(model) {
                let models = crate::api::chat_model_entries(&self.state).await;
                let refuses = models.iter().any(|m| m.name == model && m.vision == Some(false));
                show_images.insert(model.to_string(), !refuses);
            }
            let show = has_images && show_images[model];
            let tools = Self::tool_list(&mode, &spec, &rt, self_config);
            let mut request = messages.clone();
            uploads::for_model(&mut request, &uploads_dir, show, &mut pictures).await;
            let mut reply = self.call_llm_fitting(model, request, &tools, &mut max_chars).await;
            if show && reply.as_ref().is_err_and(|e| e.starts_with("model returned") || e.starts_with("model error")) {
                // Many servers do not say whether a model takes images: go on without them.
                let mut request = messages;
                uploads::for_model(&mut request, &uploads_dir, false, &mut pictures).await;
                reply = self.call_llm_fitting(model, request, &tools, &mut max_chars).await;
                if reply.is_ok() {
                    show_images.insert(model.to_string(), false);
                }
            }
            let reply = match reply {
                Ok(m) => m,
                Err(e) => return StepOutcome::Failed(e),
            };
            let content = reply
                .get("content")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .to_string();
            let tool_calls = normalize_tool_calls(reply.get("tool_calls"));
            let mut msg = json!({"role": "assistant", "content": content});
            if !tool_calls.is_empty() {
                msg["tool_calls"] = Value::Array(
                    tool_calls
                        .iter()
                        .map(|(id, name, args)| {
                            json!({
                                "id": id,
                                "type": "function",
                                "function": {"name": name, "arguments": args.to_string()}
                            })
                        })
                        .collect(),
                );
            }
            self.push_transcript(session, transcript, msg).await;
            if !content.trim().is_empty() {
                last_text = content.clone();
                session.emit_in(task_id, EventKind::AssistantMessage { text: content }).await;
            }
            if tool_calls.is_empty() {
                return StepOutcome::Finished(last_text);
            }
            for (call_id, name, args) in tool_calls {
                session
                    .emit_in(
                        task_id,
                        EventKind::ToolCall {
                            call_id: call_id.clone(),
                            name: name.clone(),
                            arguments: args.clone(),
                        },
                    )
                    .await;
                let mode = session.data.lock().await.meta.approval_mode.clone();
                // By the settings as they are now, which may have changed since the server was connected.
                let mcp_server = Self::mcp_server_of(&rt, &name).map(str::to_string);
                let mcp_access = match &mcp_server {
                    Some(s) => self.mcp_access(s).await,
                    None => None,
                };
                // Trusted MCP tools and the agent's own memory skip approvals and read-only mode.
                let exempt = mcp_access == Some(true) || memory::is_private(&name, &args);
                let outcome = if self_config::is_tool(&name) {
                    let o = self.run_self_tool(session, &call_id, &name, &args, task_id).await;
                    (spec, rt) = match self.environment(session).await {
                        Ok(e) => e,
                        Err(e) => return StepOutcome::Failed(e),
                    };
                    // The sandbox may be a new one.
                    delivered.clear();
                    o
                } else if mcp_server.is_some() && mcp_access.is_none() {
                    tools::ToolOutcome { ok: false, output: "the user switched this MCP server off".into() }
                } else if !(tools::tool_allowed(&mode, &name) || exempt) {
                    tools::ToolOutcome { ok: false, output: format!("tool '{name}' is not available in this session") }
                } else {
                    let granted = match &mcp_server {
                        Some(s) => session.allowed_mcp.lock().await.contains(s),
                        None => false,
                    };
                    let approved = if tools::tool_needs_approval(&mode, &name) && !exempt && !granted {
                        self.wait_for_approval(session, &call_id, &name, &args, task_id, None, mcp_server).await.approved
                    } else {
                        true
                    };
                    if approved && name == "bash" {
                        self.run_bash(session, &call_id, &spec, &args, timeout_secs, task_id).await
                    } else if approved {
                        self.dispatch_tool(session, &rt, &spec, &name, &args, timeout_secs).await
                    } else {
                        tools::ToolOutcome { ok: false, output: "The user denied this tool call.".into() }
                    }
                };
                session.data.lock().await.meta.tool_calls += 1;
                self.push_transcript(
                    session,
                    transcript,
                    json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": outcome.output,
                    }),
                )
                .await;
                session
                    .emit_in(
                        task_id,
                        EventKind::ToolResult {
                            call_id,
                            name,
                            ok: outcome.ok,
                            output: tools::truncate_chars(&outcome.output, 8000),
                        },
                    )
                    .await;
            }
        }
    }

    async fn push_transcript(&self, session: &Arc<Session>, transcript: &mut Transcript, msg: Value) {
        match transcript {
            Transcript::Main => session.data.lock().await.messages.push(msg),
            Transcript::Sub(v) => v.push(msg),
        }
    }

    async fn wait_for_approval(
        &self,
        session: &Arc<Session>,
        call_id: &str,
        name: &str,
        args: &Value,
        task_id: Option<&str>,
        change: Option<self_config::ChangeRequest>,
        mcp_server: Option<String>,
    ) -> Decision {
        let (tx, rx) = oneshot::channel();
        let challenge = remote::random_secret();
        let pending = PendingApproval { tx, challenge: challenge.clone(), change: change.clone(), mcp_server };
        session.approvals.lock().await.insert(call_id.to_string(), pending);
        session
            .emit_in(
                task_id,
                EventKind::ApprovalRequired {
                    call_id: call_id.to_string(),
                    name: name.to_string(),
                    arguments: args.clone(),
                    challenge,
                    change,
                },
            )
            .await;
        session.set_status(SessionStatus::WaitingApproval).await;
        let decision = rx.await.unwrap_or_default();
        session
            .emit_in(
                task_id,
                EventKind::ApprovalResolved {
                    call_id: call_id.to_string(),
                    approved: decision.approved,
                    by_device: decision.by_device.clone(),
                },
            )
            .await;
        session.set_status(SessionStatus::Running).await;
        decision
    }
}

/// Where [`AgentHarness::agent_steps`] keeps the conversation.
pub(crate) enum Transcript {
    /// The session's persisted chat (single-model mode).
    Main,
    /// A multi-model subtask's own conversation.
    Sub(Vec<Value>),
}

pub(crate) enum StepOutcome {
    /// The model answered without tool calls (last assistant text).
    Finished(String),
    /// `max_steps` reached (last assistant text so far).
    StepLimit(String),
    Failed(String),
}

/// What the user asked last in a conversation.
fn last_user_text(messages: &[Value]) -> String {
    let last = messages.iter().rev().find(|m| m["role"] == "user");
    last.and_then(|m| m["content"].as_str()).unwrap_or("").to_string()
}

/// `(id, name, arguments)` from an OpenAI `tool_calls` array (arguments may be a JSON string).
pub fn normalize_tool_calls(v: Option<&Value>) -> Vec<(String, String, Value)> {
    let Some(arr) = v.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|c| {
            let f = c.get("function")?;
            let name = f.get("name")?.as_str()?.to_string();
            let args = match f.get("arguments") {
                Some(Value::String(s)) if s.trim().is_empty() => json!({}),
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({"_raw": s})),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => json!({}),
            };
            let id = c
                .get("id")
                .and_then(|i| i.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple()));
            Some((id, name, args))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_failures_that_can_pass() {
        let waits = |status, body: &str, retry_500| {
            (1..10).map_while(|n| llm_retry_delay(status, body, n, retry_500)).map(|d| d.as_secs()).collect::<Vec<_>>()
        };
        assert_eq!(waits(503, "restarting", true), [2, 4, 8, 16, 30]);
        assert_eq!(waits(502, "", false).len(), 5);
        assert_eq!(waits(500, "", true).len(), 2);
        assert!(waits(500, "", false).is_empty(), "pictures are dropped first");
        assert!(waits(503, "No LLM servers attached", true).is_empty());
        assert!(waits(400, "", true).is_empty() && waits(200, "", true).is_empty());
    }

    #[test]
    fn normalizes_tool_calls() {
        let v = json!([
            {"id":"1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"a\"}"}},
            {"function":{"name":"bash","arguments":{"command":"ls"}}},
            {"function":{"name":"list_dir","arguments":""}}
        ]);
        let calls = normalize_tool_calls(Some(&v));
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].2["path"], "a");
        assert_eq!(calls[1].2["command"], "ls");
        assert!(calls[1].0.starts_with("call_"));
        assert_eq!(calls[2].2, json!({}));
    }
}
