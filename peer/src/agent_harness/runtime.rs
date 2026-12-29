//! Where agent tools run: container engine detection (Docker, Podman, nerdctl) and the host
//! POSIX shell used when a session runs directly on this computer.
//!
//! Detection looks on `PATH` and in the standard install folders (Docker Desktop, Podman Desktop,
//! Rancher Desktop, Homebrew, Git for Windows), so a peer started from a desktop shortcut or
//! before the engine was installed still finds it. Child processes get the CLI's own folder (and
//! the engine's helper folders) prepended to `PATH`: on Windows the Docker Desktop `docker.exe`
//! shim re-executes `com.docker.cli.exe` from `PATH` and fails without it.

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

/// Container engine preference in the harness config.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// Docker, then Podman, then nerdctl: the first one that answers wins.
    #[default]
    Auto,
    Docker,
    Podman,
    Nerdctl,
}

/// Where a session's tools execute.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    /// One isolated container per session (default).
    #[default]
    Container,
    /// Directly on this computer, as the peer's user, without isolation.
    Host,
}

/// Whether container engines can exist on this device. Android and iOS apps cannot run one: there
/// is no daemon to talk to, and the kernel features and the system VM (AVF) are closed to
/// installed apps. `MTRXAI_AGENT_CONTAINERS=off` gives any other peer the same behaviour.
///
/// Without containers every session runs on the device itself, confined to the agents' own folder
/// (`config::workspaces_dir`).
pub fn containers_supported() -> bool {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return false;
    }
    !std::env::var("MTRXAI_AGENT_CONTAINERS")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
        .unwrap_or(false)
}

/// CLI dialect of a detected engine.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
    Docker,
    Podman,
    Nerdctl,
}

impl Flavor {
    pub fn name(self) -> &'static str {
        match self {
            Flavor::Docker => "docker",
            Flavor::Podman => "podman",
            Flavor::Nerdctl => "nerdctl",
        }
    }

    fn from_program(p: &Path) -> Flavor {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if stem.contains("podman") {
            Flavor::Podman
        } else if stem.contains("nerdctl") {
            Flavor::Nerdctl
        } else {
            Flavor::Docker
        }
    }
}

/// A container CLI ready to spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerCli {
    pub program: PathBuf,
    pub flavor: Flavor,
    /// Folders prepended to the child's `PATH`.
    pub extra_path: Vec<PathBuf>,
}

impl ContainerCli {
    pub fn new(program: PathBuf, flavor: Flavor) -> Self {
        ContainerCli {
            extra_path: path_for(&program),
            program,
            flavor,
        }
    }

    pub fn command(&self) -> Command {
        let mut cmd = no_window(Command::new(&self.program));
        if let Some(p) = joined_path(&self.extra_path) {
            cmd.env("PATH", p);
        }
        cmd
    }
}

/// Keep console windows from flashing up when a GUI peer spawns console programs on Windows.
fn no_window(mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// POSIX shell on the host (`/bin/sh`, or Git for Windows' `sh.exe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostShell {
    pub sh: PathBuf,
    pub extra_path: Vec<PathBuf>,
}

impl HostShell {
    /// The shell with `args`, confined to `policy` when there is one.
    pub fn command(&self, args: &[&str], policy: Option<&agent_sandbox::Policy>) -> std::io::Result<Command> {
        let mut cmd = match policy {
            #[cfg(windows)]
            Some(p) if self.sh == confined_shell().sh => {
                no_window(agent_sandbox::command(p, &self.sh, &agent_sandbox::busybox_args(&self.sh, args), &self.extra_path)?.into())
            }
            Some(p) => no_window(agent_sandbox::command(p, &self.sh, args, &self.extra_path)?.into()),
            None => {
                let mut cmd = no_window(Command::new(&self.sh));
                if let Some(p) = joined_path(&self.extra_path) {
                    cmd.env("PATH", p);
                }
                cmd.args(args);
                cmd
            }
        };
        // Git for Windows' login profile would otherwise `cd $HOME`.
        cmd.env("CHERE_INVOKING", "1");
        cmd.env("MTRXAI_AGENT", "1");
        Ok(cmd)
    }
}

/// Whether sessions that run directly on this device can be confined, or why not. Phones have
/// their own rules (see [`containers_supported`]).
pub fn protection() -> Result<agent_sandbox::Support, String> {
    agent_sandbox::support()
}

