//! Sandbox lifecycle: one long-lived container per project (Docker, Podman or nerdctl),
//! tools run through `<cli> exec` with arguments passed as argv (never through a host shell).
//! Sessions in host mode skip the container and run the same POSIX scripts with the host's `sh`
//! in the session's working directory, confined by the `agent-sandbox` crate.

use super::mounts::{MountMode, MountSpec};
use super::ports::PortSpec;
use super::runtime::{ContainerCli, Flavor, HostShell};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// Temp folder inside [`SandboxSpec::workspace`].
const DEVICE_TMP: &str = ".tmp";

/// Cap per stream when collecting exec output.
pub const MAX_EXEC_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub enum Backend {
    Container(ContainerCli),
    Host(HostShell),
}

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    pub backend: Backend,
    pub runtime: Option<String>,
    pub container_name: String,
    pub session_id: String,
    pub image: String,
    /// State of an earlier container of this session, used instead of `image` while it exists.
    pub saved_image: Option<String>,
    pub network: String,
    pub mounts: Vec<MountSpec>,
    /// Published by containers; see [`super::ports`].
    pub ports: Vec<PortSpec>,
    /// Container path, or the host folder for host sessions.
    pub workdir: String,
    pub memory: String,
    pub cpus: String,
    pub pids_limit: u32,
    pub run_as_host_user: bool,
    /// Devices without containers: the agents' own folder. File tools are kept inside the
    /// session's folders and commands get their home and temp folders here.
    pub workspace: Option<PathBuf>,
    /// Host sessions: what commands may use. `None` when the protection is off or, on phones,
    /// does not exist.
    pub confine: Option<agent_sandbox::Policy>,
    /// Variables added to every command.
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct ExecOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub timed_out: bool,
}

impl ExecOutput {
    pub fn success(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }
}

pub fn container_name_for(session_id: &str) -> String {
    let short: String = session_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect();
    format!("mtrxai-agent-{short}")
}

impl SandboxSpec {
    pub fn is_host(&self) -> bool {
        matches!(self.backend, Backend::Host(_))
    }

    /// Path of a mount as the tools see it (host folder in host mode).
    pub fn visible_path(&self, m: &MountSpec) -> String {
        if self.is_host() {
            m.host.clone()
        } else {
            m.container.clone()
        }
    }

    /// Path a file tool may use. Without containers nothing else keeps the tools away from the
    /// app's own files (settings, pairing secrets), so on those devices the path must resolve,
    /// symlinks included, inside the session's folders, and read-only folders refuse writes.
    /// Elsewhere it is returned unchanged.
    pub fn resolve_tool_path(&self, path: &str, write: bool) -> Result<String, String> {
        if self.workspace.is_none() || !self.is_host() {
            return Ok(path.to_string());
        }
        let outside = || format!("'{path}' is outside this session's folders");
        let target = resolve_path(&Path::new(&self.workdir).join(path)).ok_or_else(outside)?;
        // The most specific folder decides.
        let hit = self
            .mounts
            .iter()
            .map(|m| (Path::new(&m.host), m.mode))
            .chain(std::iter::once((Path::new(&self.workdir), MountMode::Rw)))
            .filter_map(|(p, mode)| Some((resolve_path(p)?, mode)))
            .filter(|(p, _)| target.starts_with(p))
            // On a tie the read-only entry (a mount used as working directory) wins.
            .max_by_key(|(p, mode)| (p.components().count(), *mode == MountMode::Ro))
            .ok_or_else(outside)?;
        if write && hit.1 == MountMode::Ro {
            return Err(format!("'{path}' is in a read-only folder"));
        }
        Ok(target.to_string_lossy().to_string())
    }
}

/// Canonical form of a path whose last components may not exist yet.
fn resolve_path(p: &Path) -> Option<PathBuf> {
    let mut base = p.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&base) {
            return Some(rest.iter().rev().fold(c, |acc, r| acc.join(r)));
        }
        // A dangling symlink would be followed when written to.
        if std::fs::symlink_metadata(&base).is_ok() {
            return None;
        }
        match base.components().next_back()? {
            Component::Normal(n) => rest.push(n.to_os_string()),
            // `..` below a folder that does not exist.
            _ => return None,
        }
        base.pop();
    }
}

fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

async fn run_cli(cli: &ContainerCli, args: &[&str], timeout: Duration) -> Result<ExecOutput, String> {
    let mut cmd = cli.command();
    cmd.args(args);
    run_command(cmd, None, timeout).await
}

/// Output read so far, and whether some was left out.
type Collected = Arc<Mutex<(Vec<u8>, bool)>>;

async fn read_limited<R: AsyncRead + Unpin>(mut r: R, limit: usize, into: Collected) {
    let mut chunk = [0u8; 8192];
    while let Ok(n @ 1..) = r.read(&mut chunk).await {
        let mut c = into.lock().unwrap_or_else(|e| e.into_inner());
        let take = n.min(limit.saturating_sub(c.0.len()));
        c.0.extend_from_slice(&chunk[..take]);
        c.1 |= take < n;
    }
}

/// How long to wait for the rest of the output once a command has ended.
const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// How to end everything a command started, when it is stopped before it ends by itself. Killing only
/// its first process would leave the rest at work.
enum StopTree {
    /// The process started is all there is to kill.
    Child,
    /// The processes of its group; on Windows its descendants.
    Host,
    /// The processes in the container that carry this id in [`RUN_VAR`].
    Container { cli: ContainerCli, container: String, run: String },
}

/// Variable that tells the processes of one command apart from the others in the container.
const RUN_VAR: &str = "MTRXAI_RUN";

/// How long processes have to end by themselves before they are killed.
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Ends the processes of the run `$1`: first asks them, then kills those left.
const STOP_RUN: &str = r#"for s in TERM KILL; do
  for e in /proc/[0-9]*/environ; do
    p="${e#/proc/}"
    if tr '\000' '\n' 2>/dev/null < "$e" | grep -qxF "$1"; then kill -s "$s" "${p%/environ}" 2>/dev/null; fi
  done
  [ "$s" = KILL ] || sleep 2
done"#;

/// Stops the command when dropped before [`Running::ended`]: its run was cancelled, or took too long.
struct Running {
    stop: StopTree,
    pid: Option<u32>,
}

impl Running {
    fn ended(mut self) {
        self.stop = StopTree::Child;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        match std::mem::replace(&mut self.stop, StopTree::Child) {
            StopTree::Child => {}
            StopTree::Host => {
                if let Some(pid) = self.pid {
                    stop_host_tree(pid);
                }
            }
            StopTree::Container { cli, container, run } => {
                let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
                rt.spawn(async move {
                    let mark = format!("{RUN_VAR}={run}");
                    let args = ["exec", container.as_str(), "sh", "-c", STOP_RUN, "sh", mark.as_str()];
                    if let Err(e) = run_cli(&cli, &args, Duration::from_secs(30)).await {
                        eprintln!("⚠️ Agent: a stopped command may still be running in {container}: {e}");
                    }
                });
            }
        }
    }
}

/// The command leads its own process group (see [`exec`]), also when confined.
#[cfg(unix)]
fn stop_host_tree(pid: u32) {
    let Some(group) = i32::try_from(pid).ok().filter(|p| *p > 1) else { return };
    // SAFETY: plain system calls; the group is that of a child not waited for yet.
    unsafe { libc::killpg(group, libc::SIGTERM) };
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            tokio::time::sleep(STOP_GRACE).await;
            unsafe { libc::killpg(group, libc::SIGKILL) };
        });
    } else {
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
}

/// Waits for `taskkill`, which finds the descendants only while the first process still runs.
#[cfg(windows)]
fn stop_host_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

/// Spawn `cmd`, optionally feed stdin, and collect bounded output with a timeout.
pub async fn run_command(cmd: Command, stdin: Option<Vec<u8>>, timeout: Duration) -> Result<ExecOutput, String> {
    run_stoppable(cmd, stdin, timeout, StopTree::Child).await
}

