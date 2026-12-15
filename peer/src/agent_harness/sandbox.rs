//! Docker sandbox lifecycle: one long-lived container per agent session, tools run through
//! `docker exec` with arguments passed as argv (never through a host shell).

use super::mounts::MountSpec;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// Cap per stream when collecting exec output.
pub const MAX_EXEC_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct SandboxSpec {
    pub docker_bin: String,
    pub runtime: Option<String>,
    pub container_name: String,
    pub session_id: String,
    pub image: String,
    pub network: String,
    pub mounts: Vec<MountSpec>,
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

/// Returns the docker server version, or an error explaining why Docker is unusable.
pub async fn docker_server_version(docker_bin: &str) -> Result<String, String> {
    let out = run_docker(
        docker_bin,
        &["version", "--format", "{{.Server.Version}}"],
        Duration::from_secs(10),
    )
    .await?;
    if out.success() {
        Ok(out.stdout.trim().to_string())
    } else {
        Err(first_line(&out.stderr).unwrap_or_else(|| "docker daemon not reachable".into()))
    }
}

fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

async fn run_docker(docker_bin: &str, args: &[&str], timeout: Duration) -> Result<ExecOutput, String> {
    let mut cmd = Command::new(docker_bin);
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

/// Build `docker run` arguments for a session container.
pub fn run_args(spec: &SandboxSpec) -> Vec<String> {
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

/// Start (or create) the session container.
pub async fn ensure_running(spec: &SandboxSpec) -> Result<(), String> {
    let inspect = run_docker(
        &spec.docker_bin,
        &["inspect", "-f", "{{.State.Running}}", &spec.container_name],
        Duration::from_secs(15),
    )
    .await?;
    if inspect.success() {
        if inspect.stdout.trim() == "true" {
            return Ok(());
        }
        let start = run_docker(
            &spec.docker_bin,
            &["start", &spec.container_name],
            Duration::from_secs(60),
        )
        .await?;
        if start.success() {
            return Ok(());
        }
        // Stale container (e.g. a mount source vanished): recreate.
        let _ = remove(&spec.docker_bin, &spec.container_name).await;
    }
    let args = run_args(spec);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    // First run may pull the image.
    let out = run_docker(&spec.docker_bin, &arg_refs, Duration::from_secs(900)).await?;
    if out.success() {
        Ok(())
    } else {
        Err(format!(
            "docker run failed: {}",
            first_line(&out.stderr).unwrap_or_else(|| format!("exit {:?}", out.code))
        ))
    }
}

pub async fn remove(docker_bin: &str, container: &str) -> Result<(), String> {
    let out = run_docker(docker_bin, &["rm", "-f", container], Duration::from_secs(60)).await?;
    if out.success() || out.stderr.contains("No such container") {
        Ok(())
    } else {
        Err(first_line(&out.stderr).unwrap_or_default())
    }
}

pub async fn stop(docker_bin: &str, container: &str) -> Result<(), String> {
    let _ = run_docker(docker_bin, &["stop", "-t", "2", container], Duration::from_secs(30)).await?;
    Ok(())
}

/// `docker exec -i -w <workdir> <container> argv...`
pub async fn exec(
    spec: &SandboxSpec,
    argv: &[&str],
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<ExecOutput, String> {
    let mut cmd = Command::new(&spec.docker_bin);
    cmd.arg("exec");
    if stdin.is_some() {
        cmd.arg("-i");
    }
    cmd.args(["-w", &spec.workdir, &spec.container_name]);
    cmd.args(argv);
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
            docker_bin: "docker".into(),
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
        let args = run_args(&spec());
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
    fn quoting() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
}