fn joined_path(extra: &[PathBuf]) -> Option<OsString> {
    if extra.is_empty() {
        return None;
    }
    let mut parts: Vec<PathBuf> = extra.to_vec();
    if let Some(cur) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&cur) {
            if !p.as_os_str().is_empty() && !parts.contains(&p) {
                parts.push(p);
            }
        }
    }
    Some(join_path_list(&parts))
}

/// Join folders into a `PATH` value. Unlike `std::env::join_paths` this never fails: on Windows
/// a user PATH entry with quotes (common) made the whole join fail, so the child silently kept
/// the peer's original PATH.
fn join_path_list(parts: &[PathBuf]) -> OsString {
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut out = OsString::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        let s = p.to_string_lossy();
        if cfg!(windows) {
            out.push(s.trim_matches('"'));
        } else {
            out.push(p.as_os_str());
        }
    }
    out
}

/// Detection result shown in the UI.
#[derive(Debug, Clone)]
pub struct Detected {
    pub cli: ContainerCli,
    pub version: String,
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

fn env_path(var: &str, rest: &[&str]) -> Option<PathBuf> {
    let base = std::env::var_os(var).filter(|v| !v.is_empty())?;
    let mut p = PathBuf::from(base);
    for r in rest {
        p.push(r);
    }
    Some(p)
}

/// Standard install folders of container engines, in preference order.
fn known_engine_dirs() -> Vec<PathBuf> {
    let mut v: Vec<Option<PathBuf>> = Vec::new();
    if cfg!(windows) {
        v.push(env_path(
            "ProgramFiles",
            &["Docker", "Docker", "resources", "bin"],
        ));
        v.push(env_path("ProgramFiles", &["Docker", "Docker", "resources"]));
        v.push(env_path("ProgramData", &["DockerDesktop", "version-bin"]));
        v.push(env_path(
            "LOCALAPPDATA",
            &["Programs", "Docker", "Docker", "resources", "bin"],
        ));
        v.push(env_path(
            "LOCALAPPDATA",
            &["Programs", "DockerDesktop", "resources", "bin"],
        ));
        v.push(env_path("ProgramFiles", &["RedHat", "Podman"]));
        v.push(env_path("LOCALAPPDATA", &["Programs", "RedHat", "Podman"]));
        v.push(env_path("LOCALAPPDATA", &["Programs", "Podman"]));
        v.push(env_path(
            "LOCALAPPDATA",
            &[
                "Programs",
                "Rancher Desktop",
                "resources",
                "resources",
                "win32",
                "bin",
            ],
        ));
        v.push(env_path(
            "ProgramFiles",
            &["Rancher Desktop", "resources", "resources", "win32", "bin"],
        ));
    } else {
        v.push(Some(PathBuf::from("/usr/local/bin")));
        v.push(Some(PathBuf::from("/usr/bin")));
        v.push(Some(PathBuf::from("/opt/homebrew/bin")));
        v.push(Some(PathBuf::from(
            "/Applications/Docker.app/Contents/Resources/bin",
        )));
        v.push(env_path("HOME", &[".docker", "bin"]));
        v.push(Some(PathBuf::from("/opt/podman/bin")));
        v.push(env_path("HOME", &[".rd", "bin"]));
        v.push(Some(PathBuf::from("/snap/bin")));
        v.push(env_path("HOME", &[".local", "bin"]));
    }
    v.into_iter().flatten().collect()
}

fn executable_names(name: &str) -> Vec<String> {
    // `com.docker.cli` has an "extension" as far as `Path` is concerned, so look at the suffix.
    let lower = name.to_ascii_lowercase();
    let has_ext = [".exe", ".cmd", ".bat", ".com"].iter().any(|e| lower.ends_with(e));
    if cfg!(windows) && !has_ext {
        vec![
            format!("{name}.exe"),
            format!("{name}.cmd"),
            format!("{name}.bat"),
            name.to_string(),
        ]
    } else {
        vec![name.to_string()]
    }
}

/// A text value from the Windows registry, with `%VARIABLES%` expanded.
#[cfg(windows)]
fn registry_text(root: windows_sys::Win32::System::Registry::HKEY, key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(key), wide(value));
    // Longer than any environment variable can be.
    let mut buf = vec![0u16; 32 * 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: the strings end with a zero, and `bytes` is the size of `buf`.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..bytes as usize / 2]);
    Some(text.trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty())
}

