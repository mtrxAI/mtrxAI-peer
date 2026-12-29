//! Multi-model mode: a planner model splits each user request into subtasks, every subtask is
//! routed to the model the user configured for its task type and estimated effort, and subtasks
//! judged large enough can be split again (up to `max_depth`). The plan is kept as a tree
//! ([`TaskNode`]) that the UI draws as a chart and that is updated live through `plan` events.
//!
//! Configuration lives in `agent_harness.json` → `multi_model_profiles`: each profile lists
//! routes made of a task type (e.g. `coding`, `planning`, `review`), a short description the
//! planner uses to pick it, an optional effort level and the model to run.

use super::config::now_secs;
use super::session::{self, EventKind, Session};
use super::{AgentHarness, StepOutcome, Transcript};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

/// Estimated effort of a subtask, from the planner.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }

    fn rank(self) -> i32 {
        match self {
            Effort::Low => 0,
            Effort::Medium => 1,
            Effort::High => 2,
        }
    }

    /// Lenient parse of planner output ("Low", "hard", "m", ...). Unknown → medium.
    pub fn parse_loose(s: &str) -> Effort {
        let s = s.trim().to_ascii_lowercase();
        if s.starts_with('l')
            || s.starts_with("small")
            || s.starts_with("trivial")
            || s.starts_with("easy")
        {
            Effort::Low
        } else if s.starts_with('h')
            || s.starts_with("large")
            || s.starts_with("big")
            || s.starts_with("complex")
        {
            Effort::High
        } else {
            Effort::Medium
        }
    }
}

/// One user-defined routing rule: tasks of type `task` (optionally only at `effort`) run on `model`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelRoute {
    /// Task type label shown to the planner, e.g. `coding`, `planning`, `review`, `research`.
    pub task: String,
    /// Short description of the work this route is for (the planner reads it to choose).
    #[serde(default)]
    pub description: String,
    pub model: String,
    /// Only use this route for this effort level (None = any effort).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

/// A named multi-model configuration a session can run with.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MultiModelProfile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Model that writes the plan, splits large subtasks and writes the final reply
    /// (default: the session model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner_model: Option<String>,
    /// How many times a subtask may be split again (0 = a flat plan).
    #[serde(default = "default_max_depth")]
    pub max_depth: u32,
    /// Maximum subtasks per plan level.
    #[serde(default = "default_max_subtasks")]
    pub max_subtasks: u32,
    #[serde(default)]
    pub routes: Vec<ModelRoute>,
}

fn default_max_depth() -> u32 {
    2
}
fn default_max_subtasks() -> u32 {
    6
}

pub const MAX_DEPTH_LIMIT: u32 = 4;
pub const MAX_SUBTASKS_LIMIT: u32 = 20;

