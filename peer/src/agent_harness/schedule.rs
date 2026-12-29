//! Scheduled agent tasks: run a prompt once, every N minutes, daily or weekly (local time).
//! Each run starts a fresh session (default) or continues the same one.

use super::config::{data_dir, now_secs, ApprovalMode};
use super::mounts::{MountMode, MountRequest, MountSpec};
use super::session::SessionStatus;
use super::{AgentHarness, CreateSessionRequest};
use crate::llm_proxy::ProxyState;
use chrono::{Datelike, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Unix seconds.
    Once { at: i64 },
    Interval { every_minutes: u64 },
    /// `HH:MM`, local time.
    Daily { time: String },
    /// ISO weekdays (1 = Monday … 7 = Sunday) at `HH:MM` local time.
    Weekly { days: Vec<u8>, time: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub schedule: Schedule,
    pub prompt: String,
    pub model: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    /// Container or host execution (None = the peer's default at run time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<super::runtime::ExecutionMode>,
    /// See [`SessionMeta::unprotected`](super::session::SessionMeta).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unprotected: bool,
    #[serde(default)]
    pub mounts: Vec<MountSpec>,
    /// Runs share the container of this project, with its folders, image, network and ports. Those
    /// above and below only count for the first session of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<super::ports::PortSpec>,
    #[serde(default)]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(default)]
    pub mcp_servers: Option<Vec<String>>,
    /// Multi-model profile id (None = single model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_model: Option<String>,
    /// Continue one session across runs instead of starting a new one each time.
    #[serde(default)]
    pub reuse_session: bool,
    #[serde(default)]
    pub origin_device: Option<String>,
    pub created_at: u64,
    #[serde(default)]
    pub last_run_at: Option<u64>,
    #[serde(default)]
    pub next_run_at: Option<u64>,
    #[serde(default)]
    pub last_session_id: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub run_count: u64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScheduleRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub execution: Option<super::runtime::ExecutionMode>,
    #[serde(default)]
    pub unprotected: Option<bool>,
    #[serde(default)]
    pub mounts: Option<Vec<MountRequest>>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub ports: Option<Vec<super::ports::PortSpec>>,
    #[serde(default)]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(default)]
    pub mcp_servers: Option<Vec<String>>,
    /// Multi-model profile id; an empty string switches back to a single model.
    #[serde(default)]
    pub multi_model: Option<String>,
    #[serde(default)]
    pub reuse_session: Option<bool>,
}

fn path() -> std::path::PathBuf {
    data_dir().join("agent_schedules.json")
}

pub fn load() -> Vec<ScheduledTask> {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(tasks: &[ScheduledTask]) -> Result<(), String> {
    let p = path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(tasks).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, p).map_err(|e| e.to_string())
}

fn parse_hhmm(s: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").map_err(|_| format!("time '{s}' must be HH:MM"))
}

pub fn validate_schedule(s: &Schedule) -> Result<(), String> {
    match s {
        Schedule::Once { .. } => Ok(()),
        Schedule::Interval { every_minutes } => {
            if *every_minutes < 1 {
                Err("interval must be at least 1 minute".into())
            } else {
                Ok(())
            }
        }
        Schedule::Daily { time } => parse_hhmm(time).map(|_| ()),
        Schedule::Weekly { days, time } => {
            if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                return Err("weekly days must be 1 (Mon) … 7 (Sun)".into());
            }
            parse_hhmm(time).map(|_| ())
        }
    }
}

/// Next run strictly after `after` (unix seconds), in the local time zone.
pub fn next_run<Tz: TimeZone>(s: &Schedule, after: i64, last_run: Option<i64>, tz: &Tz) -> Option<i64> {
    match s {
        Schedule::Once { at } => (last_run.is_none()).then_some(*at),
        Schedule::Interval { every_minutes } => {
            let step = (*every_minutes as i64) * 60;
            Some(match last_run {
                Some(l) => (l + step).max(after + 1),
                None => after + step,
            })
        }
        Schedule::Daily { time } => {
            let t = parse_hhmm(time).ok()?;
            next_matching(after, tz, t, |_| true)
        }
        Schedule::Weekly { days, time } => {
            let t = parse_hhmm(time).ok()?;
            next_matching(after, tz, t, |wd| days.contains(&wd))
        }
    }
}