async fn run_stoppable(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    stop: StopTree,
) -> Result<ExecOutput, String> {
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("failed to start {:?}: {e}", cmd.as_std().get_program()))?;
    // Declared after `child`, so that it is dropped first.
    let running = Running { stop, pid: child.id() };
    if let Some(data) = stdin {
        if let Some(mut w) = child.stdin.take() {
            tokio::spawn(async move {
                let _ = w.write_all(&data).await;
                let _ = w.shutdown().await;
            });
        }
    }
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");
    let (out, err) = (Collected::default(), Collected::default());
    let out_task = tokio::spawn(read_limited(stdout, MAX_EXEC_OUTPUT_BYTES, out.clone()));
    let err_task = tokio::spawn(read_limited(stderr, MAX_EXEC_OUTPUT_BYTES, err.clone()));

    let (code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            // What it left in the background on purpose, such as a web server, goes on.
            running.ended();
            (status.code(), false)
        }
        Ok(Err(e)) => return Err(format!("wait failed: {e}")),
        Err(_) => {
            drop(running);
            let _ = child.kill().await;
            (None, true)
        }
    };
    // A program left in the background, such as a web server, keeps the output open. It is still read
    // after this, or the program would end when it writes.
    let _ = tokio::time::timeout(OUTPUT_GRACE, async { tokio::join!(out_task, err_task) }).await;
    let take = |c: Collected| std::mem::take(&mut *c.lock().unwrap_or_else(|e| e.into_inner()));
    let ((out, out_trunc), (err, err_trunc)) = (take(out), take(err));
    Ok(ExecOutput {
        code,
        stdout: String::from_utf8_lossy(&out).to_string(),
        stderr: String::from_utf8_lossy(&err).to_string(),
        stdout_truncated: out_trunc,
        stderr_truncated: err_trunc,
        timed_out,
    })
}

#[cfg(unix)]
fn host_user() -> Option<String> {
    let uid = std::process::Command::new("id").arg("-u").output().ok()?;
    let gid = std::process::Command::new("id").arg("-g").output().ok()?;
    let uid = String::from_utf8_lossy(&uid.stdout).trim().to_string();
    let gid = String::from_utf8_lossy(&gid.stdout).trim().to_string();
    if uid.is_empty() || gid.is_empty() || uid == "0" {
        return None;
    }
    Some(format!("{uid}:{gid}"))
}

#[cfg(not(unix))]
fn host_user() -> Option<String> {
    None
}

