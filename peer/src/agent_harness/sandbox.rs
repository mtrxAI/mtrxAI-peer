//! Sandbox lifecycle: one long-lived container per agent session (Docker, Podman or nerdctl),
//! tools run through `<cli> exec` with arguments passed as argv (never through a host shell).
//! Sessions in host mode skip the container and run the same POSIX scripts with the host's `sh`
//! in the session's working directory.

use super::mounts::MountSpec;
use super::runtime::{ContainerCli, Flavor, HostShell};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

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
    pub network: String,
    pub mounts: Vec<MountSpec>,
    /// Container path, or the host folder for host sessions.
    pub workdir: String,
    pub memory: String,
    pub cpus: String,
    pub pids_limit: u32,
    pub run_as_host_user: bool,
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
}

fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

async fn run_cli(cli: &ContainerCli, args: &[&str], timeout: Duration) -> Result<ExecOutput, String> {
    let mut cmd = cli.command();
    cmd.args(args);
    run_command(cmd, None, timeout).await
}

async fn read_limited<R: AsyncRead + Unpin>(mut r: R, limit: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        match r.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < limit {
                    let take = n.min(limit - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }
    (buf, truncated)
}

/// Spawn `cmd`, optionally feed stdin, and collect bounded output with a timeout.
pub async fn run_command(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<ExecOutput, String> {
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("failed to start {:?}: {e}", cmd.as_std().get_program()))?;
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
    let out_task = tokio::spawn(read_limited(stdout, MAX_EXEC_OUTPUT_BYTES));
    let err_task = tokio::spawn(read_limited(stderr, MAX_EXEC_OUTPUT_BYTES));

    let (code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(format!("wait failed: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            (None, true)
        }
    };
    let (out, out_trunc) = out_task.await.unwrap_or_default();
    let (err, err_trunc) = err_task.await.unwrap_or_default();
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
        // Stale container (e.g. a mount source vanished): recreate.
        let _ = remove(cli, &spec.container_name).await;
    }
    let args = run_args(spec, cli.flavor);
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

pub async fn stop(cli: &ContainerCli, container: &str) -> Result<(), String> {
    let _ = run_cli(cli, &["stop", "-t", "2", container], Duration::from_secs(30)).await?;
    Ok(())
}

/// Command that runs `argv` in the session: `<cli> exec -i -w <workdir> <container> argv…`, or
/// on the host with `sh` from [`HostShell`] when `argv[0]` is `sh`.
pub fn exec_command(spec: &SandboxSpec, argv: &[&str], interactive: bool, env: &[(String, String)]) -> Command {
    match &spec.backend {
        Backend::Container(cli) => {
            let mut cmd = cli.command();
            cmd.arg("exec");
            if interactive {
                cmd.arg("-i");
            }
            cmd.args(["-w", &spec.workdir]);
            for (k, v) in env {
                cmd.arg("-e").arg(format!("{k}={v}"));
            }
            cmd.arg(&spec.container_name);
            cmd.args(argv);
            cmd
        }
        Backend::Host(shell) => {
            let mut cmd = match argv.first() {
                Some(&"sh") | None => {
                    let mut c = shell.command();
                    c.args(argv.iter().skip(1));
                    c
                }
                // Anything else goes through the shell too, so PATH lookup (and `.cmd`
                // wrappers on Windows) behave like in a terminal.
                Some(_) => {
                    let mut c = shell.command();
                    c.args(["-c", r#"exec "$@""#, "sh"]);
                    c.args(argv);
                    c
                }
            };
            cmd.current_dir(&spec.workdir);
            for (k, v) in env {
                cmd.env(k, v);
            }
            cmd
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
    let cmd = exec_command(spec, argv, stdin.is_some(), &[]);
    // docker exec itself gets a little extra headroom over the in-container `timeout`.
    run_command(cmd, stdin, timeout + Duration::from_secs(10)).await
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
    use crate::agent_harness::mounts::MountMode;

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
            image: "node:22-bookworm".into(),
            network: "none".into(),
            mounts: vec![
                MountSpec { host: "/src".into(), container: "/workspace".into(), mode: MountMode::Rw },
                MountSpec { host: "/data".into(), container: "/data".into(), mode: MountMode::Ro },
            ],
            workdir: "/workspace".into(),
            memory: "2g".into(),
            cpus: "1".into(),
            pids_limit: 256,
            run_as_host_user: false,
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

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
}