fn next_matching<Tz: TimeZone>(after: i64, tz: &Tz, t: NaiveTime, day_ok: impl Fn(u8) -> bool) -> Option<i64> {
    let start = tz.timestamp_opt(after, 0).single()?;
    let date = start.date_naive();
    for offset in 0..8 {
        let d = date + chrono::Duration::days(offset);
        if !day_ok(d.weekday().number_from_monday() as u8) {
            continue;
        }
        let candidate = tz.from_local_datetime(&d.and_time(t)).earliest()?;
        let ts = candidate.timestamp();
        if ts > after {
            return Some(ts);
        }
    }
    None
}

fn compute_next(task: &ScheduledTask, now: u64) -> Option<u64> {
    if !task.enabled {
        return None;
    }
    next_run(&task.schedule, now as i64, task.last_run_at.map(|t| t as i64), &Local)
        .map(|t| t.max(0) as u64)
}

pub async fn list(h: &AgentHarness) -> Vec<ScheduledTask> {
    h.schedules.read().await.clone()
}

pub(super) fn mount_requests(mounts: &[MountSpec]) -> Vec<MountRequest> {
    mounts
        .iter()
        .map(|m| MountRequest::Object {
            host: m.host.clone(),
            container: Some(m.container.clone()),
            mode: Some(m.mode),
            readonly: Some(m.mode == MountMode::Ro),
        })
        .collect()
}

pub async fn create(h: &AgentHarness, req: ScheduleRequest, remote_device: Option<String>) -> Result<ScheduledTask, String> {
    let cfg = h.config.read().await.clone();
    super::may_unprotect(&cfg, req.unprotected == Some(true), remote_device.is_some())?;
    let schedule = req.schedule.clone().ok_or("schedule is required")?;
    validate_schedule(&schedule)?;
    let prompt = req.prompt.clone().filter(|p| !p.trim().is_empty()).ok_or("prompt is required")?;
    let model = req
        .model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .or(cfg.default_model.clone())
        .ok_or("model is required")?;
    let workspace = super::device_workspace()?;
    let mounts = super::mounts::validate_mounts(
        &req.mounts.clone().unwrap_or_default(),
        &super::mounts::MountPolicy {
                allowed_roots: &cfg.allowed_mount_roots,
                remote: remote_device.is_some(),
                workspace: workspace.as_deref(),
            },
    )?;
    let now = now_secs();
    let mut task = ScheduledTask {
        id: uuid::Uuid::new_v4().to_string(),
        name: req
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| prompt.chars().take(50).collect()),
        enabled: req.enabled.unwrap_or(true),
        schedule,
        prompt,
        model,
        image: req.image.clone().filter(|i| !i.trim().is_empty()),
        network: req.network.clone(),
        execution: req.execution,
        unprotected: req.unprotected.unwrap_or(false),
        mounts,
        project: super::project_sandbox::validate_project(req.project.as_deref())?,
        ports: req.ports.clone().unwrap_or_default(),
        approval_mode: req.approval_mode.clone(),
        mcp_servers: req.mcp_servers.clone(),
        multi_model: req.multi_model.clone().filter(|m| !m.trim().is_empty()),
        reuse_session: req.reuse_session.unwrap_or(false),
        origin_device: remote_device,
        created_at: now,
        last_run_at: None,
        next_run_at: None,
        last_session_id: None,
        last_error: None,
        run_count: 0,
    };
    task.next_run_at = compute_next(&task, now);
    let mut all = h.schedules.write().await;
    all.push(task.clone());
    save(&all)?;
    Ok(task)
}