/// Clean up and check profiles before saving them.
pub fn validate_profiles(profiles: &mut [MultiModelProfile]) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for p in profiles.iter_mut() {
        p.name = p.name.trim().to_string();
        if p.name.is_empty() {
            return Err("every multi-model profile needs a name".into());
        }
        if p.id.trim().is_empty() {
            p.id = slug(&p.name);
        }
        p.id = slug(&p.id);
        if !ids.insert(p.id.clone()) {
            return Err(format!("duplicate multi-model profile id '{}'", p.id));
        }
        p.planner_model = p
            .planner_model
            .take()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        p.max_depth = p.max_depth.min(MAX_DEPTH_LIMIT);
        p.max_subtasks = p.max_subtasks.clamp(1, MAX_SUBTASKS_LIMIT);
        if p.routes.is_empty() {
            return Err(format!(
                "profile '{}' needs at least one task type → model route",
                p.name
            ));
        }
        for r in p.routes.iter_mut() {
            r.task = r.task.trim().to_ascii_lowercase();
            r.model = r.model.trim().to_string();
            r.description = r.description.trim().to_string();
            if r.task.is_empty() || r.model.is_empty() {
                return Err(format!(
                    "profile '{}': each route needs a task type and a model",
                    p.name
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        format!(
            "profile-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..6]
        )
    } else {
        out
    }
}

/// Distinct task types of a profile, with their descriptions and effort tiers.
fn task_catalog(profile: &MultiModelProfile) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::new();
    for r in &profile.routes {
        if seen.contains(&r.task) {
            continue;
        }
        seen.push(r.task.clone());
        let same: Vec<&ModelRoute> = profile.routes.iter().filter(|x| x.task == r.task).collect();
        let descs: Vec<String> = same
            .iter()
            .filter(|x| !x.description.is_empty())
            .map(|x| match x.effort {
                Some(e) => format!("{} ({} effort)", x.description, e.as_str()),
                None => x.description.clone(),
            })
            .collect();
        out.push_str(&format!(
            "- {}: {}\n",
            r.task,
            if descs.is_empty() {
                "(no description)".to_string()
            } else {
                descs.join("; ")
            }
        ));
    }
    out
}

/// Pick the route for a task type and effort: same type first (exact effort, then "any effort",
/// then the closest effort, preferring the stronger tier), else a type that contains or is
/// contained in the requested one.
pub fn resolve_route<'a>(
    routes: &'a [ModelRoute],
    task: &str,
    effort: Effort,
) -> Option<&'a ModelRoute> {
    let t = task.trim().to_ascii_lowercase();
    let mut candidates: Vec<&ModelRoute> = routes.iter().filter(|r| r.task == t).collect();
    if candidates.is_empty() && !t.is_empty() {
        candidates = routes
            .iter()
            .filter(|r| t.contains(&r.task) || r.task.contains(&t))
            .collect();
    }
    if candidates.is_empty() {
        return None;
    }
    if let Some(r) = candidates.iter().find(|r| r.effort == Some(effort)) {
        return Some(r);
    }
    if let Some(r) = candidates.iter().find(|r| r.effort.is_none()) {
        return Some(r);
    }
    candidates.into_iter().min_by_key(|r| {
        let e = r.effort.map(|e| e.rank()).unwrap_or(1);
        // distance first, then prefer the higher tier on ties
        ((e - effort.rank()).abs(), -e)
    })
}

// ------------------------------------------------------------------------------------ task tree

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Planning,
    Running,
    Done,
    Failed,
    Skipped,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskNode {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Task type (route) chosen by the planner; `request` for a root.
    pub task: String,
    pub effort: Effort,
    /// Model that ran (or will run) this node; the planner model for split nodes and roots.
    pub model: String,
    /// Why this model was picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_note: Option<String>,
    pub status: TaskStatus,
    pub depth: u32,
    #[serde(default)]
    pub children: Vec<TaskNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub tool_calls: u64,
    /// The planner decided this node runs as one task (no further split).
    #[serde(default)]
    pub atomic: bool,
}

impl TaskNode {
    fn new_id() -> String {
        uuid::Uuid::new_v4().simple().to_string()[..10].to_string()
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut TaskNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    pub fn find(&self, id: &str) -> Option<&TaskNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    /// First pending leaf in depth-first order (nodes with children are containers).
    pub fn next_pending(&self) -> Option<String> {
        if self.children.is_empty() {
            return (self.status == TaskStatus::Pending).then(|| self.id.clone());
        }
        self.children.iter().find_map(|c| c.next_pending())
    }

    /// Leaves in execution order.
    pub fn leaves(&self) -> Vec<&TaskNode> {
        if self.children.is_empty() {
            return vec![self];
        }
        self.children.iter().flat_map(|c| c.leaves()).collect()
    }

    /// Recompute container statuses from their children.
    pub fn roll_up(&mut self) {
        if self.children.is_empty() {
            return;
        }
        for c in self.children.iter_mut() {
            c.roll_up();
        }
        let all_done = self.children.iter().all(|c| c.status == TaskStatus::Done);
        let any_failed = self.children.iter().any(|c| c.status == TaskStatus::Failed);
        let any_cancelled = self
            .children
            .iter()
            .any(|c| c.status == TaskStatus::Cancelled);
        let any_active = self
            .children
            .iter()
            .any(|c| matches!(c.status, TaskStatus::Running | TaskStatus::Planning));
        let any_started = self
            .children
            .iter()
            .any(|c| c.status != TaskStatus::Pending);
        self.tool_calls = self.children.iter().map(|c| c.tool_calls).sum();
        let new = if all_done {
            TaskStatus::Done
        } else if any_failed {
            TaskStatus::Failed
        } else if any_cancelled {
            TaskStatus::Cancelled
        } else if any_active || any_started {
            TaskStatus::Running
        } else {
            self.status.clone()
        };
        if matches!(
            new,
            TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled
        ) && self.finished_at.is_none()
        {
            self.finished_at = Some(now_secs());
        }
        self.status = new;
    }

    /// Mark every unfinished node (`Pending` → `pending_to`, active → `active_to`).
    pub fn close_open(&mut self, pending_to: TaskStatus, active_to: TaskStatus) {
        for c in self.children.iter_mut() {
            c.close_open(pending_to.clone(), active_to.clone());
        }
        match self.status {
            TaskStatus::Pending => self.status = pending_to,
            TaskStatus::Running | TaskStatus::Planning => {
                self.status = active_to;
                self.finished_at.get_or_insert(now_secs());
            }
            _ => {}
        }
    }

    fn outline(&self, current: &str, indent: usize, out: &mut String) {
        let mark = match self.status {
            TaskStatus::Done => "[done]",
            TaskStatus::Failed => "[failed]",
            TaskStatus::Running | TaskStatus::Planning => "[in progress]",
            TaskStatus::Skipped | TaskStatus::Cancelled => "[skipped]",
            TaskStatus::Pending => "[todo]",
        };
        let me = if self.id == current { "  ← YOU" } else { "" };
        out.push_str(&format!(
            "{}- {mark} {} ({}, {} effort, {}){me}\n",
            "  ".repeat(indent),
            self.title,
            self.task,
            self.effort.as_str(),
            self.model
        ));
        for c in &self.children {
            c.outline(current, indent + 1, out);
        }
    }
}

/// Planner output for one subtask.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedTask {
    pub title: String,
    pub description: String,
    pub task: String,
    pub effort: Effort,
}

