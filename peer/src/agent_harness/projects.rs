//! Projects of the user interface: they group sessions and scheduled tasks and hold the settings that
//! new ones start from. They are kept on the peer the agents run on, so that its own dashboard and
//! every paired device show the same ones.

use super::config::{data_dir, now_secs, AgentHarnessConfig, ApprovalMode};
use super::mounts::{validate_mounts, MountMode, MountPolicy, MountRequest};
use super::project_sandbox::validate_project;
use super::runtime::ExecutionMode;
use super::AgentHarness;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectFolder {
    pub host: String,
    /// Empty for the default path.
    #[serde(default)]
    pub container: String,
    pub mode: MountMode,
}

/// A port as the form shows it; checked when a session opens it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectPort {
    #[serde(default)]
    pub inside: Option<u16>,
    #[serde(default)]
    pub outside: Option<u16>,
    pub protocol: String,
}

fn default_network() -> String {
    "bridge".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Project {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mounts: Vec<ProjectFolder>,
    /// Empty for the peer's default.
    #[serde(default)]
    pub image: String,
    #[serde(default = "default_network")]
    pub network: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<ExecutionMode>,
    /// See [`SessionMeta::unprotected`](super::session::SessionMeta).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unprotected: bool,
    #[serde(default)]
    pub ports: Vec<ProjectPort>,
    #[serde(default)]
    pub approval_mode: ApprovalMode,
    #[serde(default)]
    pub model: String,
    /// Multi-model profile id; empty for a single model.
    #[serde(default)]
    pub multi_model: String,
    /// Names of the MCP servers its sessions use; missing for all enabled ones, also those added later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<String>>,
    #[serde(default)]
    pub created_at: u64,
}

/// What the peer keeps, and what the user interface gets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Projects {
    #[serde(default)]
    pub projects: Vec<Project>,
    /// Sessions the user moved: id to project, or to "" for none. The others belong to the project
    /// they were started in.
    #[serde(default)]
    pub sessions: HashMap<String, String>,
    /// The same for scheduled tasks.
    #[serde(default)]
    pub schedules: HashMap<String, String>,
}

impl Projects {
    pub(super) fn mcp_servers_of(&self, project: &str) -> Option<Vec<String>> {
        self.projects.iter().find(|p| p.id == project)?.mcp_servers.clone()
    }
}

fn path() -> std::path::PathBuf {
    data_dir().join("agent_projects.json")
}

pub fn load() -> Projects {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(all: &Projects) -> Result<(), String> {
    let p = path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, p).map_err(|e| e.to_string())
}

/// Settings chosen on a paired device are later used by sessions started on the computer: the device
/// may only choose what it could give to a session of its own. What was there already stays valid.
fn check_from_device(cfg: &AgentHarnessConfig, workspace: Option<&std::path::Path>, new: &Project, old: Option<&Project>) -> Result<(), String> {
    super::may_unprotect(cfg, new.unprotected && !old.is_some_and(|o| o.unprotected), true)?;
    let on_host = |p: &Project| p.execution == Some(ExecutionMode::Host);
    if on_host(new) && !old.is_some_and(on_host) && !AgentHarness::host_allowed(cfg, true) {
        return Err("this peer does not let paired devices run agents directly on the computer".into());
    }
    if old.is_some_and(|o| o.mounts == new.mounts) {
        return Ok(());
    }
    let mounts: Vec<MountRequest> = new
        .mounts
        .iter()
        .map(|m| MountRequest::Object {
            host: m.host.clone(),
            container: Some(m.container.clone()).filter(|c| !c.trim().is_empty()),
            mode: Some(m.mode),
            readonly: None,
        })
        .collect();
    validate_mounts(&mounts, &MountPolicy { allowed_roots: &cfg.allowed_mount_roots, remote: true, workspace }).map(|_| ())
}

#[derive(Debug, Clone, Copy)]
pub enum Member {
    Session,
    Schedule,
}

impl AgentHarness {
    pub async fn list_projects(&self) -> Projects {
        self.projects.read().await.clone()
    }

    async fn change_projects(&self, change: impl FnOnce(&mut Projects) -> Result<(), String>) -> Result<Projects, String> {
        let mut all = self.projects.write().await;
        let mut new = all.clone();
        change(&mut new)?;
        save(&new)?;
        *all = new.clone();
        Ok(new)
    }