/// The folders a new terminal has on its `PATH`. This process may have older ones: a program
/// installed after the peer (or its shortcut's parent) started is only here.
#[cfg(windows)]
fn current_path_dirs() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [
        (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        (HKEY_CURRENT_USER, "Environment"),
    ]
    .into_iter()
    .filter_map(|(root, key)| registry_text(root, key, "Path"))
    .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
    .filter(|p| p.is_absolute())
    .collect()
}

#[cfg(not(windows))]
fn current_path_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Where Docker Desktop says it is installed, whichever folder was chosen.
#[cfg(windows)]
fn docker_desktop_location() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Docker Desktop";
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| registry_text(root, KEY, "InstallLocation"))
        .map(|p| PathBuf::from(p.trim_matches('"')))
        .filter(|p| p.is_absolute())
        .collect()
}

#[cfg(not(windows))]
fn docker_desktop_location() -> Vec<PathBuf> {
    Vec::new()
}

/// Every existing file named `name` on `PATH` and then in `extra_dirs` (deduplicated).
pub fn find_program(name: &str, extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(extra_dirs.iter().cloned());
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        if d.as_os_str().is_empty() {
            continue;
        }
        for n in executable_names(name) {
            let p = d.join(&n);
            if p.is_file() {
                let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                if !out
                    .iter()
                    .any(|o| std::fs::canonicalize(o).unwrap_or_else(|_| o.clone()) == key)
                {
                    out.push(p);
                }
                break;
            }
        }
    }
    out
}

/// Folders prepended to `PATH` when running `program`.
fn path_for(program: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(parent) = program.parent().filter(|p| !p.as_os_str().is_empty()) {
        v.push(parent.to_path_buf());
    }
    // Desktop installs keep helper binaries (credential helpers, the real CLI behind a shim)
    // in their own folders; on Linux the system PATH is left as is.
    if cfg!(any(windows, target_os = "macos")) {
        for d in known_engine_dirs() {
            if d.is_dir() && !v.contains(&d) {
                v.push(d);
            }
        }
    }
    if cfg!(windows) {
        for cli in docker_desktop_cli() {
            if let Some(d) = cli.parent().map(Path::to_path_buf) {
                if !v.contains(&d) {
                    v.push(d);
                }
            }
        }
    }
    v
}

/// Docker Desktop install roots on Windows (searched a few levels deep for its CLI).
fn docker_desktop_roots() -> Vec<PathBuf> {
    [
        env_path("ProgramFiles", &["Docker"]),
        env_path("ProgramW6432", &["Docker"]),
        env_path("LOCALAPPDATA", &["Programs", "Docker"]),
        env_path("LOCALAPPDATA", &["Programs", "DockerDesktop"]),
        env_path("ProgramData", &["DockerDesktop"]),
    ]
    .into_iter()
    .flatten()
    .chain(docker_desktop_location())
    .filter(|p| p.is_dir())
    .collect()
}

/// Files named `name` (case-insensitive) under `root`, at most `depth` folders down.
fn find_in_tree(root: &Path, name: &str, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut queue = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((dir, d)) = queue.pop() {
        visited += 1;
        if visited > 5_000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            // Follows links: installers make some of these files and folders links.
            let Ok(ft) = std::fs::metadata(&p) else { continue };
            if ft.is_dir() && d < depth {
                queue.push((p, d + 1));
            } else if ft.is_file()
                && p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case(name)) == Some(true)
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// The real Docker CLI of old Docker Desktops, whose `docker.exe` is a wrapper that runs it.
/// Since 4.32 there is no wrapper: `docker.exe` is the real CLI, and this file no longer exists.
fn docker_desktop_cli() -> Vec<PathBuf> {
    let mut found = find_program("com.docker.cli.exe", &known_engine_dirs());
    for root in docker_desktop_roots() {
        for p in find_in_tree(&root, "com.docker.cli.exe", 4) {
            if !found.contains(&p) {
                found.push(p);
            }
        }
    }
    found
}

fn candidates_for(flavor: Flavor) -> Vec<(PathBuf, Flavor)> {
    let mut dirs = known_engine_dirs();
    dirs.extend(current_path_dirs());
    let mut out: Vec<PathBuf> = Vec::new();
    let desktop = flavor == Flavor::Docker && cfg!(windows);
    if desktop {
        // The wrapper of an old Docker Desktop fails when `com.docker.cli.exe` is not on its PATH;
        // the real CLI does everything the harness needs.
        out.extend(docker_desktop_cli());
    }
    out.extend(find_program(flavor.name(), &dirs));
    if desktop {
        // An update can leave the old wrapper behind, without its real CLI, while the new
        // `docker.exe` is in another folder: try every one there is.
        for root in docker_desktop_roots() {
            for p in find_in_tree(&root, "docker.exe", 4) {
                let same = |o: &PathBuf| match (std::fs::canonicalize(o), std::fs::canonicalize(&p)) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => *o == p,
                };
                if !out.iter().any(same) {
                    out.push(p);
                }
            }
        }
    }
    out.into_iter().map(|p| (p, flavor)).collect()
}