/// Parse the planner's JSON (tolerates code fences, `<think>` blocks, prose around the JSON and
/// a bare array).
pub fn parse_plan(text: &str) -> Result<Vec<PlannedTask>, String> {
    let mut t = text.to_string();
    while let (Some(a), Some(b)) = (t.find("<think>"), t.find("</think>")) {
        if b < a {
            break;
        }
        t.replace_range(a..b + "</think>".len(), "");
    }
    let candidates = [
        t.trim().to_string(),
        fenced_block(&t).unwrap_or_default(),
        between(&t, '{', '}').unwrap_or_default(),
        between(&t, '[', ']').unwrap_or_default(),
    ];
    let value = candidates
        .iter()
        .filter(|c| !c.is_empty())
        .find_map(|c| serde_json::from_str::<Value>(c).ok())
        .ok_or_else(|| "the planner did not return JSON".to_string())?;
    let arr = match &value {
        Value::Array(a) => a.clone(),
        Value::Object(o) => ["subtasks", "tasks", "plan", "steps"]
            .iter()
            .find_map(|k| o.get(*k).and_then(|v| v.as_array()).cloned())
            .ok_or_else(|| "the planner JSON has no 'subtasks' list".to_string())?,
        _ => return Err("the planner JSON is not an object".into()),
    };
    let s = |v: &Value, keys: &[&str]| -> String {
        keys.iter()
            .find_map(|k| v.get(*k).and_then(|x| x.as_str()))
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mut out = Vec::new();
    for item in arr {
        if let Some(text) = item.as_str() {
            out.push(PlannedTask {
                title: text.chars().take(80).collect(),
                description: text.to_string(),
                task: String::new(),
                effort: Effort::Medium,
            });
            continue;
        }
        let description = s(&item, &["description", "details", "instructions", "prompt"]);
        let mut title = s(&item, &["title", "name", "summary"]);
        if title.is_empty() {
            title = description.chars().take(80).collect();
        }
        if title.is_empty() {
            continue;
        }
        out.push(PlannedTask {
            description: if description.is_empty() {
                title.clone()
            } else {
                description
            },
            title,
            task: s(&item, &["type", "task", "task_type", "kind", "category"]).to_ascii_lowercase(),
            effort: Effort::parse_loose(&s(
                &item,
                &["effort", "estimated_effort", "size", "complexity"],
            )),
        });
    }
    Ok(out)
}

fn fenced_block(t: &str) -> Option<String> {
    let start = t.find("```")?;
    let rest = &t[start + 3..];
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    let end = rest.find("```")?;
    Some(rest[..end].trim().to_string())
}

fn between(t: &str, open: char, close: char) -> Option<String> {
    let a = t.find(open)?;
    let b = t.rfind(close)?;
    (b > a).then(|| t[a..=b].to_string())
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push('…');
        out
    }
}