    /// Add the project `id`, or change it.
    pub async fn save_project(&self, id: &str, mut project: Project, from_device: bool) -> Result<Projects, String> {
        project.id = validate_project(Some(id))?.ok_or("a project needs an id")?;
        project.name = project.name.trim().to_string();
        if project.name.is_empty() || project.name.chars().count() > 200 {
            return Err("a project needs a name of up to 200 characters".into());
        }
        super::validate_image(&project.image)?;
        super::validate_network(&project.network)?;
        if project.created_at == 0 {
            project.created_at = now_secs();
        }
        let cfg = self.config.read().await.clone();
        let workspace = super::device_workspace()?;
        let has_container = from_device && self.in_project(Some(&project.id)).await.is_some();
        self.change_projects(|all| {
            let old = all.projects.iter().position(|p| p.id == project.id);
            if from_device {
                let old = old.map(|i| &all.projects[i]);
                if let (true, Some(old)) = (has_container, old) {
                    // The device sees the settings of the container and cannot change those.
                    project.mounts = old.mounts.clone();
                    project.image = old.image.clone();
                    project.network = old.network.clone();
                    project.ports = old.ports.clone();
                }
                check_from_device(&cfg, workspace.as_deref(), &project, old)?;
            }
            match old {
                Some(i) => all.projects[i] = project,
                None => all.projects.push(project),
            }
            Ok(())
        })
        .await
    }

    /// Its sessions and scheduled tasks stay.
    pub async fn delete_project(&self, id: &str) -> Result<Projects, String> {
        self.change_projects(|all| {
            all.projects.retain(|p| p.id != id);
            all.sessions.retain(|_, p| p != id);
            all.schedules.retain(|_, p| p != id);
            Ok(())
        })
        .await
    }

    /// Show a session or scheduled task in another project, or in none. Its container stays the same.
    pub async fn move_to_project(&self, kind: Member, id: &str, project: Option<&str>) -> Result<Projects, String> {
        let known = match kind {
            Member::Session => self.get(id).await.is_some(),
            Member::Schedule => self.schedules.read().await.iter().any(|t| t.id == id),
        };
        if !known {
            return Err("session or scheduled task not found".into());
        }
        let project = project.unwrap_or_default();
        self.change_projects(|all| {
            if !project.is_empty() && !all.projects.iter().any(|p| p.id == project) {
                return Err("project not found".into());
            }
            let moved = match kind {
                Member::Session => &mut all.sessions,
                Member::Schedule => &mut all.schedules,
            };
            moved.insert(id.to_string(), project.to_string());
            Ok(())
        })
        .await
    }

    /// After a session or scheduled task was deleted.
    pub(super) async fn forget_member(&self, id: &str) {
        let all = self.projects.read().await;
        let moved = all.sessions.contains_key(id) || all.schedules.contains_key(id);
        drop(all);
        if moved {
            let _ = self
                .change_projects(|all| {
                    all.sessions.remove(id);
                    all.schedules.remove(id);
                    Ok(())
                })
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(host: &std::path::Path) -> Project {
        serde_json::from_value(serde_json::json!({
            "name": "p", "mounts": [{"host": host, "container": "", "mode": "rw"}],
        }))
        .unwrap()
    }

    #[test]
    fn a_device_chooses_only_what_its_sessions_could_use() {
        let dir = std::env::temp_dir().join(format!("mtrxai-projects-{}", uuid::Uuid::new_v4()));
        let (shared, private) = (dir.join("shared"), dir.join("private"));
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        let mut cfg = AgentHarnessConfig {
            allowed_mount_roots: vec![shared.to_string_lossy().to_string()],
            allow_host_for_remote: false,
            protect_computer: true,
            ..Default::default()
        };
        let check = |cfg: &AgentHarnessConfig, new: &Project, old: Option<&Project>| check_from_device(cfg, None, new, old);

        assert!(check(&cfg, &project(&shared), None).is_ok());
        let own = project(&private);
        assert!(check(&cfg, &own, None).is_err());
        // The rest of a project made on the computer can be changed.
        assert!(check(&cfg, &Project { name: "new".into(), ..own.clone() }, Some(&own)).is_ok());
        let mut read_only = own.clone();
        read_only.mounts[0].mode = MountMode::Ro;
        assert!(check(&cfg, &own, Some(&read_only)).is_err(), "no write access that was not there");

        let host = Project { execution: Some(ExecutionMode::Host), ..project(&shared) };
        assert!(check(&cfg, &host, None).is_err());
        cfg.allow_host_for_remote = true;
        assert!(check(&cfg, &host, None).is_ok());
        let unprotected = Project { unprotected: true, ..host.clone() };
        assert!(check(&cfg, &unprotected, Some(&host)).is_err());
        assert!(check(&cfg, &unprotected, Some(&unprotected)).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
