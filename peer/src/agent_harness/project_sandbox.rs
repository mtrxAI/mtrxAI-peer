//! One container for all the sessions of a project: they see the same files, installed programs and
//! running servers. The user interface sends the project's id (see [`super::projects`]). Sessions started
//! without one, for example through the API, share a container when they ask for the same folders.
//!
//! The container's settings (folders, image, network, ports) are repeated in every session that uses
//! it and kept equal, so the peer needs no list of containers.

use super::mounts::{validate_mounts, MountPolicy, MountRequest, MountSpec};
use super::ports::PortSpec;
use super::runtime::ExecutionMode;
use super::sandbox;
use super::schedule::mount_requests;
use super::session::{Session, SessionMeta};
use super::AgentHarness;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;

pub fn validate_project(id: Option<&str>) -> Result<Option<String>, String> {
    let Some(id) = id.map(str::trim).filter(|i| !i.is_empty()) else {
        return Ok(None);
    };
    if id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return Err("a project id has up to 64 letters, digits, '-' and '_'".into());
    }
    Ok(Some(id.to_string()))
}

/// Whether two sessions ask for the same container. Ports are left out: only one container can have
/// them, and a session that joins gets them.
pub fn same_sandbox(a: &SessionMeta, b: &SessionMeta) -> bool {
    a.execution == ExecutionMode::Container
        && b.execution == ExecutionMode::Container
        && a.image == b.image
        && a.network == b.network
        && a.mounts == b.mounts
}

/// New settings for the container of a project.
#[derive(Debug, Deserialize)]
pub struct ProjectSandboxRequest {
    #[serde(default)]
    pub mounts: Vec<MountRequest>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub ports: Vec<PortSpec>,
}