const PLAN_HISTORY_MESSAGES: usize = 8;
const RESULT_CHARS: usize = 1500;
pub const MAX_PLANS_KEPT: usize = 20;

// ----------------------------------------------------------------------------- orchestration

impl AgentHarness {
    /// The profile stored on the session, refreshed from the config when it still exists there.
    pub(crate) async fn live_profile(&self, stored: &MultiModelProfile) -> MultiModelProfile {
        let cfg = self.config.read().await;
        cfg.multi_model_profiles
            .iter()
            .find(|p| p.id == stored.id)
            .cloned()
            .unwrap_or_else(|| stored.clone())
    }

    async fn publish_plan(&self, session: &Arc<Session>, root: &TaskNode) {
        {
            let mut d = session.data.lock().await;
            match d.plans.iter_mut().find(|p| p.id == root.id) {
                Some(p) => *p = root.clone(),
                None => {
                    d.plans.push(root.clone());
                    if d.plans.len() > MAX_PLANS_KEPT {
                        let drop = d.plans.len() - MAX_PLANS_KEPT;
                        d.plans.drain(..drop);
                    }
                }
            }
        }
        session.emit(EventKind::Plan { root: root.clone() }).await;
    }

    /// Ask the planner for subtasks. `parent` = None plans the whole request.
    async fn plan_subtasks(
        &self,
        profile: &MultiModelProfile,
        planner: &str,
        request: &str,
        history: &str,
        workspace: &str,
        parent: Option<(&TaskNode, &TaskNode)>,
    ) -> Result<Vec<PlannedTask>, String> {
        let max = profile.max_subtasks.max(1);
        let system = format!(
            "You are the planner of a multi-model coding agent. Other models execute the subtasks you write, \
one after another, in the same sandbox with the same files, and each one only sees its own subtask plus \
the results of earlier ones.\n\n\
Task types you can assign (use the type name exactly):\n{catalog}\n\
Effort: low = one small change, lookup or answer; medium = a few files or steps; high = large, multi-part work \
that may need its own sub-plan.\n\n\
Rules:\n- Use as few subtasks as the work needs, at most {max}. A simple request is ONE subtask.\n\
- Order them so each can build on the previous ones (e.g. plan, then code, then review).\n\
- Each description must be self-contained: say exactly what to do and what to produce.\n\
- Pick the task type whose description fits best, and estimate the effort honestly.\n\n\
Reply with JSON only, no prose:\n\
{{\"subtasks\":[{{\"title\":\"short title\",\"type\":\"<task type>\",\"effort\":\"low|medium|high\",\"description\":\"what to do\"}}]}}",
            catalog = task_catalog(profile),
        );
        let mut user = format!("Request from the user:\n{request}\n");
        if !history.is_empty() {
            user.push_str(&format!("\nEarlier in this conversation:\n{history}\n"));
        }
        user.push_str(&format!("\nWorkspace:\n{workspace}\n"));
        if let Some((root, node)) = parent {
            let mut outline = String::new();
            root.outline(&node.id, 0, &mut outline);
            user.push_str(&format!(
                "\nCurrent plan:\n{outline}\nSplit ONLY the subtask marked ← YOU into 2-{max} smaller subtasks:\n\
Title: {}\nType: {} ({} effort)\nDescription: {}\n\n\
If it is better done as a single task, reply {{\"subtasks\":[]}}.",
                node.title,
                node.task,
                node.effort.as_str(),
                node.description
            ));
        }
        let msgs = vec![
            json!({"role": "system", "content": system}),
            json!({"role": "user", "content": user}),
        ];
        let reply = self.call_llm(planner, msgs, None).await?;
        let text = reply.get("content").and_then(|c| c.as_str()).unwrap_or("");
        let mut tasks = parse_plan(text)?;
        tasks.truncate(max as usize);
        Ok(tasks)
    }

