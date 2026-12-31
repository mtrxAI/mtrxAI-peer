//! The inference cell (icell) that this peer runs in a container, started from the Servers page.
//!
//! The container runtime is one of those found by [`runtime::installed`]. The cell listens on
//! loopback only and is hardened like `mtrxAI-icell/docker/docker-compose.yml`. Its two access
//! tokens are made here, handed over in a private env file and kept with the server's secrets.

use crate::agent_harness::runtime::{ContainerCli, Flavor};
use crate::agent_harness::sandbox::{run_command, ExecOutput};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// Where the models live, so they outlast the container.
pub const MODELS_VOLUME: &str = "mtrxai-icell-models";
const IMAGE: &str = "docker.io/mtrxai/mtrx-icell:latest";
const IMAGE_CUDA: &str = "docker.io/mtrxai/mtrx-icell:cuda";
const FIRST_PORT: u16 = 8443;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// The NVIDIA image is several GB.
const PULL_TIMEOUT: Duration = Duration::from_secs(3 * 3600);
const READY_TIMEOUT: Duration = Duration::from_secs(90);

/// Saved in the peer's configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ManagedCell {
    /// Its entry in `llm_servers`.
    pub server_id: String,
    pub container: String,
    pub image: String,
    pub gpu: bool,
    pub flavor: Flavor,
    pub program: PathBuf,
}

impl ManagedCell {
    pub fn cli(&self) -> ContainerCli {
        ContainerCli::new(self.program.clone(), self.flavor)
    }
}

/// What the UI shows while the cell starts.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Job {
    pub running: bool,
    pub message: String,
    pub error: Option<String>,
}

/// One start at a time.
#[derive(Default)]
pub struct JobSlot(Mutex<Job>);

impl JobSlot {
    pub fn get(&self) -> Job {
        self.0.lock().unwrap().clone()
    }

    /// False when a start is already running.
    pub fn begin(&self, message: &str) -> bool {
        let mut job = self.0.lock().unwrap();
        if job.running {
            return false;
        }
        *job = Job { running: true, message: message.into(), error: None };
        true
    }

    pub fn step(&self, message: &str) {
        self.0.lock().unwrap().message = message.into();
    }

    pub fn finish(&self, result: Result<(), String>) {
        *self.0.lock().unwrap() = Job { error: result.err(), ..Job::default() };
    }
}

/// Whether the NVIDIA image can be used here (it is built for x86-64 only).
pub fn gpu_available() -> bool {
    cfg!(target_arch = "x86_64") && crate::agent_harness::vision::accel::detect_gpus().nvidia
}

/// `MTRXAI_ICELL_IMAGE` replaces the official image.
pub fn image(gpu: bool) -> String {
    std::env::var("MTRXAI_ICELL_IMAGE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if gpu { IMAGE_CUDA } else { IMAGE }.to_string())
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).expect("OS randomness");
    hex::encode(bytes)
}

pub fn new_container_name() -> String {
    format!("mtrxai-icell-{}", &random_token()[..8])
}

/// First free loopback port that no configured server uses, even one that is stopped now.
pub fn free_port(server_urls: &[String]) -> Result<u16, String> {
    let taken: Vec<u16> = server_urls
        .iter()
        .filter_map(|u| reqwest::Url::parse(u).ok()?.port_or_known_default())
        .collect();
    (FIRST_PORT..FIRST_PORT + 100)
        .filter(|p| !taken.contains(p))
        .find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
        .ok_or_else(|| "no free port for the inference cell".to_string())
}