/// Build `<cli> run` arguments for a session container.
pub fn run_args(spec: &SandboxSpec, flavor: Flavor) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "run".into(),
        "-d".into(),
        "--init".into(),
        "--name".into(),
        spec.container_name.clone(),
        "--label".into(),
        "mtrxai.agent=1".into(),
        "--label".into(),
        format!("mtrxai.agent.session={}", spec.session_id),
        "--hostname".into(),
        "mtrxai-agent".into(),
        "--network".into(),
        spec.network.clone(),
        "--memory".into(),
        spec.memory.clone(),
        "--cpus".into(),
        spec.cpus.clone(),
        "--pids-limit".into(),
        spec.pids_limit.to_string(),
        "--security-opt".into(),
        "no-new-privileges".into(),
        "--cap-drop".into(),
        "ALL".into(),
        "-e".into(),
        "MTRXAI_AGENT=1".into(),
        "-w".into(),
        spec.workdir.clone(),
    ];
    // Minimal set so package managers and chown inside the sandbox keep working.
    for cap in ["CHOWN", "DAC_OVERRIDE", "FOWNER", "FSETID", "KILL", "SETGID", "SETUID", "NET_BIND_SERVICE"] {
        args.push("--cap-add".into());
        args.push(cap.into());
    }
    if let Some(rt) = spec.runtime.as_ref().filter(|r| !r.trim().is_empty()) {
        args.push("--runtime".into());
        args.push(rt.clone());
    }
    if spec.run_as_host_user {
        if let Some(user) = host_user() {
            if flavor == Flavor::Podman {
                // Rootless Podman: map the host user to the same uid inside the container.
                args.push("--userns=keep-id".into());
            }
            args.push("--user".into());
            args.push(user);
            // Arbitrary uids have no passwd entry / home in most images.
            args.push("-e".into());
            args.push("HOME=/tmp/agent-home".into());
        }
    }
    for m in &spec.mounts {
        args.push("--mount".into());
        args.push(m.docker_mount_arg());
    }
    for p in &spec.ports {
        args.push("-p".into());
        args.push(p.publish_arg());
    }
    args.push("--entrypoint".into());
    args.push("sh".into());
    args.push(spec.image.clone());
    args.push("-c".into());
    args.push(format!(
        "mkdir -p /tmp/agent-home {wd} 2>/dev/null; exec sleep infinity",
        wd = shell_quote(&spec.workdir)
    ));
    args
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Start (or create) the session container; host sessions only need their folder.
pub async fn ensure_running(spec: &SandboxSpec) -> Result<(), String> {
    let cli = match &spec.backend {
        Backend::Host(_) => {
            if let Some(w) = &spec.workspace {
                std::fs::create_dir_all(w.join(DEVICE_TMP)).map_err(|e| format!("temp folder: {e}"))?;
            }
            if let Some(p) = &spec.confine {
                p.prepare().map_err(|e| format!("agents' home folder: {e}"))?;
            }
            return std::fs::create_dir_all(&spec.workdir)
                .map_err(|e| format!("working directory '{}' is not usable: {e}", spec.workdir));
        }
        Backend::Container(cli) => cli,
    };
    let inspect = run_cli(
        cli,
        &["inspect", "-f", "{{.State.Running}}", &spec.container_name],
        Duration::from_secs(15),
    )
    .await?;
    if inspect.success() {
        if inspect.stdout.trim() == "true" {
            return Ok(());
        }
        let start = run_cli(cli, &["start", &spec.container_name], Duration::from_secs(60)).await?;
        if start.success() {
            return Ok(());
        }
        if !spec.ports.is_empty() && is_port_conflict(&start.stderr) {
            // It works again once the port is free: keep what the agent has in it.
            return Err(format!(
                "a port of this session is used by another program or session ({}). Free it or change the session's ports",
                first_line(&start.stderr).unwrap_or_default()
            ));
        }
        // Stale container (e.g. a mount source vanished): recreate.
        let _ = remove(cli, &spec.container_name).await;
    }
    let args = match &spec.saved_image {
        Some(saved) if image_exists(cli, saved).await => {
            run_args(&SandboxSpec { image: saved.clone(), ..spec.clone() }, cli.flavor)
        }
        _ if spec.image == super::config::DEFAULT_SANDBOX_IMAGE => {
            run_args(&SandboxSpec { image: prepared_image(cli, &spec.image).await?, ..spec.clone() }, cli.flavor)
        }
        _ => run_args(spec, cli.flavor),
    };
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    // First run may pull the image.
    let out = run_cli(cli, &arg_refs, Duration::from_secs(900)).await?;
    if out.success() {
        Ok(())
    } else {
        Err(format!(
            "{} run failed: {}",
            cli.flavor.name(),
            first_line(&out.stderr).unwrap_or_else(|| format!("exit {:?}", out.code))
        ))
    }
}

fn is_port_conflict(stderr: &str) -> bool {
    let e = stderr.to_ascii_lowercase();
    ["port is already allocated", "address already in use", "ports are not available", "only one usage of each socket address"]
        .iter()
        .any(|m| e.contains(m))
}

fn is_missing_container(stderr: &str) -> bool {
    let e = stderr.to_ascii_lowercase();
    e.contains("no such container") || e.contains("no container with name or id") || e.contains("not found")
}

pub async fn remove(cli: &ContainerCli, container: &str) -> Result<(), String> {
    let out = run_cli(cli, &["rm", "-f", container], Duration::from_secs(60)).await?;
    if out.success() || is_missing_container(&out.stderr) {
        Ok(())
    } else {
        Err(first_line(&out.stderr).unwrap_or_default())
    }
}