/// Whether `docker_bin` from the config names a specific CLI (anything but the plain default).
pub fn explicit_cli(docker_bin: &str) -> Option<&str> {
    let b = docker_bin.trim();
    if b.is_empty() || b.eq_ignore_ascii_case("docker") || b.eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(b)
    }
}

/// Ordered list of CLIs to probe.
pub fn candidates(engine: Engine, docker_bin: &str) -> Vec<(PathBuf, Flavor)> {
    if let Some(bin) = explicit_cli(docker_bin) {
        let p = PathBuf::from(bin);
        let found = if p.components().count() > 1 || p.is_absolute() {
            vec![p]
        } else {
            let f = find_program(bin, &known_engine_dirs());
            if f.is_empty() {
                vec![p]
            } else {
                f
            }
        };
        return found
            .into_iter()
            .map(|p| {
                let flavor = match engine {
                    Engine::Podman => Flavor::Podman,
                    Engine::Nerdctl => Flavor::Nerdctl,
                    Engine::Docker => Flavor::Docker,
                    Engine::Auto => Flavor::from_program(&p),
                };
                (p, flavor)
            })
            .collect();
    }
    let order: &[Flavor] = match engine {
        Engine::Auto => &[Flavor::Docker, Flavor::Podman, Flavor::Nerdctl],
        Engine::Docker => &[Flavor::Docker],
        Engine::Podman => &[Flavor::Podman],
        Engine::Nerdctl => &[Flavor::Nerdctl],
    };
    order.iter().flat_map(|f| candidates_for(*f)).collect()
}

async fn probe(cli: &ContainerCli) -> Result<String, String> {
    let mut cmd = cli.command();
    match cli.flavor {
        // `podman version` has no Server section without a remote service; `info` checks the
        // engine (and the Podman machine on Windows/macOS) is up.
        Flavor::Podman => cmd.args(["info", "--format", "{{.Version.Version}}"]),
        Flavor::Docker | Flavor::Nerdctl => {
            cmd.args(["version", "--format", "{{.Server.Version}}"])
        }
    };
    let out = super::sandbox::run_command(cmd, None, PROBE_TIMEOUT).await?;
    let version = out.stdout.trim().to_string();
    if out.success() && !version.is_empty() && version != "<no value>" {
        return Ok(version);
    }
    if out.timed_out {
        return Err("timed out waiting for the engine".into());
    }
    let msg = out
        .stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("exit {:?}", out.code));
    Err(msg)
}

fn not_running_hint(flavor: Flavor, err: &str) -> &'static str {
    let e = err.to_ascii_lowercase();
    let down = e.contains("pipe")
        || e.contains("cannot connect")
        || e.contains("is the docker daemon running")
        || e.contains("connection refused")
        || e.contains("no such file") && e.contains("sock");
    if e.contains("com.docker.cli") {
        return " (this Docker Desktop installation is broken: its docker.exe is from an old version and a part \
of it is missing, so `docker version` fails in a terminal too. Repair or reinstall Docker Desktop. To use another \
runtime, choose it in Settings, General, Container runtime)";
    }
    match (flavor, down) {
        (Flavor::Docker, true) => " (is Docker Desktop / the Docker daemon running?)",
        (Flavor::Podman, true) => " (is the Podman machine started? try `podman machine start`)",
        (Flavor::Nerdctl, true) => " (is containerd running?)",
        _ => "",
    }
}

