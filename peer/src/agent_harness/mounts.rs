//! Docker-style bind mount specs (`host:container[:ro|rw]`) and the host-side policy that decides
//! which paths an agent sandbox may see.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MountMode {
    Ro,
    #[default]
    Rw,
}

impl MountMode {
    pub fn as_str(self) -> &'static str {
        match self {
            MountMode::Ro => "ro",
            MountMode::Rw => "rw",
        }
    }
}

/// A validated bind mount.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MountSpec {
    /// Canonical host path.
    pub host: String,
    /// Absolute path inside the container.
    pub container: String,
    pub mode: MountMode,
}

impl MountSpec {
    /// Added by the peer (skills, uploaded files), not a folder the user chose.
    pub fn is_builtin(&self) -> bool {
        [super::context::SKILLS_MOUNT, super::uploads::CONTAINER_DIR].contains(&self.container.as_str())
    }

    /// `--mount` argument (avoids `-v` colon ambiguity with Windows drive letters).
    pub fn docker_mount_arg(&self) -> String {
        let mut s = format!(
            "type=bind,source={},target={}",
            self.host.replace(',', "\\,"),
            self.container
        );
        if self.mode == MountMode::Ro {
            s.push_str(",readonly");
        }
        s
    }

    pub fn to_docker_string(&self) -> String {
        format!("{}:{}:{}", self.host, self.container, self.mode.as_str())
    }
}

/// Request form: either a docker string or an object.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MountRequest {
    Spec(String),
    Object {
        host: String,
        #[serde(default)]
        container: Option<String>,
        #[serde(default)]
        mode: Option<MountMode>,
        #[serde(default)]
        readonly: Option<bool>,
    },
}

/// Parsed but not yet validated against the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMount {
    pub host: String,
    pub container: String,
    pub mode: MountMode,
}

fn parse_mode(s: &str) -> Option<MountMode> {
    // Docker accepts comma-separated options (e.g. `ro,z`); we honour ro/rw and ignore SELinux
    // relabel flags.
    let mut mode = None;
    for opt in s.split(',') {
        match opt.trim() {
            "ro" | "readonly" => mode = Some(MountMode::Ro),
            "rw" => mode = Some(MountMode::Rw),
            "z" | "Z" | "" | "cached" | "delegated" | "consistent" => {}
            _ => return None,
        }
    }
    Some(mode.unwrap_or(MountMode::Rw))
}

/// Parse `host:container[:mode]`. Windows drive letters (`C:\src:/workspace:ro`) are supported.
pub fn parse_mount_spec(spec: &str) -> Result<RawMount, String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err("empty mount spec".into());
    }
    // Container paths are always absolute unix paths, so the separator before the container
    // path is the last ":/" in the string (after stripping an optional mode suffix).
    let (rest, mode) = match spec.rsplit_once(':') {
        Some((head, tail)) if !tail.starts_with('/') && !tail.contains('\\') && head.contains(":/") => {
            let mode = parse_mode(tail).ok_or_else(|| format!("invalid mount mode '{tail}'"))?;
            (head, mode)
        }
        _ => (spec, MountMode::Rw),
    };
    let idx = rest
        .rfind(":/")
        .ok_or_else(|| format!("mount '{spec}' must be host:container[:ro|rw]"))?;
    let host = &rest[..idx];
    let container = &rest[idx + 1..];
    if host.is_empty() {
        return Err(format!("mount '{spec}' has an empty host path"));
    }
    Ok(RawMount {
        host: host.to_string(),
        container: container.to_string(),
        mode,
    })
}

impl MountRequest {
    pub fn to_raw(&self, default_container: &str) -> Result<RawMount, String> {
        match self {
            MountRequest::Spec(s) => {
                // Bare host path → mount at default container path.
                if !s.contains(":/") || is_bare_windows_path(s) {
                    return Ok(RawMount {
                        host: s.trim().to_string(),
                        container: default_container.to_string(),
                        mode: MountMode::Rw,
                    });
                }
                parse_mount_spec(s)
            }
            MountRequest::Object {
                host,
                container,
                mode,
                readonly,
            } => Ok(RawMount {
                host: host.trim().to_string(),
                container: container
                    .clone()
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or_else(|| default_container.to_string()),
                mode: if readonly == &Some(true) {
                    MountMode::Ro
                } else {
                    mode.unwrap_or_default()
                },
            }),
        }
    }
}

fn is_bare_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
        && s[2..].matches(":/").count() == 0
}

const RESERVED_CONTAINER_PATHS: &[&str] = &[
    "/", "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin",
    "/sys", "/usr", "/var", "/tmp",
];