    fn nodes_from_plan(
        &self,
        profile: &MultiModelProfile,
        fallback_model: &str,
        planned: Vec<PlannedTask>,
        depth: u32,
    ) -> Vec<TaskNode> {
        planned
            .into_iter()
            .map(|p| {
                let (model, note, task) = match resolve_route(&profile.routes, &p.task, p.effort) {
                    Some(r) => (
                        r.model.clone(),
                        Some(match r.effort {
                            Some(e) => format!("route {} / {} effort", r.task, e.as_str()),
                            None => format!("route {}", r.task),
                        }),
                        r.task.clone(),
                    ),
                    None => (
                        fallback_model.to_string(),
                        Some(format!("no route for type '{}': session model", p.task)),
                        if p.task.is_empty() {
                            "general".to_string()
                        } else {
                            p.task.clone()
                        },
                    ),
                };
                TaskNode {
                    id: TaskNode::new_id(),
                    title: clip(&p.title, 120),
                    description: p.description,
                    task,
                    effort: p.effort,
                    model,
                    route_note: note,
                    status: TaskStatus::Pending,
                    depth,
                    children: Vec::new(),
                    result: None,
                    error: None,
                    started_at: None,
                    finished_at: None,
                    tool_calls: 0,
                    atomic: false,
                }
            })
            .collect()
    }