/// Find a working container engine.
pub async fn detect(engine: Engine, docker_bin: &str) -> Result<Detected, String> {
    if !containers_supported() {
        return Err("containers are not available on this device; agents run directly on it, in their own folder".into());
    }
    let list = candidates(engine, docker_bin);
    if list.is_empty() {
        let what = match engine {
            Engine::Auto => "docker, podman or nerdctl",
            Engine::Docker => "docker",
            Engine::Podman => "podman",
            Engine::Nerdctl => "nerdctl",
        };
        return Err(format!(
            "no container engine found (looked for {what} on PATH and in the standard install folders); \
install Docker Desktop or Podman, set the path of another one in Settings, General, Container runtime, or run sessions directly on this computer"
        ));
    }
    let mut errors = Vec::new();
    for (program, flavor) in list {
        let cli = ContainerCli::new(program, flavor);
        match probe(&cli).await {
            Ok(version) => return Ok(Detected { cli, version }),
            Err(e) => {
                let hint = not_running_hint(flavor, &e);
                errors.push(format!(
                    "{} ({}): {e}{hint}",
                    flavor.name(),
                    cli.program.display()
                ));
            }
        }
    }
    Err(errors.join("; "))
}

/// A container runtime on this computer, as offered in the UI.
#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    /// `docker`, `podman`, `nerdctl`, or `custom` for the CLI set by the user.
    pub id: &'static str,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    /// Why it cannot be used now (for example, its service is not running).
    pub error: Option<String>,
    #[serde(skip)]
    pub cli: Option<ContainerCli>,
}

/// Every installed container runtime, running or not, and the user's custom CLI when one is set.
pub async fn installed(engine: Engine, docker_bin: &str) -> Vec<RuntimeInfo> {
    if !containers_supported() {
        return Vec::new();
    }
    let mut wanted = Vec::new();
    if let Some(bin) = explicit_cli(docker_bin) {
        wanted.push(("custom", engine, bin));
    }
    for (engine, flavor) in [
        (Engine::Docker, Flavor::Docker),
        (Engine::Podman, Flavor::Podman),
        (Engine::Nerdctl, Flavor::Nerdctl),
    ] {
        wanted.push((flavor.name(), engine, ""));
    }
    let probes = wanted.into_iter().map(|(id, engine, bin)| async move {
        let path = candidates(engine, bin).into_iter().next()?.0;
        Some(match detect(engine, bin).await {
            Ok(d) => RuntimeInfo {
                id,
                path: Some(d.cli.program.clone()),
                version: Some(d.version),
                error: None,
                cli: Some(d.cli),
            },
            Err(e) => RuntimeInfo { id, path: Some(path), version: None, error: Some(e), cli: None },
        })
    });
    futures_util::future::join_all(probes).await.into_iter().flatten().collect()
}

/// Which of `list` is the default: the one chosen in the settings, or, when that is automatic,
/// the first that works.
pub fn default_id(engine: Engine, docker_bin: &str, list: &[RuntimeInfo]) -> Option<&'static str> {
    if explicit_cli(docker_bin).is_some() {
        return Some("custom");
    }
    match engine {
        Engine::Auto => list.iter().find(|r| r.cli.is_some()).map(|r| r.id),
        Engine::Docker => Some("docker"),
        Engine::Podman => Some("podman"),
        Engine::Nerdctl => Some("nerdctl"),
    }
}

/// Git for Windows install roots (holding `usr\bin\sh.exe`).
#[cfg(windows)]
fn git_roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = [
        env_path("ProgramFiles", &["Git"]),
        env_path("ProgramW6432", &["Git"]),
        env_path("ProgramFiles(x86)", &["Git"]),
        env_path("LOCALAPPDATA", &["Programs", "Git"]),
        env_path("USERPROFILE", &["scoop", "apps", "git", "current"]),
    ]
    .into_iter()
    .flatten()
    .collect();
    // git.exe on PATH lives in <root>\cmd or <root>\bin.
    for g in find_program("git", &[]) {
        if let Some(root) = g.parent().and_then(|p| p.parent()) {
            v.push(root.to_path_buf());
        }
    }
    v
}