impl AgentHarness {
    /// Held while a container is created, replaced or removed.
    pub(super) async fn lock_container(&self, name: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut all = self.container_locks.lock().await;
            all.retain(|_, l| Arc::strong_count(l) > 1);
            all.entry(name.to_string()).or_default().clone()
        };
        lock.lock_owned().await
    }

    /// Sessions in the container `name`, without the session `except`; the latest first.
    pub(super) async fn sharing(&self, name: &str, except: &str) -> Vec<Arc<Session>> {
        self.container_sessions(|m| m.container == name && m.id != except).await
    }

    async fn container_sessions(&self, wanted: impl Fn(&SessionMeta) -> bool) -> Vec<Arc<Session>> {
        let all: Vec<Arc<Session>> = self.sessions.read().await.values().cloned().collect();
        let mut out = Vec::new();
        for s in all {
            let m = s.meta().await;
            if m.execution == ExecutionMode::Container && wanted(&m) {
                out.push((m.created_at, s));
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out.into_iter().map(|(_, s)| s).collect()
    }

    /// A session that already has the project's container.
    pub(super) async fn in_project(&self, project: Option<&str>) -> Option<Arc<Session>> {
        let project = project?;
        self.container_sessions(|m| m.project.as_deref() == Some(project)).await.into_iter().next()
    }

    /// A session on the same folders whose container suits `new`. Without folders there is nothing to
    /// tell that two sessions belong together.
    pub(super) async fn on_same_folders(&self, new: &SessionMeta) -> Option<Arc<Session>> {
        if new.mounts.is_empty() {
            return None;
        }
        self.container_sessions(|m| {
            m.id != new.id && same_sandbox(m, new) && (new.ports.is_empty() || new.ports == m.ports)
        })
        .await
        .into_iter()
        .next()
    }

    /// Whether a paired device may start sessions in the container of `with`: it could have mounted
    /// those folders itself, or it works in there already.
    pub(super) async fn device_may_join(&self, device: &str, with: &SessionMeta, allowed_roots: &[String]) -> Result<(), String> {
        for s in self.sharing(&with.container, "").await {
            if s.meta().await.origin_device.as_deref() == Some(device) {
                return Ok(());
            }
        }
        validate_mounts(&mount_requests(&with.mounts), &MountPolicy { allowed_roots, remote: true, workspace: None }).map(|_| ())
    }

    /// Fails when another session is using the container, whose programs would be stopped.
    pub(super) async fn require_others_idle(&self, others: &[Arc<Session>]) -> Result<(), String> {
        for s in others {
            // Someone holding the task is about to start or stop it.
            let working = s.task.try_lock().map_or(true, |t| t.as_ref().is_some_and(|t| !t.is_finished()));
            if working {
                return Err(format!(
                    "the session '{}' is working in the same sandbox, which would have to restart: stop it or wait until it has finished",
                    s.meta().await.title
                ));
            }
        }
        Ok(())
    }

    /// Change the container of a project, for all its sessions. `None` when it has none yet.
    pub async fn set_project_sandbox(&self, project: &str, req: ProjectSandboxRequest) -> Result<Option<SessionMeta>, String> {
        let project = validate_project(Some(project))?;
        let Some(session) = self.in_project(project.as_deref()).await else {
            return Ok(None);
        };
        // Held to the end, so that no message starts the agent meanwhile.
        let task = session.task.lock().await;
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err(format!("the session '{}' is working: stop it first", session.meta().await.title));
        }
        let cfg = self.config.read().await.clone();
        let old = session.meta().await;
        let mounts = validate_mounts(&req.mounts, &MountPolicy { allowed_roots: &cfg.allowed_mount_roots, remote: false, workspace: None })?;
        let image = req.image.filter(|i| !i.trim().is_empty()).unwrap_or_else(|| cfg.default_image.clone());
        super::validate_image(&image)?;
        let network = req.network.unwrap_or_else(|| cfg.default_network.clone());
        super::validate_network(&network)?;
        let mut new = SessionMeta { mounts, image, network, ports: req.ports, ..old.clone() };
        new.fix_workdir(&old.mounts);
        self.check_ports(&cfg, &new, &old.ports).await?;
        self.apply_session(&session, &old, &new).await?;
        Ok(Some(session.meta().await))
    }

    /// Remove what a deleted session had in its container, or the container after the last one.
    pub(super) async fn leave_container(&self, meta: &SessionMeta) {
        let _container = self.lock_container(&meta.container).await;
        let Ok(cli) = self.container_cli().await else {
            return;
        };
        if !self.sharing(&meta.container, &meta.id).await.is_empty() {
            sandbox::remove_folder(&cli, &meta.container, &super::uploads::visible_dir(&meta.id, false)).await;
            return;
        }
        let _ = sandbox::remove(&cli, &meta.container).await;
        if let Some(image) = &meta.saved_image {
            sandbox::remove_image(&cli, image).await;
        }
    }
}

impl SessionMeta {
    /// Take over the container of `from` and its settings.
    pub fn adopt_sandbox(&mut self, from: &SessionMeta) {
        let had = std::mem::replace(&mut self.mounts, from.mounts.clone());
        self.container = from.container.clone();
        self.image = from.image.clone();
        self.saved_image = from.saved_image.clone();
        self.network = from.network.clone();
        self.ports = from.ports.clone();
        self.fix_workdir(&had);
    }

    /// After the folders changed from `had`: a session whose working directory was in a folder that
    /// is gone, or that had no folder, works in the first one.
    fn fix_workdir(&mut self, had: &[MountSpec]) {
        let within = |list: &[MountSpec]| list.iter().any(|m| std::path::Path::new(&self.workdir).starts_with(&m.container));
        if !within(&self.mounts) && (within(had) || had.is_empty()) {
            self.workdir = super::default_workdir(&self.mounts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_ids() {
        assert_eq!(validate_project(Some(" p1-a_B ")).unwrap().as_deref(), Some("p1-a_B"));
        assert_eq!(validate_project(Some("")).unwrap(), None);
        for bad in ["../x", "a b", "a/b", &"x".repeat(65)] {
            assert!(validate_project(Some(bad)).is_err(), "{bad}");
        }
    }
}