pub fn validate_container_path(p: &str) -> Result<String, String> {
    if !p.starts_with('/') {
        return Err(format!("container path '{p}' must be absolute"));
    }
    if p.contains(':') || p.contains(',') || p.contains('\0') {
        return Err(format!("container path '{p}' contains invalid characters"));
    }
    let path = Path::new(p);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("container path '{p}' must not contain '..'"));
    }
    let normalized = p.trim_end_matches('/');
    let normalized = if normalized.is_empty() { "/" } else { normalized };
    if RESERVED_CONTAINER_PATHS.contains(&normalized) {
        return Err(format!("container path '{p}' is reserved"));
    }
    Ok(normalized.to_string())
}

/// Host paths that must never be exposed to an agent (or contained in a mount).
fn sensitive_host_paths() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [
        "/var/run/docker.sock",
        "/run/docker.sock",
        "/etc",
        "/proc",
        "/sys",
        "/dev",
        "/boot",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = home_dir() {
        for d in [".ssh", ".gnupg", ".aws", ".docker", ".kube", ".config/gcloud", ".azure"] {
            out.push(home.join(d));
        }
    }
    // Harness/client secrets (pairing keys, p2p tokens) must stay on the host.
    out.push(super::config::config_path());
    out.push(super::config::sessions_dir());
    out.push(PathBuf::from(crate::client_config::client_config_path()));
    out.into_iter()
        .map(|p| {
            std::fs::canonicalize(&p)
                .unwrap_or_else(|_| std::path::absolute(&p).unwrap_or(p))
        })
        .collect()
}

pub(super) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// A folder of this computer as typed by the user. On Windows people also copy paths from a WSL or
/// Git Bash terminal, which name the drives differently.
pub(super) fn native_path(p: &str) -> String {
    let p = p.trim();
    if cfg!(windows) {
        windows_drive_path(p).unwrap_or_else(|| p.to_string())
    } else {
        p.to_string()
    }
}

/// `/mnt/c/src` (WSL) and `/c/src` (Git Bash) → `C:\src`. `None` for anything else.
fn windows_drive_path(p: &str) -> Option<String> {
    let rest = p.strip_prefix("/mnt/").or_else(|| p.strip_prefix('/'))?;
    let (drive, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let &[letter] = drive.as_bytes() else { return None };
    letter
        .is_ascii_alphabetic()
        .then(|| format!("{}:\\{}", letter.to_ascii_uppercase() as char, rest.replace('/', "\\")))
}

/// Why `host` (not absolute for this system) cannot be used.
pub(super) fn not_absolute(host: &str) -> String {
    if cfg!(windows) && host.starts_with('/') {
        format!("'{host}' is a Linux path, which Windows cannot open: write it as C:\\folder, or \\\\wsl.localhost\\<distribution>\\folder for a folder inside WSL")
    } else {
        format!("host path '{host}' must be absolute")
    }
}

/// Policy inputs for [`validate_mounts`].
pub struct MountPolicy<'a> {
    pub allowed_roots: &'a [String],
    /// Remote (P2P) callers must match an allowed root.
    pub remote: bool,
    /// Devices without containers: the only folder agents may use. It replaces `allowed_roots`;
    /// hosts may be plain names (`my-app`), and missing folders inside it are created.
    pub workspace: Option<&'a Path>,
}

/// Path `host` stands for inside the workspace.
fn workspace_path(root: &Path, host: &str) -> Result<PathBuf, String> {
    let p = Path::new(host.trim());
    let rel = if p.is_absolute() {
        p.strip_prefix(root)
            .map(Path::to_path_buf)
            .or_else(|_| {
                let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                canon.strip_prefix(root).map(Path::to_path_buf)
            })
            .map_err(|_| format!("agents on this device can only use folders inside {}", root.display()))?
    } else {
        p.to_path_buf()
    };
    let valid = rel.components().all(|c| match c {
        Component::Normal(n) => !n.to_string_lossy().starts_with('.'),
        _ => false,
    });
    if !valid {
        return Err(format!("'{host}' is not a valid folder name"));
    }
    Ok(root.join(rel))
}

/// Resolve `host` inside the workspace, creating the folder when missing.
fn workspace_folder(root: &Path, host: &str) -> Result<PathBuf, String> {
    let dir = workspace_path(root, host)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("folder '{}' cannot be created: {e}", dir.display()))?;
    Ok(dir)
}

/// Where `host` would be created, or `None` when the folder exists already.
pub(super) fn missing_workspace_folder(root: &Path, host: &str) -> Result<Option<PathBuf>, String> {
    let dir = workspace_path(root, host)?;
    if dir.exists() {
        return Ok(None);
    }
    // The closest existing parent must not lead elsewhere through a symlink.
    let parent = dir.ancestors().skip(1).find_map(|p| std::fs::canonicalize(p).ok());
    if !parent.is_some_and(|p| p.starts_with(root)) {
        return Err(format!("agents on this device can only use folders inside {}", root.display()));
    }
    Ok(Some(dir))
}