/// Locate a POSIX shell for host execution. `override_path` wins when set.
pub fn find_host_shell(override_path: Option<&str>) -> Result<HostShell, String> {
    if let Some(p) = override_path.map(str::trim).filter(|p| !p.is_empty()) {
        let sh = PathBuf::from(p);
        if !sh.is_file() {
            return Err(format!("host shell '{p}' does not exist"));
        }
        let mut extra = Vec::new();
        if let Some(parent) = sh.parent() {
            extra.push(parent.to_path_buf());
            // Git for Windows: bin\sh.exe → also put usr\bin (awk, find, grep…) first.
            if let Some(root) = parent.parent() {
                let usr = root.join("usr").join("bin");
                if usr.is_dir() && usr != parent {
                    extra.insert(0, usr);
                }
            }
        }
        return Ok(HostShell {
            sh,
            extra_path: extra,
        });
    }
    #[cfg(windows)]
    {
        for root in git_roots() {
            let usr = root.join("usr").join("bin");
            let sh = usr.join("sh.exe");
            if sh.is_file() {
                // GNU tools must shadow System32's find.exe / sort.exe.
                return Ok(HostShell {
                    sh,
                    extra_path: vec![usr, root.join("bin"), root.join("mingw64").join("bin")],
                });
            }
        }
        Err(
            "running agents directly on Windows needs a POSIX shell: install Git for Windows \
(https://git-scm.com/download/win) or set the path to sh.exe in Agent settings"
                .into(),
        )
    }
    #[cfg(not(windows))]
    {
        for p in ["/bin/sh", "/usr/bin/sh", "/system/bin/sh"] {
            if Path::new(p).is_file() {
                return Ok(HostShell {
                    sh: PathBuf::from(p),
                    extra_path: Vec::new(),
                });
            }
        }
        find_program("sh", &[])
            .into_iter()
            .next()
            .map(|sh| HostShell {
                sh,
                extra_path: Vec::new(),
            })
            .ok_or_else(|| "no POSIX shell (sh) found on this computer".into())
    }
}

/// Shell for confined commands on Windows, where Git's own `sh.exe` (like every MSYS2 program)
/// cannot start: busybox-w32, downloaded on first use. Not the busybox of Git for Windows: it closes
/// the handles of its children twice, and Windows ends confined programs that do that.
const CONFINED_SHELL_VERSION: &str = "busybox-w32-6354";

fn confined_shell() -> HostShell {
    let dir = super::config::data_dir().join("agent_shell").join(CONFINED_SHELL_VERSION);
    HostShell { sh: dir.join("sh.exe"), extra_path: vec![dir] }
}

/// Also right for Windows on ARM, which runs it by emulation.
fn confined_shell_download() -> super::vision::catalog::Download {
    use super::vision::catalog::{ArchiveKind, Download, Member};
    Download {
        url: "https://community.chocolatey.org/api/v2/package/busybox/6354.0.0",
        sha256: "726190fc9a919ca17c113c89234056c60249cc114073043d05e4e349bb463293",
        bytes: 1_000_000,
        kind: ArchiveKind::Zip,
        members: &[Member { path: "tools/busybox64.exe", dest: "sh.exe" }],
    }
}

/// Whether commands need [`confined_shell`]: a shell chosen by the user wins.
fn uses_confined_shell(override_path: Option<&str>, confined: bool) -> bool {
    cfg!(windows) && confined && override_path.map_or(true, |p| p.trim().is_empty())
}

/// Fails when no shell can be had for host sessions. Downloads nothing.
pub fn check_host_shell(override_path: Option<&str>, confined: bool) -> Result<(), String> {
    if uses_confined_shell(override_path, confined) {
        return Ok(());
    }
    find_host_shell(override_path).map(|_| ())
}

/// The shell for a host session, downloaded first when it has to be.
pub async fn ready_host_shell(override_path: Option<&str>, confined: bool) -> Result<HostShell, String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    if !uses_confined_shell(override_path, confined) {
        return find_host_shell(override_path);
    }
    let shell = confined_shell();
    let _guard = ONE_AT_A_TIME.lock().await;
    if !shell.sh.is_file() {
        let dir = &shell.extra_path[0];
        super::vision::fetch::fetch_archive(&confined_shell_download(), dir, "the agents' shell")
            .await
            .map_err(|e| format!("the shell for agents could not be downloaded (needed once): {e}"))?;
    }
    Ok(shell)
}

/// Git for confined commands on a Windows computer without it.
#[cfg(any(windows, test))]
const OWN_GIT_VERSION: &str = "2.56.0.windows.4";

#[cfg(any(windows, test))]
fn own_git() -> PathBuf {
    super::config::data_dir().join("agent_shell").join(format!("git-{OWN_GIT_VERSION}"))
}