pub async fn update(h: &AgentHarness, id: &str, req: ScheduleRequest, remote_device: Option<String>) -> Result<ScheduledTask, String> {
    let cfg = h.config.read().await.clone();
    let mut all = h.schedules.write().await;
    let task = all.iter_mut().find(|t| t.id == id).ok_or("scheduled task not found")?;
    if let Some(s) = req.schedule {
        validate_schedule(&s)?;
        task.schedule = s;
        task.last_run_at = None;
    }
    if let Some(v) = req.name.filter(|n| !n.trim().is_empty()) {
        task.name = v;
    }
    if let Some(v) = req.enabled {
        task.enabled = v;
    }
    if let Some(v) = req.prompt.filter(|p| !p.trim().is_empty()) {
        task.prompt = v;
    }
    if let Some(v) = req.model.filter(|m| !m.trim().is_empty()) {
        task.model = v;
    }
    if let Some(v) = req.image {
        task.image = Some(v).filter(|i| !i.trim().is_empty());
    }
    if let Some(v) = req.network {
        task.network = Some(v);
    }
    if let Some(v) = req.execution {
        task.execution = Some(v);
    }
    if let Some(v) = req.unprotected {
        super::may_unprotect(&cfg, v && !task.unprotected, remote_device.is_some())?;
        task.unprotected = v;
    }
    if let Some(m) = req.mounts {
        let workspace = super::device_workspace()?;
        task.mounts = super::mounts::validate_mounts(
            &m,
            &super::mounts::MountPolicy {
                allowed_roots: &cfg.allowed_mount_roots,
                remote: remote_device.is_some(),
                workspace: workspace.as_deref(),
            },
        )?;
    }
    if let Some(v) = req.project {
        task.project = super::project_sandbox::validate_project(Some(&v))?;
    }
    if let Some(v) = req.ports {
        task.ports = v;
    }
    if let Some(v) = req.approval_mode {
        task.approval_mode = Some(v);
    }
    if let Some(v) = req.mcp_servers {
        task.mcp_servers = Some(v);
    }
    if let Some(v) = req.multi_model {
        task.multi_model = Some(v).filter(|m| !m.trim().is_empty());
    }
    if let Some(v) = req.reuse_session {
        task.reuse_session = v;
    }
    task.next_run_at = compute_next(task, now_secs());
    let out = task.clone();
    save(&all)?;
    Ok(out)
}

pub async fn delete(h: &AgentHarness, id: &str) -> Result<(), String> {
    let mut all = h.schedules.write().await;
    let before = all.len();
    all.retain(|t| t.id != id);
    if all.len() == before {
        return Err("scheduled task not found".into());
    }
    save(&all)?;
    drop(all);
    h.forget_agent(id).await;
    h.forget_member(id).await;
    Ok(())
}

/// Start one run of `id` now. Returns the session id.
pub async fn run_now(h: &Arc<AgentHarness>, id: &str) -> Result<String, String> {
    let task = h
        .schedules
        .read()
        .await
        .iter()
        .find(|t| t.id == id)
        .cloned()
        .ok_or("scheduled task not found")?;
    let result = start_run(h, &task).await;
    let now = now_secs();
    let mut all = h.schedules.write().await;
    if let Some(t) = all.iter_mut().find(|t| t.id == id) {
        t.last_run_at = Some(now);
        t.run_count += 1;
        match &result {
            Ok(sid) => {
                t.last_session_id = Some(sid.clone());
                t.last_error = None;
            }
            Err(e) => t.last_error = Some(e.clone()),
        }
        if matches!(t.schedule, Schedule::Once { .. }) {
            t.enabled = false;
        }
        t.next_run_at = compute_next(t, now);
    }
    let _ = save(&all);
    result
}

