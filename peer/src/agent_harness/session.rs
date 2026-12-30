//! Agent session state: chat transcript (OpenAI message format), UI event log, approvals.

use super::config::{now_secs, ApprovalMode};
use super::mounts::MountSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{oneshot, watch, Mutex};

pub const MAX_EVENTS: usize = 1500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Starting,
    Running,
    WaitingApproval,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub model: String,
    pub image: String,
    /// Image holding the state of a sandbox that was replaced to change its folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_image: Option<String>,
    pub network: String,
    pub mounts: Vec<MountSpec>,
    /// Ports of this computer that lead to the agent's programs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<super::ports::PortSpec>,
    /// Project of the user interface it belongs to; see [`super::project_sandbox`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub workdir: String,
    /// Container sandbox (default for sessions saved before host mode existed) or host.
    #[serde(default)]
    pub execution: super::runtime::ExecutionMode,
    /// Host sessions: the user switched "Protect this computer" off for this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unprotected: bool,
    pub approval_mode: ApprovalMode,
    pub container: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub status: SessionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Paired device that created the session (None = local UI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_device: Option<String>,
    #[serde(default)]
    pub tool_calls: u64,
    /// MCP servers for this session (None = all enabled servers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<String>>,
    /// Scheduled task that started this session, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub todos: Vec<Todo>,
    /// Multi-model mode: the profile (snapshot) this session plans and routes subtasks with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_model: Option<super::multi_model::MultiModelProfile>,
}

impl SessionMeta {
    /// What answers in this session, as shown to the user.
    pub fn model_label(&self) -> String {
        match &self.multi_model {
            Some(p) => format!("Multi-model · {}", p.name),
            None => self.model.clone(),
        }
    }