    /// Run one user request in multi-model mode. The final reply goes to the main transcript.
    pub(crate) async fn run_multi(
        self: &Arc<Self>,
        session: &Arc<Session>,
        rt: &Arc<session::SessionRuntime>,
        stored_profile: &MultiModelProfile,
    ) -> Result<(), String> {
        let profile = self.live_profile(stored_profile).await;
        let (max_steps, timeout_secs) = {
            let c = self.config.read().await;
            (c.max_steps, c.command_timeout_secs)
        };
        let meta = session.meta().await;
        let planner = profile
            .planner_model
            .clone()
            .unwrap_or_else(|| meta.model.clone());
        let (request, history, attachments) = {
            let d = session.data.lock().await;
            let (request, history) = request_and_history(&d.messages);
            (request, history, super::uploads::listed(&d.messages[request_start(&d.messages)..]))
        };
        if request.trim().is_empty() {
            return Ok(());
        }
        let mut workspace = format!("working directory {}; mounts: ", meta.workdir);
        workspace.push_str(
            &meta
                .mounts
                .iter()
                .map(|m| format!("{} ({:?})", m.container, m.mode).to_lowercase())
                .collect::<Vec<_>>()
                .join(", "),
        );
        if let Some(i) = rt.instructions.as_deref() {
            workspace.push_str(&format!(
                "\nProject instructions (AGENTS.md):\n{}",
                clip(i, 3000)
            ));
        }

        let mut root = TaskNode {
            id: format!("run-{}", TaskNode::new_id()),
            title: clip(request.lines().next().unwrap_or("Request"), 120),
            description: request.clone(),
            task: "request".into(),
            effort: Effort::Medium,
            model: planner.clone(),
            route_note: Some("planner".into()),
            status: TaskStatus::Planning,
            depth: 0,
            children: Vec::new(),
            result: None,
            error: None,
            started_at: Some(now_secs()),
            finished_at: None,
            tool_calls: 0,
            atomic: false,
        };
        self.publish_plan(session, &root).await;

        let planned = match self
            .plan_subtasks(&profile, &planner, &request, &history, &workspace, None)
            .await
        {
            Ok(p) if !p.is_empty() => p,
            Ok(_) => vec![fallback_task(&request, &profile)],
            Err(e) => {
                session
                    .emit_in(
                        Some(&root.id),
                        EventKind::Error {
                            message: format!(
                                "Planner ({planner}): {e}. Running the request as one task."
                            ),
                        },
                    )
                    .await;
                vec![fallback_task(&request, &profile)]
            }
        };
        root.children = self.nodes_from_plan(&profile, &meta.model, planned, 1);
        root.effort = root
            .children
            .iter()
            .map(|c| c.effort)
            .max()
            .unwrap_or(Effort::Medium);
        root.status = TaskStatus::Running;
        self.publish_plan(session, &root).await;

        while let Some(id) = root.next_pending() {
            let node = root.find(&id).cloned().ok_or("plan node vanished")?;
            // Split large subtasks when the depth allows it and the planner agrees.
            // Top-level subtasks have depth 1; `max_depth` = how many split levels are allowed.
            if node.effort == Effort::High
                && !node.atomic
                && node.depth >= 1
                && node.depth <= profile.max_depth
            {
                if let Some(n) = root.find_mut(&id) {
                    n.status = TaskStatus::Planning;
                    n.started_at = Some(now_secs());
                    n.model = planner.clone();
                }
                self.publish_plan(session, &root).await;
                let split = self
                    .plan_subtasks(
                        &profile,
                        &planner,
                        &request,
                        &history,
                        &workspace,
                        Some((&root, &node)),
                    )
                    .await;
                let n = root.find_mut(&id).ok_or("plan node vanished")?;
                match split {
                    Ok(sub) if sub.len() >= 2 => {
                        n.children =
                            self.nodes_from_plan(&profile, &meta.model, sub, node.depth + 1);
                        n.status = TaskStatus::Running;
                        n.route_note = Some("split by the planner".into());
                    }
                    other => {
                        if let Err(e) = other {
                            n.route_note =
                                Some(format!("split failed ({}), run as one task", clip(&e, 80)));
                        }
                        n.atomic = true;
                        n.model = node.model.clone();
                        n.status = TaskStatus::Pending;
                        n.started_at = None;
                    }
                }
                root.roll_up();
                self.publish_plan(session, &root).await;
                continue;
            }

            // Execute a leaf.
            if let Some(n) = root.find_mut(&id) {
                n.status = TaskStatus::Running;
                n.started_at = Some(now_secs());
            }
            root.roll_up();
            self.publish_plan(session, &root).await;

            let block = subtask_block(&root, &node);
            let mut transcript = Transcript::Sub(vec![json!({
                "role": "user",
                "content": format!("Subtask: {}\n\n{}", node.title, node.description),
                "attachments": attachments.clone(),
            })]);
            // Every subtask keeps its own list.
            session.retire_todos().await;
            let calls_before = session.meta().await.tool_calls;
            let outcome = self
                .agent_steps(
                    session,
                    &node.model,
                    Some(&block),
                    &mut transcript,
                    Some(&id),
                    max_steps,
                    timeout_secs,
                )
                .await;
            let calls = session.meta().await.tool_calls.saturating_sub(calls_before);
            let n = root.find_mut(&id).ok_or("plan node vanished")?;
            n.tool_calls = calls;
            n.finished_at = Some(now_secs());
            let failed = match outcome {
                StepOutcome::Finished(text) => {
                    n.status = TaskStatus::Done;
                    n.result = Some(clip(text.trim(), RESULT_CHARS));
                    None
                }
                StepOutcome::StepLimit(text) => {
                    n.status = TaskStatus::Done;
                    n.result = Some(clip(
                        &format!("{}\n(stopped after {max_steps} model steps)", text.trim()),
                        RESULT_CHARS,
                    ));
                    None
                }
                StepOutcome::Failed(e) => {
                    n.status = TaskStatus::Failed;
                    n.error = Some(e.clone());
                    Some(e)
                }
            };
            if let Some(e) = failed {
                root.close_open(TaskStatus::Skipped, TaskStatus::Failed);
                root.roll_up();
                self.publish_plan(session, &root).await;
                return Err(format!(
                    "Subtask '{}' failed on {}: {e}",
                    node.title, node.model
                ));
            }
            root.roll_up();
            self.publish_plan(session, &root).await;
        }

        // Final reply.
        let leaves: Vec<TaskNode> = root.leaves().into_iter().cloned().collect();
        let reply = if leaves.len() == 1 {
            leaves[0].result.clone().unwrap_or_default()
        } else {
            let mut results = String::new();
            for l in &leaves {
                results.push_str(&format!(
                    "## {} ({}, {})\n{}\n\n",
                    l.title,
                    l.task,
                    l.model,
                    l.result.as_deref().unwrap_or("(no result)")
                ));
            }
            let msgs = vec![
                json!({"role": "system", "content": "You write the final reply of a multi-model coding agent. \
Several models completed the subtasks below. Summarize for the user, in plain language and in the user's language: \
what was done, files changed, open issues and anything they need to decide. Be concise; do not invent work that is not listed."}),
                json!({"role": "user", "content": format!("Request:\n{request}\n\nSubtask results:\n{results}")}),
            ];
            match self.call_llm(&planner, msgs, None).await {
                Ok(m) => m
                    .get("content")
                    .and_then(|c| c.as_str())
                    .map(strip_think)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(results),
                Err(_) => results,
            }
        };
        root.result = Some(clip(reply.trim(), RESULT_CHARS));
        root.roll_up();
        root.finished_at.get_or_insert(now_secs());
        self.publish_plan(session, &root).await;
        {
            let mut d = session.data.lock().await;
            d.messages
                .push(json!({"role": "assistant", "content": reply}));
        }
        if !reply.trim().is_empty() {
            session
                .emit(EventKind::AssistantMessage { text: reply })
                .await;
        }
        Ok(())
    }
}