async fn start_run(h: &Arc<AgentHarness>, task: &ScheduledTask) -> Result<String, String> {
    let stamp = Local::now().format("%Y-%m-%d %H:%M").to_string();
    if task.reuse_session {
        if let Some(sid) = task.last_session_id.as_deref() {
            if let Some(s) = h.get(sid).await {
                let status = s.meta().await.status;
                if matches!(status, SessionStatus::Running | SessionStatus::Starting | SessionStatus::WaitingApproval) {
                    return Err("previous run is still in progress".into());
                }
                h.send_message(sid, format!("[Scheduled run {stamp}] {}", task.prompt), false, Vec::new()).await?;
                return Ok(sid.to_string());
            }
        }
    }
    let meta = h
        .create_session(
            CreateSessionRequest {
                title: Some(format!("⏰ {} · {stamp}", task.name)),
                model: Some(task.model.clone()),
                image: task.image.clone(),
                network: task.network.clone(),
                mounts: mount_requests(&task.mounts),
                // Without a project every run may get its own container, and only one can have a port.
                ports: if task.project.is_some() { task.ports.clone() } else { Vec::new() },
                project: task.project.clone(),
                workdir: None,
                approval_mode: task.approval_mode.clone(),
                execution: task.execution,
                unprotected: task.unprotected,
                prompt: Some(task.prompt.clone()),
                mcp_servers: task.mcp_servers.clone(),
                schedule_id: Some(task.id.clone()),
                multi_model: task.multi_model.clone(),
            },
            task.origin_device.clone(),
        )
        .await?;
    Ok(meta.id)
}

/// Background ticker that starts due tasks.
pub fn spawn(state: ProxyState) {
    tokio::spawn(async move {
        let h = super::harness(&state);
        // Recompute next runs at boot (missed runs while offline are skipped, not replayed).
        {
            let now = now_secs();
            let mut all = h.schedules.write().await;
            for t in all.iter_mut() {
                if t.next_run_at.map(|n| n < now).unwrap_or(true) {
                    t.next_run_at = compute_next(t, now);
                }
            }
            let _ = save(&all);
        }
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            if !h.config.read().await.enabled {
                continue;
            }
            let now = now_secs();
            let due: Vec<String> = h
                .schedules
                .read()
                .await
                .iter()
                .filter(|t| t.enabled && t.next_run_at.map(|n| n <= now).unwrap_or(false))
                .map(|t| t.id.clone())
                .collect();
            for id in due {
                if let Err(e) = run_now(&h, &id).await {
                    eprintln!("⏰ Scheduled agent task {id} failed: {e}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};

    fn ts(tz: &FixedOffset, y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        tz.with_ymd_and_hms(y, m, d, h, min, 0).unwrap().timestamp()
    }

    #[test]
    fn daily_and_weekly() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        // Monday 2026-12-14 10:00 local.
        let now = ts(&tz, 2026, 12, 14, 10, 0);
        let daily = Schedule::Daily { time: "09:30".into() };
        assert_eq!(next_run(&daily, now, None, &tz), Some(ts(&tz, 2026, 12, 15, 9, 30)));
        let daily_later = Schedule::Daily { time: "18:00".into() };
        assert_eq!(next_run(&daily_later, now, None, &tz), Some(ts(&tz, 2026, 12, 14, 18, 0)));
        // Wed and Fri at 08:00.
        let weekly = Schedule::Weekly { days: vec![3, 5], time: "08:00".into() };
        assert_eq!(next_run(&weekly, now, None, &tz), Some(ts(&tz, 2026, 12, 16, 8, 0)));
    }

    #[test]
    fn interval_and_once() {
        let tz = FixedOffset::east_opt(0).unwrap();
        let s = Schedule::Interval { every_minutes: 30 };
        assert_eq!(next_run(&s, 1000, None, &tz), Some(2800));
        assert_eq!(next_run(&s, 5000, Some(1000), &tz), Some(5001));
        let once = Schedule::Once { at: 9000 };
        assert_eq!(next_run(&once, 1000, None, &tz), Some(9000));
        assert_eq!(next_run(&once, 1000, Some(9000), &tz), None);
    }

    #[test]
    fn validation() {
        assert!(validate_schedule(&Schedule::Daily { time: "25:00".into() }).is_err());
        assert!(validate_schedule(&Schedule::Weekly { days: vec![0], time: "08:00".into() }).is_err());
        assert!(validate_schedule(&Schedule::Interval { every_minutes: 0 }).is_err());
        assert!(validate_schedule(&Schedule::Weekly { days: vec![1, 7], time: "08:00".into() }).is_ok());
    }
}