    /// Take over the configurable part of `new`, leaving the session's progress alone.
    pub fn adopt_config(&mut self, new: &SessionMeta) {
        self.title = new.title.clone();
        self.model = new.model.clone();
        self.multi_model = new.multi_model.clone();
        self.approval_mode = new.approval_mode.clone();
        self.mcp_servers = new.mcp_servers.clone();
        self.execution = new.execution;
        self.unprotected = new.unprotected;
        self.image = new.image.clone();
        self.network = new.network.clone();
        self.mounts = new.mounts.clone();
        self.ports = new.ports.clone();
        self.workdir = new.workdir.clone();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Todo {
    pub content: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    UserMessage {
        text: String,
        #[serde(default)]
        via_voice: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<super::uploads::Attachment>,
    },
    AssistantMessage {
        text: String,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments: Value,
    },
    ToolResult {
        call_id: String,
        name: String,
        ok: bool,
        output: String,
    },
    ApprovalRequired {
        call_id: String,
        name: String,
        arguments: Value,
        /// One-time code of this request; an answer from a paired device must repeat it.
        #[serde(default)]
        challenge: String,
        /// Configuration change asked for by the agent: what exactly would change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        change: Option<super::self_config::ChangeRequest>,
    },
    /// The session's own configuration (folders, model, ...) changed.
    SessionUpdated {
        /// What answers from now on, when that changed: a model, or a multi-model profile by name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    ApprovalResolved {
        call_id: String,
        approved: bool,
        /// Name of the paired device it was answered on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by_device: Option<String>,
    },
    Status {
        status: SessionStatus,
    },
    Error {
        message: String,
    },
    Todos {
        todos: Vec<Todo>,
    },
    /// Skills / MCP tools / project instructions loaded for the session.
    Context {
        skills: Vec<String>,
        mcp_tools: Vec<String>,
        instructions: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
    },
    /// Multi-model mode: full snapshot of one request's subtask tree.
    Plan {
        root: super::multi_model::TaskNode,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentEvent {
    pub seq: u64,
    pub ts: u64,
    /// Multi-model mode: the subtask (plan node) this event belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionData {
    pub meta: SessionMeta,
    #[serde(default)]
    pub messages: Vec<Value>,
    #[serde(default)]
    pub events: Vec<AgentEvent>,
    #[serde(default)]
    pub next_seq: u64,
    /// Multi-model mode: subtask trees of the latest requests (oldest first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plans: Vec<super::multi_model::TaskNode>,
    /// Tasks earlier requests left unfinished, until the model writes a new list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_todos: Vec<Todo>,
}

impl SessionData {
    pub fn new(meta: SessionMeta) -> Self {
        Self { meta, messages: Vec::new(), events: Vec::new(), next_seq: 1, plans: Vec::new(), earlier_todos: Vec::new() }
    }

    pub fn push_event(&mut self, kind: EventKind) -> u64 {
        self.push_event_in(None, kind)
    }

    pub fn push_event_in(&mut self, task_id: Option<String>, kind: EventKind) -> u64 {
        let seq = self.next_seq.max(1);
        self.next_seq = seq + 1;
        if let EventKind::Status { status } = &kind {
            self.meta.status = status.clone();
        }
        if let EventKind::Error { message } = &kind {
            self.meta.last_error = Some(message.clone());
        }
        self.meta.updated_at = now_secs();
        self.events.push(AgentEvent { seq, ts: now_secs(), task_id, kind });
        if self.events.len() > MAX_EVENTS {
            let drop = self.events.len() - MAX_EVENTS;
            self.events.drain(..drop);
        }
        seq
    }

    pub fn last_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }
}

/// Per-run state that is not persisted (MCP connections, discovered context).
#[derive(Default)]
pub struct SessionRuntime {
    pub mcp: Vec<std::sync::Arc<super::mcp::McpClient>>,
    pub skills: Vec<super::context::SkillInfo>,
    pub instructions: Option<String>,
}

/// The user's answer to an approval request.
#[derive(Debug, Clone, Default)]
pub struct Decision {
    pub approved: bool,
    /// Name of the paired device it was given on, if not on this peer.
    pub by_device: Option<String>,
}

pub struct PendingApproval {
    pub tx: oneshot::Sender<Decision>,
    /// See [`EventKind::ApprovalRequired`].
    pub challenge: String,
    /// Set for configuration changes.
    pub change: Option<super::self_config::ChangeRequest>,
    /// Set for the tools of an MCP server.
    pub mcp_server: Option<String>,
}

pub struct Session {
    pub id: String,
    pub runtime: Mutex<Option<std::sync::Arc<SessionRuntime>>>,
    pub data: Mutex<SessionData>,
    seq_tx: watch::Sender<u64>,
    pub approvals: Mutex<HashMap<String, PendingApproval>>,
    pub task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Git repositories the user refused since their last message.
    pub refused_repositories: Mutex<Vec<String>>,
    /// MCP servers the user allowed in this session, until the peer restarts.
    pub allowed_mcp: Mutex<HashSet<String>>,
    path: PathBuf,
}

impl Session {
    pub fn new(data: SessionData, dir: &std::path::Path) -> Self {
        let (seq_tx, _) = watch::channel(data.last_seq());
        Self {
            id: data.meta.id.clone(),
            path: dir.join(format!("{}.json", data.meta.id)),
            data: Mutex::new(data),
            seq_tx,
            approvals: Mutex::new(HashMap::new()),
            task: Mutex::new(None),
            refused_repositories: Mutex::default(),
            allowed_mcp: Mutex::default(),
            runtime: Mutex::new(None),
        }
    }

    pub async fn emit(&self, kind: EventKind) -> u64 {
        self.emit_in(None, kind).await
    }

    /// Emit an event tagged with a multi-model subtask id.
    pub async fn emit_in(&self, task_id: Option<&str>, kind: EventKind) -> u64 {
        let seq = {
            let mut d = self.data.lock().await;
            let seq = d.push_event_in(task_id.map(str::to_string), kind);
            persist_locked(&self.path, &d);
            seq
        };
        let _ = self.seq_tx.send(seq);
        seq
    }

    /// Show another task list.
    pub async fn set_todos(&self, todos: Vec<Todo>) {
        {
            let mut d = self.data.lock().await;
            d.meta.todos = todos.clone();
            d.earlier_todos.clear();
        }
        self.emit(EventKind::Todos { todos }).await;
    }

    /// Empty the task list for a new request, remembering what was left to do.
    pub async fn retire_todos(&self) {
        {
            let mut d = self.data.lock().await;
            if d.meta.todos.is_empty() {
                return;
            }
            d.earlier_todos = super::todos::unfinished(&std::mem::take(&mut d.meta.todos));
        }
        self.emit(EventKind::Todos { todos: Vec::new() }).await;
    }

    pub async fn set_status(&self, status: SessionStatus) {
        let same = self.data.lock().await.meta.status == status;
        if !same {
            self.emit(EventKind::Status { status }).await;
        }
    }

    pub async fn persist(&self) {
        let d = self.data.lock().await;
        persist_locked(&self.path, &d);
    }

    pub async fn meta(&self) -> SessionMeta {
        self.data.lock().await.meta.clone()
    }

    /// Events with `seq > after`; waits up to `wait` for new ones when none are pending.
    pub async fn events_after(&self, after: u64, wait: Duration) -> (Vec<AgentEvent>, u64) {
        let mut rx = self.seq_tx.subscribe();
        let collect = |d: &SessionData| -> (Vec<AgentEvent>, u64) {
            (
                d.events.iter().filter(|e| e.seq > after).cloned().collect(),
                d.last_seq(),
            )
        };
        {
            let d = self.data.lock().await;
            let (ev, last) = collect(&d);
            if !ev.is_empty() || wait.is_zero() {
                return (ev, last);
            }
        }
        let _ = tokio::time::timeout(wait, rx.changed()).await;
        let d = self.data.lock().await;
        collect(&d)
    }

    pub async fn delete_file(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn persist_locked(path: &std::path::Path, d: &SessionData) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(bytes) = serde_json::to_vec(d) {
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

pub fn load_all(dir: &std::path::Path) -> Vec<SessionData> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(s) = std::fs::read_to_string(&p) {
            if let Ok(mut d) = serde_json::from_str::<SessionData>(&s) {
                if matches!(
                    d.meta.status,
                    SessionStatus::Running | SessionStatus::Starting | SessionStatus::WaitingApproval
                ) {
                    d.meta.status = SessionStatus::Idle;
                    repair_tool_messages(&mut d.messages);
                    for p in d.plans.iter_mut() {
                        p.close_open(
                            super::multi_model::TaskStatus::Cancelled,
                            super::multi_model::TaskStatus::Cancelled,
                        );
                        p.roll_up();
                    }
                }
                out.push(d);
            }
        }
    }
    out
}

/// Every assistant `tool_calls` entry must be answered by a `tool` message before the next model
/// call; insert placeholders for calls interrupted by cancel/restart.
pub fn repair_tool_messages(messages: &mut Vec<Value>) {
    let mut i = 0;
    while i < messages.len() {
        let calls: Vec<String> = messages[i]
            .get("tool_calls")
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.get("id").and_then(|v| v.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if calls.is_empty() {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut answered = std::collections::HashSet::new();
        while j < messages.len() && messages[j].get("role").and_then(|r| r.as_str()) == Some("tool") {
            if let Some(id) = messages[j].get("tool_call_id").and_then(|v| v.as_str()) {
                answered.insert(id.to_string());
            }
            j += 1;
        }
        let mut insert_at = j;
        for id in calls {
            if !answered.contains(&id) {
                messages.insert(
                    insert_at,
                    serde_json::json!({
                        "role": "tool",
                        "tool_call_id": id,
                        "content": "Tool call was cancelled before it ran."
                    }),
                );
                insert_at += 1;
            }
        }
        i = insert_at;
    }
}

/// Shrink old tool outputs when the transcript gets large (keeps the last `keep_recent` messages).
pub fn compact_messages(messages: &mut [Value], max_chars: usize, keep_recent: usize) {
    let total: usize = messages
        .iter()
        .map(|m| m.get("content").and_then(|c| c.as_str()).map(|s| s.len()).unwrap_or(0))
        .sum();
    if total <= max_chars {
        return;
    }
    let cutoff = messages.len().saturating_sub(keep_recent);
    for m in messages.iter_mut().take(cutoff) {
        if m.get("role").and_then(|r| r.as_str()) == Some("tool") {
            let long = m.get("content").and_then(|c| c.as_str()).map(|s| s.len() > 400).unwrap_or(false);
            if long {
                let head: String = m["content"].as_str().unwrap_or("").chars().take(300).collect();
                m["content"] = Value::String(format!("{head}\n… [older tool output omitted]"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repairs_unanswered_tool_calls() {
        let mut msgs = vec![
            json!({"role":"user","content":"hi"}),
            json!({"role":"assistant","content":"","tool_calls":[{"id":"a"},{"id":"b"}]}),
            json!({"role":"tool","tool_call_id":"a","content":"ok"}),
            json!({"role":"user","content":"next"}),
        ];
        repair_tool_messages(&mut msgs);
        assert_eq!(msgs.len(), 5);
        assert_eq!(msgs[3]["tool_call_id"], "b");
        assert_eq!(msgs[4]["role"], "user");
    }

    #[test]
    fn compaction_keeps_recent() {
        let big = "x".repeat(1000);
        let mut msgs = vec![
            json!({"role":"tool","tool_call_id":"a","content":big.clone()}),
            json!({"role":"tool","tool_call_id":"b","content":big.clone()}),
        ];
        compact_messages(&mut msgs, 500, 1);
        assert!(msgs[0]["content"].as_str().unwrap().len() < 400);
        assert_eq!(msgs[1]["content"].as_str().unwrap().len(), 1000);
    }

    #[test]
    fn events_are_capped_and_sequenced() {
        let meta = SessionMeta {
            id: "s".into(), title: "t".into(), model: "m".into(), image: "i".into(),
            saved_image: None,
            network: "none".into(), mounts: vec![], ports: vec![], project: None, workdir: "/workspace".into(), execution: Default::default(), unprotected: false,
            approval_mode: ApprovalMode::Auto, container: "c".into(), created_at: 0,
            updated_at: 0, status: SessionStatus::Idle, last_error: None, origin_device: None,
            tool_calls: 0, mcp_servers: None, schedule_id: None, todos: vec![], multi_model: None,
        };
        let mut d = SessionData::new(meta);
        for _ in 0..(MAX_EVENTS + 5) {
            d.push_event(EventKind::AssistantMessage { text: "x".into() });
        }
        assert_eq!(d.events.len(), MAX_EVENTS);
        assert_eq!(d.last_seq(), (MAX_EVENTS + 5) as u64);
        d.push_event(EventKind::Status { status: SessionStatus::Running });
        assert_eq!(d.meta.status, SessionStatus::Running);
    }
}