/// What agents and MCP servers expect to find; plain Debian does not even have `curl`. Agents usually
/// run as the user, who cannot install packages in the container.
const DEFAULT_IMAGE_PACKAGES: &str = "ca-certificates curl git openssh-client build-essential pkg-config \
python3 python3-pip python3-venv nodejs npm ripgrep jq zip unzip procps less";

fn prepared_tag(base: &str) -> String {
    use sha2::{Digest, Sha256};
    let version = Sha256::digest(DEFAULT_IMAGE_PACKAGES.as_bytes());
    format!("mtrxai-agent:{}-{:02x}{:02x}{:02x}{:02x}", base.replace(':', "-"), version[0], version[1], version[2], version[3])
}

/// `base` (the default image) with [`DEFAULT_IMAGE_PACKAGES`], made once on this computer.
async fn prepared_image(cli: &ContainerCli, base: &str) -> Result<String, String> {
    static PREPARING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = PREPARING.lock().await;
    let tag = prepared_tag(base);
    if image_exists(cli, &tag).await {
        return Ok(tag);
    }
    let name = format!("mtrxai-agent-prepare-{}", uuid::Uuid::new_v4().simple());
    let script = format!(
        "export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y --no-install-recommends {DEFAULT_IMAGE_PACKAGES} \
&& rm -rf /var/lib/apt/lists/*"
    );
    let run = ["run", "--name", &name, "--label", "mtrxai.agent=1", "--entrypoint", "sh", base, "-c", &script];
    let made = match run_cli(cli, &run, Duration::from_secs(1800)).await {
        Ok(out) if out.success() => run_cli(cli, &["commit", &name, &tag], Duration::from_secs(600)).await,
        other => other,
    };
    let _ = remove(cli, &name).await;
    let out = made?;
    if out.success() {
        return Ok(tag);
    }
    let reason = if out.timed_out {
        "it took too long".to_string()
    } else {
        // apt starts the lines that matter with "E:".
        let error = out.stderr.lines().find(|l| l.starts_with("E:")).map(str::to_string);
        error.or_else(|| first_line(&out.stderr)).unwrap_or_else(|| format!("exit {:?}", out.code))
    };
    Err(format!(
        "the default sandbox image could not be prepared from {base}: {reason}. The first time needs an Internet connection; \
you can also choose another image in Settings, Agents"
    ))
}

/// Delete a folder in a running container.
pub async fn remove_folder(cli: &ContainerCli, container: &str, path: &str) {
    let _ = run_cli(cli, &["exec", container, "rm", "-rf", "--", path], Duration::from_secs(30)).await;
}

async fn image_exists(cli: &ContainerCli, image: &str) -> bool {
    run_cli(cli, &["image", "inspect", "-f", "{{.Id}}", image], Duration::from_secs(15))
        .await
        .is_ok_and(|o| o.success())
}

/// Save a container's own files (not its mounts) as an image, so a new container can continue
/// from there. `None` when the container does not exist.
pub async fn snapshot(cli: &ContainerCli, container: &str) -> Result<Option<String>, String> {
    let image = format!("{container}:saved");
    let out = run_cli(cli, &["commit", container, &image], Duration::from_secs(600)).await?;
    if out.success() {
        Ok(Some(image))
    } else if is_missing_container(&out.stderr) {
        Ok(None)
    } else {
        Err(format!("the sandbox could not be saved: {}", first_line(&out.stderr).unwrap_or_default()))
    }
}

pub async fn remove_image(cli: &ContainerCli, image: &str) {
    let _ = run_cli(cli, &["rmi", image], Duration::from_secs(60)).await;
}

pub async fn stop(cli: &ContainerCli, container: &str) -> Result<(), String> {
    let _ = run_cli(cli, &["stop", "-t", "2", container], Duration::from_secs(30)).await?;
    Ok(())
}