fn run_args(flavor: Flavor, name: &str, image: &str, gpu: bool, port: u16, env_file: &str) -> Vec<String> {
    let mut a: Vec<String> = [
        "run", "-d", "--name", name, "--label", "net.mtrxai.icell=1", "--restart", "unless-stopped",
        "--read-only", "--cap-drop", "ALL",
        // Only to give /models to the cell's own user before it leaves root.
        "--cap-add", "CHOWN", "--cap-add", "SETUID", "--cap-add", "SETGID",
        "--security-opt", "no-new-privileges", "--pids-limit", "512",
        "--tmpfs", "/tmp:rw,noexec,nosuid,nodev,size=64m",
        // memlock: the cell keeps its key out of swap.
        "--ulimit", "core=0", "--ulimit", "memlock=1048576",
        // One model in memory at a time, so that each gets the whole GPU: two that share it are
        // left with a small context, and two large ones may not fit in memory at all.
        "-e", "MODELS_MAX=1",
        "--env-file", env_file,
    ]
    .map(String::from)
    .to_vec();
    a.extend(["-p".into(), format!("127.0.0.1:{port}:8443"), "-v".into(), format!("{MODELS_VOLUME}:/models")]);
    // The image inherits llama.cpp's health check, which can only fail in a cell (and running
    // programs inside one is what its guard stops). Older nerdctl lacks the flag, and the checks.
    if flavor != Flavor::Nerdctl {
        a.push("--no-healthcheck".into());
    }
    if gpu {
        a.extend(match flavor {
            Flavor::Podman => ["--device".into(), "nvidia.com/gpu=all".into()],
            Flavor::Docker | Flavor::Nerdctl => ["--gpus".into(), "all".into()],
        });
    }
    a.push(image.into());
    a
}

async fn call(cli: &ContainerCli, args: &[&str], timeout: Duration) -> Result<ExecOutput, String> {
    let mut cmd = cli.command();
    cmd.args(args);
    let out = run_command(cmd, None, timeout).await?;
    if out.success() {
        return Ok(out);
    }
    if out.timed_out {
        return Err(format!("{} {} took too long", cli.flavor.name(), args[0]));
    }
    let text = if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr };
    Err(format!("{} {}: {}", cli.flavor.name(), args[0], tail(text, 6)))
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Fetch the newest image. A copy that is already here will do when that fails (no network, or
/// an image built on this computer).
pub async fn pull(cli: &ContainerCli, image: &str) -> Result<(), String> {
    let Err(e) = call(cli, &["pull", image], PULL_TIMEOUT).await else { return Ok(()) };
    match call(cli, &["image", "inspect", image], COMMAND_TIMEOUT).await {
        Ok(_) => Ok(()),
        Err(_) => Err(e),
    }
}

/// Create and start the container.
pub async fn run(cell: &ManagedCell, port: u16, admin_token: &str, inference_token: &str) -> Result<(), String> {
    let env = format!("CELL_ADMIN_TOKEN={admin_token}\nCELL_INFERENCE_TOKEN={inference_token}\n");
    let file = crate::agent_harness::config::data_dir().join(format!("{}.env", cell.container));
    write_private(&file, &env).map_err(|e| format!("could not write {}: {e}", file.display()))?;
    let path = file.to_string_lossy();
    let args = run_args(cell.flavor, &cell.container, &cell.image, cell.gpu, port, &path);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let res = call(&cell.cli(), &args, COMMAND_TIMEOUT).await;
    let _ = std::fs::remove_file(&file);
    match res {
        Ok(_) => Ok(()),
        Err(e) => {
            // `run` leaves the container behind when only starting it failed.
            let _ = remove(cell).await;
            Err(if cell.gpu {
                format!("{e}\nThe NVIDIA Container Toolkit is needed to use the GPU. You can also run the cell without the GPU.")
            } else {
                e
            })
        }
    }
}

fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(text.as_bytes())
}

/// `running`, `exited`, … as the runtime says, `missing` when the container is gone, or
/// `unknown` when the runtime does not answer.
pub async fn state(cell: &ManagedCell) -> String {
    let args = ["container", "inspect", "--format", "{{.State.Status}}", &cell.container];
    match call(&cell.cli(), &args, Duration::from_secs(10)).await {
        Ok(out) => out.stdout.trim().to_string(),
        Err(e) if is_missing(&e) => "missing".into(),
        Err(_) => "unknown".into(),
    }
}

fn is_missing(err: &str) -> bool {
    err.to_ascii_lowercase().contains("no such container")
}