fn strip_think(s: &str) -> String {
    match (s.find("<think>"), s.find("</think>")) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &s[..a], &s[b + "</think>".len()..])
            .trim()
            .to_string(),
        _ => s.to_string(),
    }
}

fn fallback_task(request: &str, profile: &MultiModelProfile) -> PlannedTask {
    PlannedTask {
        title: clip(request.lines().next().unwrap_or("Request"), 80),
        description: request.to_string(),
        task: profile
            .routes
            .iter()
            .find(|r| r.task == "coding")
            .or(profile.routes.first())
            .map(|r| r.task.clone())
            .unwrap_or_default(),
        effort: Effort::Medium,
    }
}

/// Index after the last assistant reply.
fn request_start(messages: &[Value]) -> usize {
    messages.iter().rposition(|m| m["role"] == "assistant").map_or(0, |i| i + 1)
}

/// Latest user turn (all user messages after the last assistant reply) and a short history.
fn request_and_history(messages: &[Value]) -> (String, String) {
    let text = |m: &Value| {
        m.get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string()
    };
    let role = |m: &Value| {
        m.get("role")
            .and_then(|r| r.as_str())
            .unwrap_or("")
            .to_string()
    };
    let start = request_start(messages);
    let request = messages[start..]
        .iter()
        .filter(|m| role(m) == "user")
        .map(text)
        .collect::<Vec<_>>()
        .join("\n\n");
    let hist: Vec<String> = messages[..start]
        .iter()
        .filter(|m| matches!(role(m).as_str(), "user" | "assistant") && !text(m).trim().is_empty())
        .map(|m| format!("{}: {}", role(m), clip(&text(m), 600)))
        .collect();
    let skip = hist.len().saturating_sub(PLAN_HISTORY_MESSAGES);
    (request, hist[skip..].join("\n"))
}