pub fn validate_mounts(
    requests: &[MountRequest],
    policy: &MountPolicy<'_>,
) -> Result<Vec<MountSpec>, String> {
    if policy.remote && policy.workspace.is_none() && policy.allowed_roots.is_empty() && !requests.is_empty() {
        return Err(
            "remote sessions can only mount paths under allowed mount roots; configure them on the desktop peer first"
                .into(),
        );
    }
    let roots: Vec<PathBuf> = match policy.workspace {
        Some(w) => vec![w.to_path_buf()],
        None => policy
            .allowed_roots
            .iter()
            .filter(|r| !r.trim().is_empty())
            .map(|r| std::fs::canonicalize(r.trim()).unwrap_or_else(|_| PathBuf::from(r.trim())))
            .collect(),
    };
    let sensitive = sensitive_host_paths();
    let mut out: Vec<MountSpec> = Vec::new();
    for (i, req) in requests.iter().enumerate() {
        let default_container = if i == 0 {
            "/workspace".to_string()
        } else {
            format!("/workspace{i}")
        };
        let raw = req.to_raw(&default_container)?;
        let host_path = match policy.workspace {
            Some(w) => workspace_folder(w, &raw.host)?,
            None => PathBuf::from(native_path(&raw.host)),
        };
        if !host_path.is_absolute() {
            return Err(not_absolute(&raw.host));
        }
        let canonical = std::fs::canonicalize(&host_path)
            .map_err(|e| format!("host path '{}' is not accessible: {e}", raw.host))?;
        if canonical.parent().is_none() {
            return Err("mounting the filesystem root is not allowed".into());
        }
        for s in &sensitive {
            if canonical.starts_with(s) || s.starts_with(&canonical) {
                return Err(format!(
                    "host path '{}' is or contains a protected location ({})",
                    canonical.display(),
                    s.display()
                ));
            }
        }
        if !roots.is_empty() && !roots.iter().any(|r| canonical.starts_with(r)) {
            return Err(format!(
                "host path '{}' is outside the allowed mount roots",
                canonical.display()
            ));
        }
        let container = validate_container_path(&raw.container)?;
        if out.iter().any(|m| m.container == container) {
            return Err(format!("container path '{container}' is mounted twice"));
        }
        out.push(MountSpec {
            host: super::runtime::plain_path(&canonical.to_string_lossy()),
            container,
            mode: raw.mode,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_specs() {
        assert_eq!(
            parse_mount_spec("/home/me/src:/workspace:ro").unwrap(),
            RawMount {
                host: "/home/me/src".into(),
                container: "/workspace".into(),
                mode: MountMode::Ro
            }
        );
        assert_eq!(
            parse_mount_spec("/data:/data").unwrap().mode,
            MountMode::Rw
        );
        assert_eq!(
            parse_mount_spec("/data:/data:rw,z").unwrap().mode,
            MountMode::Rw
        );
        let win = parse_mount_spec("C:\\code\\app:/workspace:ro").unwrap();
        assert_eq!(win.host, "C:\\code\\app");
        assert_eq!(win.container, "/workspace");
        assert_eq!(win.mode, MountMode::Ro);
        assert!(parse_mount_spec("/data:/data:rx").is_err());
        assert!(parse_mount_spec("relative").is_err());
    }

    #[test]
    fn wsl_and_git_bash_paths_name_windows_drives() {
        for (typed, path) in [
            ("/mnt/c/GIT/hyDBrid", r"C:\GIT\hyDBrid"),
            ("/mnt/D/a b/", r"D:\a b\"),
            ("/c/GIT/app", r"C:\GIT\app"),
            ("/mnt/c", r"C:\"),
        ] {
            assert_eq!(windows_drive_path(typed).as_deref(), Some(path), "{typed}");
        }
        for other in ["/mnt/data/x", "/mnt", "/mnt/", "/", "/home/me", "c/x", r"C:\x", "/mnt//x", "/mnt/é/x"] {
            assert_eq!(windows_drive_path(other), None, "{other}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn linux_paths_stay_as_typed() {
        assert_eq!(native_path("/mnt/c/GIT"), "/mnt/c/GIT");
    }

    #[cfg(windows)]
    #[test]
    fn mounts_folders_typed_the_wsl_way() {
        let base = std::env::temp_dir().join(format!("mtrxai-wsl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        let plain = base.to_string_lossy().replace('\\', "/");
        let (drive, rest) = plain.split_once(":/").unwrap();
        let p = MountPolicy { allowed_roots: &[], remote: false, workspace: None };
        let mount = |h: String| validate_mounts(&[MountRequest::Spec(h)], &p);
        let want = mount(base.to_string_lossy().to_string()).unwrap();
        let wsl = format!("/mnt/{}/{rest}", drive.to_lowercase());
        assert_eq!(mount(wsl.clone()).unwrap(), want);
        assert_eq!(mount(format!("{wsl}:/workspace")).unwrap(), want);
        assert!(mount("/home/me/app".into()).unwrap_err().contains("Linux path"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn container_paths_are_checked() {
        assert!(validate_container_path("/workspace").is_ok());
        assert!(validate_container_path("/etc").is_err());
        assert!(validate_container_path("/workspace/../etc").is_err());
        assert!(validate_container_path("workspace").is_err());
        assert!(validate_container_path("/").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn missing_device_folders_are_found_without_creating_them() {
        let base = std::env::temp_dir().join(format!("mtrxai-missing-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("have")).unwrap();
        let root = std::fs::canonicalize(&base).unwrap();
        assert_eq!(missing_workspace_folder(&root, "have").unwrap(), None);
        assert_eq!(missing_workspace_folder(&root, "new/deep").unwrap(), Some(root.join("new/deep")));
        assert!(!root.join("new").exists());
        assert!(missing_workspace_folder(&root, "../x").is_err());
        assert!(missing_workspace_folder(&root, "/etc/x").is_err());
        std::os::unix::fs::symlink("/tmp", root.join("out")).unwrap();
        assert!(missing_workspace_folder(&root, "out/x").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn enforces_allowed_roots_and_modes() {
        let base = std::env::temp_dir().join(format!("mtrxai-mounts-{}", uuid::Uuid::new_v4()));
        let inside = base.join("proj");
        let outside = std::env::temp_dir().join(format!("mtrxai-out-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let roots = vec![base.to_string_lossy().to_string()];
        let policy = MountPolicy { allowed_roots: &roots, remote: true, workspace: None };

        let ok = validate_mounts(
            &[MountRequest::Spec(format!("{}:/workspace:ro", inside.display()))],
            &policy,
        )
        .unwrap();
        assert_eq!(ok[0].mode, MountMode::Ro);
        assert!(ok[0].docker_mount_arg().ends_with(",readonly"));

        assert!(validate_mounts(
            &[MountRequest::Spec(format!("{}:/workspace", outside.display()))],
            &policy
        )
        .is_err());

        // Remote without roots is refused.
        let none: Vec<String> = vec![];
        assert!(validate_mounts(
            &[MountRequest::Spec(format!("{}:/workspace", inside.display()))],
            &MountPolicy { allowed_roots: &none, remote: true, workspace: None }
        )
        .is_err());

        // Duplicate targets refused.
        assert!(validate_mounts(
            &[
                MountRequest::Spec(format!("{}:/w", inside.display())),
                MountRequest::Spec(format!("{}:/w:ro", inside.display())),
            ],
            &MountPolicy { allowed_roots: &roots, remote: false, workspace: None }
        )
        .is_err());

        // Object form + default container path.
        let obj = validate_mounts(
            &[MountRequest::Object {
                host: inside.to_string_lossy().to_string(),
                container: None,
                mode: None,
                readonly: Some(true),
            }],
            &MountPolicy { allowed_roots: &roots, remote: false, workspace: None },
        )
        .unwrap();
        assert_eq!(obj[0].container, "/workspace");
        assert_eq!(obj[0].mode, MountMode::Ro);

        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn workspace_holds_every_folder() {
        let base = std::env::temp_dir().join(format!("mtrxai-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("root")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        let root = std::fs::canonicalize(base.join("root")).unwrap();
        // Desktop roots do not widen it.
        let roots = vec![base.to_string_lossy().to_string()];
        let p = MountPolicy { allowed_roots: &roots, remote: false, workspace: Some(&root) };
        let mount = |h: String| validate_mounts(&[MountRequest::Spec(h)], &p);

        let m = mount("my-app".into()).unwrap();
        assert_eq!(m[0].host, crate::agent_harness::runtime::plain_path(&root.join("my-app").to_string_lossy()));
        assert!(root.join("my-app").is_dir());
        assert!(mount(root.join("a/b").to_string_lossy().to_string()).is_ok());
        assert!(mount(root.to_string_lossy().to_string()).is_ok());
        for bad in ["../other", "a/../../other", ".tmp", "/etc"] {
            assert!(mount(bad.into()).is_err(), "{bad}");
        }
        assert!(mount(base.join("other").to_string_lossy().to_string()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("other"), root.join("link")).unwrap();
            assert!(mount("link".into()).is_err());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn protected_paths_are_refused() {
        let none: Vec<String> = vec![];
        let p = MountPolicy { allowed_roots: &none, remote: false, workspace: None };
        assert!(validate_mounts(&[MountRequest::Spec("/etc:/workspace".into())], &p).is_err());
    }
}