/// Folder with `git.exe`, downloaded first when it has to be.
#[cfg(windows)]
pub async fn ready_git() -> Result<PathBuf, String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let (arch, sha256, bin) = if cfg!(target_arch = "aarch64") {
        ("arm64", "90f882fd91398dc2bd00f91af32401425815dd2f049a95fee68c9e783c311c7a", "clangarm64")
    } else {
        ("64-bit", "c4f27d9356ef471dd9fea1f89e5c176cfff7c85b29912a00f3cc7fb59197a39f", "mingw64")
    };
    let root = own_git();
    let dir = root.join(bin).join("bin");
    let _guard = ONE_AT_A_TIME.lock().await;
    if !dir.join("git.exe").is_file() {
        let url = format!(
            "https://github.com/git-for-windows/git/releases/download/v{OWN_GIT_VERSION}/MinGit-2.56.0.4-busybox-{arch}.zip"
        );
        super::vision::fetch::fetch_all(&url, sha256, &root, "Git for the agents")
            .await
            .map_err(|e| format!("Git could not be downloaded (needed once): {e}"))?;
    }
    Ok(dir)
}

#[cfg(not(windows))]
pub async fn ready_git() -> Result<PathBuf, String> {
    Err("Git is not installed".into())
}

/// Where Git for Windows keeps `ssh`, after Windows' own.
pub fn git_program_dirs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let system = env_path("SystemRoot", &["System32", "OpenSSH"]);
        let git = git_roots().into_iter().chain([own_git()]).map(|r| r.join("usr").join("bin"));
        system.into_iter().chain(git).collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Strip Windows' verbatim prefix (`\\?\C:\…` → `C:\…`) that `canonicalize` adds; Docker,