/// Wait until the cell answers. When it does not, the error has the end of its log.
pub async fn wait_ready(cell: &ManagedCell, client: &reqwest::Client, url: &str) -> Result<(), String> {
    let info = format!("{url}{}", mtrxai_icell_api::INFO_PATH);
    let start = std::time::Instant::now();
    let why = loop {
        let answer = client.get(&info).timeout(Duration::from_secs(5)).send().await;
        if answer.is_ok_and(|r| r.status().is_success()) {
            return Ok(());
        }
        let state = state(cell).await;
        if matches!(state.as_str(), "exited" | "stopped" | "dead" | "restarting" | "missing") {
            break format!("The inference cell stopped right after it started ({state}).");
        }
        if start.elapsed() > READY_TIMEOUT {
            break "The inference cell does not answer.".to_string();
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let log = match call(&cell.cli(), &["logs", "--tail", "20", &cell.container], COMMAND_TIMEOUT).await {
        Ok(out) => tail(&format!("{}\n{}", out.stdout, out.stderr), 8),
        Err(_) => String::new(),
    };
    Err(format!("{why}\n{log}").trim().to_string())
}

pub async fn start(cell: &ManagedCell) -> Result<(), String> {
    call(&cell.cli(), &["start", &cell.container], COMMAND_TIMEOUT).await.map(|_| ())
}

pub async fn stop(cell: &ManagedCell) -> Result<(), String> {
    match call(&cell.cli(), &["stop", &cell.container], COMMAND_TIMEOUT).await {
        Err(e) if !is_missing(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Delete the container; the models volume stays. A runtime that was uninstalled took the
/// container with it.
pub async fn remove(cell: &ManagedCell) -> Result<(), String> {
    if cell.program.is_absolute() && !cell.program.exists() {
        return Ok(());
    }
    match call(&cell.cli(), &["rm", "-f", &cell.container], COMMAND_TIMEOUT).await {
        Err(e) if !is_missing(&e) => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(args: &[String], pair: [&str; 2]) -> bool {
        args.windows(2).any(|w| w == pair)
    }

    #[test]
    fn cell_is_only_reachable_from_this_computer_and_never_shows_its_tokens() {
        let a = run_args(Flavor::Docker, "c", "img", false, 8450, "/tmp/e");
        assert!(has(&a, ["-p", "127.0.0.1:8450:8443"]));
        assert!(has(&a, ["-e", "MODELS_MAX=1"]));
        assert!(has(&a, ["--cap-drop", "ALL"]) && a.contains(&"--read-only".to_string()));
        assert!(has(&a, ["--env-file", "/tmp/e"]) && !a.iter().any(|x| x.contains("TOKEN")));
        assert!(!a.contains(&"--gpus".to_string()));
        assert_eq!(a.last().unwrap(), "img");
    }

    #[test]
    fn gpu_and_health_check_flags_follow_the_runtime() {
        let none = "--no-healthcheck".to_string();
        let docker = run_args(Flavor::Docker, "c", "img", true, 8443, "e");
        assert!(has(&docker, ["--gpus", "all"]) && docker.contains(&none));
        let podman = run_args(Flavor::Podman, "c", "img", true, 8443, "e");
        assert!(has(&podman, ["--device", "nvidia.com/gpu=all"]) && podman.contains(&none));
        let nerdctl = run_args(Flavor::Nerdctl, "c", "img", true, 8443, "e");
        assert!(has(&nerdctl, ["--gpus", "all"]) && !nerdctl.contains(&none));
    }

    #[test]
    fn port_of_a_configured_server_is_not_taken() {
        let first = free_port(&[]).unwrap();
        let next = free_port(&[format!("https://127.0.0.1:{first}")]).unwrap();
        assert!(next > first);
    }

    #[test]
    fn one_start_at_a_time() {
        let slot = JobSlot::default();
        assert!(slot.begin("a"));
        assert!(!slot.begin("b"));
        slot.finish(Err("no".into()));
        assert_eq!(slot.get().error.as_deref(), Some("no"));
        assert!(slot.begin("c") && slot.get().error.is_none());
    }
}