/// Command that runs `argv` in the session: `<cli> exec -i -w <workdir> <container> argv…`, or
/// on the host with `sh` from [`HostShell`] when `argv[0]` is `sh`.
pub fn exec_command(spec: &SandboxSpec, argv: &[&str], interactive: bool, env: &[(String, String)]) -> Result<Command, String> {
    match &spec.backend {
        Backend::Container(cli) => {
            let mut cmd = cli.command();
            cmd.arg("exec");
            if interactive {
                cmd.arg("-i");
            }
            cmd.args(["-w", &spec.workdir]);
            for (k, v) in spec.env.iter().chain(env) {
                cmd.arg("-e").arg(format!("{k}={v}"));
            }
            cmd.arg(&spec.container_name);
            cmd.args(argv);
            Ok(cmd)
        }
        Backend::Host(shell) => {
            let args: Vec<&str> = match argv.split_first() {
                Some((&"sh", rest)) => rest.to_vec(),
                None => Vec::new(),
                // Anything else goes through the shell too, so PATH lookup (and `.cmd`
                // wrappers on Windows) behave like in a terminal.
                Some(_) => ["-c", r#"exec "$@""#, "sh"].iter().chain(argv).copied().collect(),
            };
            let mut cmd = shell
                .command(&args, spec.confine.as_ref())
                .map_err(|e| format!("the command could not be confined, so it was not started: {e}"))?;
            cmd.current_dir(&spec.workdir);
            if let Some(w) = &spec.workspace {
                // Apps get neither on Android, and its shell needs a temp folder for heredocs.
                cmd.env("HOME", w).env("TMPDIR", w.join(DEVICE_TMP));
            }
            for (k, v) in spec.env.iter().chain(env) {
                cmd.env(k, v);
            }
            Ok(cmd)
        }
    }
}

/// Run `argv` in the session (container or host) and collect its output.
pub async fn exec(
    spec: &SandboxSpec,
    argv: &[&str],
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<ExecOutput, String> {
    let (env, stop) = match &spec.backend {
        Backend::Container(cli) => {
            let run = uuid::Uuid::new_v4().simple().to_string();
            let env = vec![(RUN_VAR.to_string(), run.clone())];
            (env, StopTree::Container { cli: cli.clone(), container: spec.container_name.clone(), run })
        }
        Backend::Host(_) => (Vec::new(), StopTree::Host),
    };
    #[allow(unused_mut)]
    let mut cmd = exec_command(spec, argv, stdin.is_some(), &env)?;
    // Confined commands on Linux start a session of their own, which fails for the leader of a group.
    #[cfg(unix)]
    if matches!(spec.backend, Backend::Host(_)) && !(cfg!(target_os = "linux") && spec.confine.is_some()) {
        cmd.process_group(0);
    }
    // docker exec itself gets a little extra headroom over the in-container `timeout`.
    run_stoppable(cmd, stdin, timeout + Duration::from_secs(10), stop).await
}

/// Run a POSIX `sh -c` script inside the container with positional args `$1..`.
pub async fn exec_script(
    spec: &SandboxSpec,
    script: &str,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<ExecOutput, String> {
    let mut argv: Vec<&str> = vec!["sh", "-c", script, "sh"];
    argv.extend_from_slice(args);
    exec(spec, &argv, stdin, timeout).await
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec() -> SandboxSpec {
        SandboxSpec {
            backend: Backend::Container(ContainerCli {
                program: "docker".into(),
                flavor: Flavor::Docker,
                extra_path: Vec::new(),
            }),
            runtime: Some("runsc".into()),
            container_name: container_name_for("abc-123"),
            session_id: "abc-123".into(),
            image: "debian:13".into(),
            saved_image: None,
            network: "none".into(),
            mounts: vec![
                MountSpec { host: "/src".into(), container: "/workspace".into(), mode: MountMode::Rw },
                MountSpec { host: "/data".into(), container: "/data".into(), mode: MountMode::Ro },
            ],
            ports: vec!["8080:3000".parse().unwrap(), "5353/udp".parse().unwrap()],
            workdir: "/workspace".into(),
            memory: "2g".into(),
            cpus: "1".into(),
            pids_limit: 256,
            run_as_host_user: false,
            workspace: None,
            confine: None,
            env: Vec::new(),
        }
    }

    #[test]
    fn run_args_are_hardened() {
        let args = run_args(&spec(), Flavor::Docker);
        let joined = args.join(" ");
        assert!(joined.contains("--network none"));
        assert!(joined.contains("--cap-drop ALL"));
        assert!(joined.contains("no-new-privileges"));
        assert!(joined.contains("--runtime runsc"));
        assert!(joined.contains("type=bind,source=/src,target=/workspace"));
        assert!(joined.contains("type=bind,source=/data,target=/data,readonly"));
        assert!(joined.contains("-p 127.0.0.1:8080:3000/tcp -p 127.0.0.1:5353:5353/udp"));
        assert!(!joined.contains("docker.sock"));
        assert_eq!(container_name_for("abc-123"), "mtrxai-agent-abc123");
    }

    #[test]
    fn podman_keeps_host_user_mapping() {
        let mut s = spec();
        s.run_as_host_user = true;
        let args = run_args(&s, Flavor::Podman).join(" ");
        if super::host_user().is_some() {
            assert!(args.contains("--userns=keep-id"));
        }
        assert!(!run_args(&s, Flavor::Docker).join(" ").contains("keep-id"));
    }

    #[tokio::test]
    async fn host_backend_runs_scripts_in_workdir() {
        if !cfg!(unix) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("mtrxai-host-{}", std::process::id()));
        let mut s = spec();
        s.workdir = dir.to_string_lossy().to_string();
        s.backend = Backend::Host(crate::agent_harness::runtime::find_host_shell(None).unwrap());
        ensure_running(&s).await.unwrap();
        let out = exec_script(&s, r#"printf '%s' "$1" > f.txt && pwd && cat f.txt"#, &["hi"], None, Duration::from_secs(10))
            .await
            .unwrap();
        assert!(out.success(), "{out:?}");
        assert!(out.stdout.contains("hi"));
        assert!(dir.join("f.txt").is_file());
        let out = exec(&s, &["echo", "argv"], None, Duration::from_secs(10)).await.unwrap();
        assert_eq!(out.stdout.trim(), "argv");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn device_tool_paths_stay_in_session_folders() {
        let base = std::env::temp_dir().join(format!("mtrxai-paths-{}", uuid::Uuid::new_v4()));
        let root = base.join("ws");
        for d in ["ws/app/src", "ws/docs", "ws/other"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("agent_harness.json"), "secret").unwrap();
        std::os::unix::fs::symlink(&base, root.join("app/up")).unwrap();
        std::os::unix::fs::symlink(base.join("missing"), root.join("app/dangling")).unwrap();
        let s = |p: &str| root.join(p).to_string_lossy().to_string();
        let mut sp = spec();
        sp.backend = Backend::Host(HostShell { sh: "/bin/sh".into(), extra_path: Vec::new() });
        sp.workdir = s("app");
        sp.mounts = vec![
            MountSpec { host: s("app"), container: "/workspace".into(), mode: MountMode::Rw },
            MountSpec { host: s("docs"), container: "/workspace1".into(), mode: MountMode::Ro },
        ];
        // Desktop host sessions are not restricted.
        assert_eq!(sp.resolve_tool_path("/etc/hosts", true).unwrap(), "/etc/hosts");

        sp.workspace = Some(root.clone());
        let canon = std::fs::canonicalize(&root).unwrap();
        assert_eq!(sp.resolve_tool_path(".", false).unwrap(), canon.join("app").to_string_lossy());
        assert_eq!(sp.resolve_tool_path("new/f.txt", true).unwrap(), canon.join("app/new/f.txt").to_string_lossy());
        assert!(sp.resolve_tool_path(&s("docs/a.md"), false).is_ok());
        assert!(sp.resolve_tool_path(&s("docs/a.md"), true).unwrap_err().contains("read-only"));
        for bad in ["../../agent_harness.json", "up/agent_harness.json", "dangling", "../other", "no/../../../x", "/etc/hosts"] {
            assert!(sp.resolve_tool_path(bad, false).is_err(), "{bad}");
        }
        // A read-only working directory stays read-only.
        sp.mounts[0].mode = MountMode::Ro;
        assert!(sp.resolve_tool_path("f.txt", true).is_err());
        assert!(sp.resolve_tool_path("f.txt", false).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
}