/// Git's shell and most tools do not understand it.
pub fn plain_path(p: &str) -> String {
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = p.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_runtime_is_the_chosen_one_or_the_first_that_works() {
        let info = |id, works: bool| RuntimeInfo {
            id,
            path: None,
            version: None,
            error: None,
            cli: works.then(|| ContainerCli::new(PathBuf::from(id), Flavor::Docker)),
        };
        let list = [info("docker", false), info("podman", true), info("nerdctl", true)];
        assert_eq!(default_id(Engine::Auto, "docker", &list), Some("podman"));
        assert_eq!(default_id(Engine::Nerdctl, "docker", &list), Some("nerdctl"));
        // A chosen runtime that is not running stays the default: the user is told to start it.
        assert_eq!(default_id(Engine::Docker, "docker", &list), Some("docker"));
        assert_eq!(default_id(Engine::Auto, "/opt/x/podman", &list), Some("custom"));
        assert_eq!(default_id(Engine::Auto, "", &list[..1]), None);
    }

    #[test]
    fn every_docker_in_a_docker_desktop_folder_is_found() {
        let root = std::env::temp_dir().join(format!("mtrxai-dd-{}", uuid::Uuid::new_v4()));
        let bin = root.join("resources").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("docker.exe"), "").unwrap();
        std::fs::write(bin.join("dockerd.exe"), "").unwrap();
        #[allow(unused_mut)]
        let mut wanted = vec![bin.join("docker.exe")];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(bin.join("docker.exe"), root.join("docker.exe")).unwrap();
            wanted.insert(0, root.join("docker.exe"));
        }
        assert_eq!(find_in_tree(&root, "docker.exe", 4), wanted);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Docker Desktop installed in a folder that is not on this process's PATH nor a standard one.
    /// Writes to the registry, so only on CI machines.
    #[cfg(windows)]
    #[test]
    fn docker_desktop_is_found_where_windows_says_it_is_installed() {
        assert!(
            current_path_dirs().iter().any(|d| d.join("cmd.exe").is_file()),
            "PATH is read with its variables expanded: {:?}",
            current_path_dirs()
        );
        if std::env::var_os("CI").is_none() {
            return;
        }
        const KEY: &str = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Docker Desktop";
        let root = std::env::temp_dir().join(format!("mtrxai-dd-{}", uuid::Uuid::new_v4()));
        let docker = root.join("resources").join("bin").join("docker.exe");
        std::fs::create_dir_all(docker.parent().unwrap()).unwrap();
        std::fs::write(&docker, "").unwrap();
        let reg = |args: &[&str]| assert!(std::process::Command::new("reg").args(args).status().unwrap().success());
        reg(&["add", KEY, "/v", "InstallLocation", "/d", &root.to_string_lossy(), "/f"]);
        let found = candidates(Engine::Docker, "docker");
        reg(&["delete", KEY, "/f"]);
        let _ = std::fs::remove_dir_all(&root);
        assert!(found.iter().any(|(p, _)| *p == docker), "{found:?}");
    }

    #[test]
    fn broken_docker_desktop_is_named_as_such() {
        let hint = not_running_hint(Flavor::Docker, r#"exec: "com.docker.cli.exe": executable file not found in %PATH%"#);
        assert!(hint.contains("Repair or reinstall Docker Desktop") && hint.contains("Settings, General, Container runtime"));
    }

    #[test]
    fn explicit_cli_ignores_defaults() {
        assert_eq!(explicit_cli("docker"), None);
        assert_eq!(explicit_cli(" "), None);
        assert_eq!(explicit_cli("auto"), None);
        assert_eq!(explicit_cli("podman"), Some("podman"));
        assert_eq!(
            explicit_cli("/usr/local/bin/docker"),
            Some("/usr/local/bin/docker")
        );
    }

    #[test]
    fn flavor_from_program_name() {
        assert_eq!(
            Flavor::from_program(Path::new("/usr/bin/podman")),
            Flavor::Podman
        );
        assert_eq!(
            Flavor::from_program(Path::new("C:\\x\\podman.exe")),
            Flavor::Podman
        );
        assert_eq!(Flavor::from_program(Path::new("nerdctl")), Flavor::Nerdctl);
        assert_eq!(
            Flavor::from_program(Path::new("com.docker.cli.exe")),
            Flavor::Docker
        );
    }

    #[test]
    fn explicit_path_is_used_as_is() {
        let c = candidates(Engine::Auto, "/opt/custom/podman-remote");
        assert_eq!(
            c,
            vec![(PathBuf::from("/opt/custom/podman-remote"), Flavor::Podman)]
        );
        let c = candidates(Engine::Docker, "/opt/custom/podman-remote");
        assert_eq!(c[0].1, Flavor::Docker);
    }

    #[test]
    fn finds_programs_in_extra_dirs() {
        let dir = std::env::temp_dir().join(format!("mtrxai-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = if cfg!(windows) {
            "fakeengine.exe"
        } else {
            "fakeengine"
        };
        std::fs::write(dir.join(name), b"").unwrap();
        let found = find_program("fakeengine", &[dir.clone()]);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with(&dir));
        assert!(find_program("definitely-not-a-real-binary-xyz", &[dir.clone()]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn executable_names_handle_dotted_names() {
        let n = executable_names("com.docker.cli");
        if cfg!(windows) {
            assert_eq!(n[0], "com.docker.cli.exe");
        } else {
            assert_eq!(n, vec!["com.docker.cli".to_string()]);
        }
        assert_eq!(executable_names("com.docker.cli.exe"), vec!["com.docker.cli.exe".to_string()]);
    }

    #[test]
    fn path_join_never_fails() {
        let parts = vec![PathBuf::from("/a"), PathBuf::from("\"/b\"")];
        let joined = join_path_list(&parts).to_string_lossy().to_string();
        if cfg!(windows) {
            assert_eq!(joined, "/a;/b");
        } else {
            assert_eq!(joined, "/a:\"/b\"");
        }
    }

    #[test]
    fn finds_files_in_tree() {
        let root = std::env::temp_dir().join(format!("mtrxai-tree-{}", std::process::id()));
        let deep = root.join("Docker").join("resources").join("bin");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("com.docker.cli.exe"), b"").unwrap();
        assert_eq!(find_in_tree(&root, "COM.DOCKER.CLI.EXE", 4), vec![deep.join("com.docker.cli.exe")]);
        assert!(find_in_tree(&root, "com.docker.cli.exe", 1).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn strips_verbatim_prefix() {
        assert_eq!(plain_path(r"\\?\C:\Users\me\src"), r"C:\Users\me\src");
        assert_eq!(plain_path(r"\\?\UNC\srv\share"), r"\\srv\share");
        assert_eq!(plain_path("/home/me"), "/home/me");
    }

    #[test]
    fn host_shell_found_on_unix() {
        if cfg!(unix) {
            assert!(find_host_shell(None).is_ok());
            assert!(find_host_shell(Some("/no/such/sh")).is_err());
        }
    }

    #[tokio::test]
    async fn detect_reports_missing_engine() {
        let err = detect(Engine::Auto, "/no/such/dir/docker-cli")
            .await
            .unwrap_err();
        assert!(err.contains("/no/such/dir/docker-cli"), "{err}");
    }
}