/// Extra system-prompt block for a model executing one subtask.
fn subtask_block(root: &TaskNode, node: &TaskNode) -> String {
    let mut outline = String::new();
    root.outline(&node.id, 0, &mut outline);
    let mut results = String::new();
    for l in root.leaves() {
        if l.status == TaskStatus::Done {
            if let Some(r) = &l.result {
                results.push_str(&format!(
                    "### {} ({})\n{}\n",
                    l.title,
                    l.model,
                    clip(r, 1200)
                ));
            }
        }
    }
    if results.is_empty() {
        results.push_str("(none yet)\n");
    }
    format!(
        "## Multi-model mode\nYou are one of several models working through a plan. You handle ONE subtask \
(type: {}, effort: {}).\n\nOverall request from the user:\n{}\n\nPlan:\n{}\nResults of completed subtasks:\n{}\n\
Do only your subtask; do not redo finished work or start later subtasks. When done, reply with a short summary of \
what you did, files changed, and anything later subtasks need to know.",
        node.task,
        node.effort.as_str(),
        clip(&root.description, 4000),
        outline,
        results
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(task: &str, model: &str, effort: Option<Effort>) -> ModelRoute {
        ModelRoute {
            task: task.into(),
            description: String::new(),
            model: model.into(),
            effort,
        }
    }

    #[test]
    fn routes_by_type_and_effort() {
        let routes = vec![
            route("coding", "small", Some(Effort::Low)),
            route("coding", "big", Some(Effort::High)),
            route("review", "reviewer", None),
            route("planning", "planner", Some(Effort::Medium)),
        ];
        assert_eq!(
            resolve_route(&routes, "coding", Effort::Low).unwrap().model,
            "small"
        );
        assert_eq!(
            resolve_route(&routes, "Coding", Effort::High)
                .unwrap()
                .model,
            "big"
        );
        // medium is equidistant: the stronger tier wins
        assert_eq!(
            resolve_route(&routes, "coding", Effort::Medium)
                .unwrap()
                .model,
            "big"
        );
        assert_eq!(
            resolve_route(&routes, "review", Effort::High)
                .unwrap()
                .model,
            "reviewer"
        );
        assert_eq!(
            resolve_route(&routes, "code review", Effort::Low)
                .unwrap()
                .model,
            "reviewer"
        );
        assert_eq!(
            resolve_route(&routes, "planning", Effort::Low)
                .unwrap()
                .model,
            "planner"
        );
        assert!(resolve_route(&routes, "translate", Effort::Low).is_none());
    }

    #[test]
    fn parses_planner_output() {
        let text = "<think>hmm {not json}</think>Sure!\n```json\n{\"subtasks\":[{\"title\":\"Plan\",\"type\":\"Planning\",\"effort\":\"low\",\"description\":\"d1\"},{\"name\":\"Write code\",\"kind\":\"coding\",\"effort\":\"High\"}]}\n```";
        let p = parse_plan(text).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].task, "planning");
        assert_eq!(p[0].effort, Effort::Low);
        assert_eq!(p[1].title, "Write code");
        assert_eq!(p[1].description, "Write code");
        assert_eq!(p[1].effort, Effort::High);
        let bare = parse_plan("[{\"title\":\"x\",\"type\":\"coding\"}]").unwrap();
        assert_eq!(bare[0].effort, Effort::Medium);
        assert!(parse_plan("no json here").is_err());
        assert!(parse_plan("{\"subtasks\":[]}").unwrap().is_empty());
    }

    fn leaf(id: &str, status: TaskStatus) -> TaskNode {
        TaskNode {
            id: id.into(),
            title: id.into(),
            description: String::new(),
            task: "coding".into(),
            effort: Effort::Low,
            model: "m".into(),
            route_note: None,
            status,
            depth: 1,
            children: vec![],
            result: None,
            error: None,
            started_at: None,
            finished_at: None,
            tool_calls: 1,
            atomic: false,
        }
    }

    #[test]
    fn tree_walk_and_rollup() {
        let mut root = leaf("root", TaskStatus::Running);
        let mut mid = leaf("mid", TaskStatus::Running);
        mid.children = vec![leaf("a", TaskStatus::Done), leaf("b", TaskStatus::Pending)];
        root.children = vec![mid, leaf("c", TaskStatus::Pending)];
        assert_eq!(root.next_pending().as_deref(), Some("b"));
        assert_eq!(root.leaves().len(), 3);
        root.find_mut("b").unwrap().status = TaskStatus::Done;
        root.roll_up();
        assert_eq!(root.find("mid").unwrap().status, TaskStatus::Done);
        assert_eq!(root.status, TaskStatus::Running);
        assert_eq!(root.next_pending().as_deref(), Some("c"));
        root.close_open(TaskStatus::Skipped, TaskStatus::Cancelled);
        root.roll_up();
        assert_eq!(root.find("c").unwrap().status, TaskStatus::Skipped);
        assert_eq!(root.tool_calls, 3);
    }

    #[test]
    fn validates_profiles() {
        let mut ps = vec![MultiModelProfile {
            id: String::new(),
            name: " Fast & Smart ".into(),
            description: String::new(),
            planner_model: Some("  ".into()),
            max_depth: 9,
            max_subtasks: 0,
            routes: vec![route(" Coding ", " qwen ", None)],
        }];
        validate_profiles(&mut ps).unwrap();
        assert_eq!(ps[0].id, "fast-smart");
        assert_eq!(ps[0].routes[0].task, "coding");
        assert_eq!(ps[0].planner_model, None);
        assert_eq!(ps[0].max_depth, MAX_DEPTH_LIMIT);
        assert_eq!(ps[0].max_subtasks, 1);
        ps[0].routes.clear();
        assert!(validate_profiles(&mut ps).is_err());
    }

    #[test]
    fn request_is_latest_user_turn() {
        let msgs = vec![
            json!({"role":"user","content":"first"}),
            json!({"role":"assistant","content":"done first"}),
            json!({"role":"user","content":"second"}),
            json!({"role":"user","content":"and more"}),
        ];
        let (req, hist) = request_and_history(&msgs);
        assert_eq!(req, "second\n\nand more");
        assert!(hist.contains("assistant: done first"));
    }
}
