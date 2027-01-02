//! Git with the user's own access, for commands confined on this computer or in a container.
//!
//! A confined command has neither the user's SSH keys nor saved passwords. Git still runs in there,
//! but its conversations with servers pass through this module (see [`agent_sandbox::git`]), which
//! signs in the way Git does outside: `ssh` with the user's keys and agent, and Git's credential
//! helper for HTTPS. The command never sees a key or a password.
//!
//! Signing in is limited to repositories the user approved (`git_repositories`). The first command
//! that needs another one fails with an explanation; the user is asked once it has ended.
//!
//! In a container the conversations arrive from `git_container.py`, which runs there during the
//! command and is connected through its stdin and stdout.
//!
//! Nothing here runs Git inside a folder the agent can change with more than `git config --list`:
//! a repository's own configuration can name programs to run.

use super::runtime::{self, find_program};
use super::sandbox::{self, Backend, SandboxSpec};
use super::self_config::{ChangeRequest, WARN_GIT};
use super::session::{EventKind, Session};
use super::tools::{self, ToolOutcome};
use super::AgentHarness;
use agent_sandbox::git::{Head, Request, UP_HEADERS, DIR_VAR, HTTPS_ARG, REMOTE_HELPER, SSH_ARG};
use agent_sandbox::tunnel::{self, ack_path, frame_path, read_frame, write_frame, Wait, WINDOW};
use base64::Engine as _;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::mpsc;

/// The user's Git settings that confined commands get. Others may hold credentials or name
/// programs that cannot run there.
const SETTINGS: &[&str] = &[
    "user.name", "user.email", "init.defaultbranch", "core.autocrlf", "core.eol", "core.safecrlf", "core.longpaths", "core.symlinks",
    "core.filemode", "core.ignorecase", "core.precomposeunicode", "core.quotepath", "core.fscache", "pull.rebase", "pull.ff",
    "push.default", "push.autosetupremote", "push.followtags", "fetch.prune", "merge.ff", "merge.conflictstyle", "rebase.autostash",
    "rebase.autosquash", "filter.lfs.clean", "filter.lfs.smudge", "filter.lfs.process", "filter.lfs.required",
];

const SERVICES: &[&str] = &["git-upload-pack", "git-receive-pack"];
/// Conversations one command may have at the same time.
const MAX_STREAMS: usize = 32;
/// Program for the container's side.
const CONTAINER_SIDE: &str = include_str!("git_container.py");
const DOWN_HEADERS: &[&str] = &["content-type", "content-encoding", "cache-control"];

/// `host/owner/name`, how repositories are written in the settings.
pub fn repository(host: &str, path: &str) -> String {
    let path = path.trim_matches('/');
    format!("{host}/{}", path.strip_suffix(".git").unwrap_or(path)).to_lowercase()
}

/// A repository or pattern as typed by the user: an address, or `host/owner/*`.
pub fn parse_entry(s: &str) -> Result<String, String> {
    let bad = || format!("'{s}' is not a repository: write it like github.com/owner/name, or github.com/owner/*");
    let t = s.trim();
    let t = ["https://", "ssh://"].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
    let first = t.split('/').next().unwrap_or("");
    let t = first.rsplit_once('@').map_or(t, |(user, _)| &t[user.len() + 1..]);
    // git@host:owner/name
    let t = match t.split_once(':') {
        Some((host, path)) if !path.starts_with(|c: char| c.is_ascii_digit()) => format!("{host}/{path}"),
        _ => t.to_string(),
    };
    let (host, path) = t.split_once('/').ok_or_else(bad)?;
    let valid = |p: &str| !p.is_empty() && !p.contains(|c: char| c.is_whitespace() || c.is_control());
    if !valid(host) || host.contains('*') || !valid(path) || path.trim_end_matches("/*").trim_end_matches('*').contains('*') {
        return Err(bad());
    }
    Ok(repository(host, path))
}

/// Whether `list` allows `repo`; an entry ending in `/*` allows everything below.
pub fn allows(list: &[String], repo: &str) -> bool {
    list.iter().any(|e| match e.strip_suffix('*') {
        Some(prefix) if prefix.ends_with('/') => repo.starts_with(prefix),
        _ => e == repo,
    })
}

#[derive(Default)]
struct State {
    /// Repositories that would have needed the user's permission.
    wanted: Vec<String>,
    /// Sign-ins used by this command, by host and user name.
    logins: HashMap<Login, Option<String>>,
}

/// Host, repository path and user name.
type Login = (String, String, Option<String>);

struct Broker {
    up: PathBuf,
    down: PathBuf,
    allowed: Vec<String>,
    refused: Vec<String>,
    git: PathBuf,
    http: reqwest::Client,
    state: Mutex<State>,
    /// One question at a time: a credential helper may open a window.
    asking: tokio::sync::Mutex<()>,
}

/// Git access of one command; it ends when this is dropped.
pub struct GitAccess {
    dir: PathBuf,
    broker: Arc<Broker>,
    task: tokio::task::JoinHandle<()>,
    /// Folder of the Git to use when the computer has none.
    git_dir: Option<PathBuf>,
    container: Option<Container>,
}

/// The container's side: it ends when its stdin closes.
struct Container {
    child: Option<Child>,
    ready: Ready,
}

/// Files in the container, as announced by its side.
#[derive(serde::Deserialize)]
struct Ready {
    config: String,
    ssh: String,
}

impl Drop for GitAccess {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(mut child) = self.container.as_mut().and_then(|c| c.child.take()) {
            // Killing the container program at once could leave the other side running.
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move { tokio::time::timeout(Duration::from_secs(10), child.wait()).await.is_ok() });
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn no_window(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd
}

/// The user's settings, as they apply in `workdir`.
async fn user_settings(git: &Path, workdir: &str) -> Vec<(String, String)> {
    let mut cmd = tokio::process::Command::new(git);
    cmd.args(["config", "--list", "--includes", "--show-scope", "-z"]).current_dir(workdir).stdin(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(10), no_window(&mut cmd).output()).await;
    let Ok(Ok(out)) = out else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut parts = text.split('\0');
    let mut found = Vec::new();
    while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
        if matches!(scope, "system" | "global") && SETTINGS.contains(&key) {
            found.push((key.to_string(), value.to_string()));
        }
    }
    found
}

fn config_file(settings: &[(String, String)]) -> String {
    let quote = |v: &str| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
    let mut out = String::new();
    for (key, value) in settings {
        let (section, name) = key.rsplit_once('.').unwrap_or(("core", key));
        let section = match section.split_once('.') {
            Some((s, sub)) => format!("{s} {}", quote(sub)),
            None => section.to_string(),
        };
        out.push_str(&format!("[{section}]\n\t{name} = {}\n", quote(value)));
    }
    out
}

/// Find Git, or on Windows download it once when `wanted`.
async fn find_git(wanted: bool) -> Result<Option<(PathBuf, Option<PathBuf>)>, String> {
    if let Some(g) = find_program("git", &[]).into_iter().next() {
        return Ok(Some((g, None)));
    }
    if cfg!(windows) && wanted {
        let dir = runtime::ready_git().await?;
        return Ok(Some((dir.join("git.exe"), Some(dir))));
    }
    Ok(None)
}

impl AgentHarness {
    /// Run a shell command. A confined one, or one in a container with network access that mentions
    /// Git, gets [`GitAccess`], and the user is asked about the
    /// repositories it lacked, even in sessions that run without asking.
    pub(super) async fn run_bash(
        &self,
        session: &Arc<Session>,
        call_id: &str,
        spec: &SandboxSpec,
        args: &Value,
        timeout_secs: u64,
        task_id: Option<&str>,
    ) -> ToolOutcome {
        let wanted = args.get("command").and_then(Value::as_str).is_some_and(|c| c.contains("git"));
        let container = !spec.is_host();
        // Passing the conversations on would open a way out of a container without network.
        if if container { !wanted || spec.network == "none" } else { spec.confine.is_none() } {
            return tools::execute(spec, "bash", args, timeout_secs).await;
        }
        let allowed = self.config.read().await.git_repositories.clone();
        let refused = session.refused_repositories.lock().await.clone();
        let mut spec = spec.clone();
        let mut note = String::new();
        let access = if container {
            GitAccess::start_in_container(allowed, refused, &spec).await
        } else {
            GitAccess::start(allowed, refused, &spec.workdir, wanted).await
        };
        let access = access.and_then(|a| a.map(|a| a.open(&mut spec).map(|_| a)).transpose()).unwrap_or_else(|e| {
            tracing::warn!("agent git access: {e}");
            if wanted {
                let what = if container { "git runs without the user's access" } else { "git cannot reach servers" };
                note = format!("\n[{what}: {e}]");
            }
            None
        });
        let mut out = tools::execute(&spec, "bash", args, timeout_secs).await;
        out.output.push_str(&note);
        let missing = access.as_ref().map(GitAccess::wanted).unwrap_or_default();
        drop(access);
        if !missing.is_empty() {
            out.output.push_str(&self.ask_repositories(session, call_id, missing, task_id).await);
        }
        out
    }

    /// Ask the user to let agents use `repositories`; returns what to tell the agent.
    async fn ask_repositories(&self, session: &Arc<Session>, call_id: &str, repositories: Vec<String>, task_id: Option<&str>) -> String {
        let mut change = ChangeRequest::new("Let agents use your Git access").for_owner();
        change.set(if repositories.len() == 1 { "Repository" } else { "Repositories" }, repositories.join("\n"));
        change.warn(WARN_GIT);
        // Shown as a step of its own, below the command.
        let (id, name, args) = (format!("{call_id}-git"), "git_access", json!({"repositories": repositories}));
        let call = EventKind::ToolCall { call_id: id.clone(), name: name.into(), arguments: args.clone() };
        session.emit_in(task_id, call).await;
        let approved = self.wait_for_approval(session, &id, name, &args, task_id, Some(change), None).await.approved;
        let mut names = repositories.join(", ");
        let result = if approved {
            let mut cfg = self.config.read().await.clone();
            cfg.git_repositories.extend(repositories);
            cfg.git_repositories.sort();
            cfg.git_repositories.dedup();
            self.save_config(cfg).await.map(|_| format!("The user allowed git access to {names}. Run the git command again."))
        } else {
            session.refused_repositories.lock().await.extend(repositories);
            names.insert_str(0, "The user declined git access to ");
            Err(format!("{names}. Go on without it."))
        };
        let (ok, output) = match result {
            Ok(t) => (true, t),
            Err(t) => (false, t),
        };
        let done = EventKind::ToolResult { call_id: id, name: name.into(), ok, output: output.clone() };
        session.emit_in(task_id, done).await;
        format!("\n[{output}]")
    }
}

impl GitAccess {
    /// Prepare Git for one command that works in `workdir`. `wanted`: the command mentions Git.
    /// `None` when there is no Git on this computer.
    pub async fn start(allowed: Vec<String>, refused: Vec<String>, workdir: &str, wanted: bool) -> Result<Option<Self>, String> {
        let Some((git, git_dir)) = find_git(wanted).await? else {
            return Ok(None);
        };
        let fail = |e: std::io::Error| format!("git access could not be prepared: {e}");
        let (dir, up, down) = folders()?;

        let mut settings = user_settings(&git, workdir).await;
        let mut set = |k: &str, v: &str| settings.push((k.to_string(), v.to_string()));
        set(&format!("url.{REMOTE_HELPER}::https://.insteadof"), "https://");
        // Submodules only use protocols that are allowed explicitly.
        set(&format!("protocol.{REMOTE_HELPER}.allow"), "always");
        // The user's signing keys are out of reach.
        set("commit.gpgsign", "false");
        set("tag.gpgsign", "false");
        if cfg!(windows) {
            // Git compares the owner of the folder with the confined identity.
            set("safe.directory", "*");
        }
        std::fs::write(down.join("gitconfig"), config_file(&settings)).map_err(fail)?;
        let helper = down.join("bin").join(format!("git-remote-{REMOTE_HELPER}"));
        std::fs::write(&helper, format!("#!/bin/sh\nexec {} {HTTPS_ARG} \"$@\"\n", program()?)).map_err(fail)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).map_err(fail)?;
        }

        let broker = Broker::new(up, down, allowed, refused, git)?;
        let task = tokio::spawn(broker.clone().run());
        Ok(Some(Self { dir, broker, task, git_dir, container: None }))
    }

    /// The same for one command in the running container of `spec`.
    pub async fn start_in_container(allowed: Vec<String>, refused: Vec<String>, spec: &SandboxSpec) -> Result<Option<Self>, String> {
        // Git on this computer knows the sign-ins for HTTPS.
        let Some((git, git_dir)) = find_git(true).await? else {
            return Err("Git is not installed on this computer".into());
        };
        let mut cmd = sandbox::exec_command(spec, &["python3", "-c", CONTAINER_SIDE], true, &[])?;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("the container program could not start: {e}"))?;
        let (to, from) = (child.stdin.take().ok_or("no input")?, child.stdout.take().ok_or("no output")?);
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        let mut limited = (&mut from).take(4096);
        let read = tokio::time::timeout(Duration::from_secs(20), limited.read_until(b'\n', &mut line)).await;
        let ready = read.ok().and_then(Result::ok).and_then(|_| serde_json::from_slice::<Ready>(&line).ok());
        let ready = ready.ok_or("the container's side did not start; its image needs python3")?;

        let (dir, up, down) = folders()?;
        let broker = match Broker::new(up, down, allowed, refused, git) {
            Ok(b) => b,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        let task = tokio::spawn(broker.clone().run_piped(from, to));
        Ok(Some(Self { dir, broker, task, git_dir, container: Some(Container { child: Some(child), ready }) }))
    }

    /// Give a command that runs with `spec` this access.
    pub fn open(&self, spec: &mut SandboxSpec) -> Result<(), String> {
        if let Some(Container { ready, .. }) = &self.container {
            spec.env.extend([
                ("GIT_CONFIG_NOSYSTEM".into(), "0".into()),
                ("GIT_CONFIG_SYSTEM".into(), ready.config.clone()),
                ("GIT_SSH_COMMAND".into(), format!("python3 {}", sandbox::shell_quote(&ready.ssh))),
                ("GIT_SSH_VARIANT".into(), "ssh".into()),
                ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            ]);
            return Ok(());
        }
        let (Some(policy), Backend::Host(shell)) = (spec.confine.as_mut(), &mut spec.backend) else {
            return Ok(());
        };
        policy.read.push(self.broker.down.clone());
        policy.write.push(self.broker.up.clone());
        policy.read.extend(helper_program());
        // Libraries of a peer that runs from an AppImage.
        policy.read.extend(std::env::var_os("APPDIR").map(PathBuf::from).filter(|p| p.is_absolute()));
        policy.read.extend(self.git_dir.iter().filter_map(|d| d.parent()).map(Path::to_path_buf));
        shell.extra_path.insert(0, self.broker.down.join("bin"));
        shell.extra_path.extend(self.git_dir.clone());
        let text = |p: &Path| p.to_string_lossy().to_string();
        spec.env.extend([
            (DIR_VAR.into(), text(&self.dir)),
            ("GIT_CONFIG_NOSYSTEM".into(), "0".into()),
            ("GIT_CONFIG_SYSTEM".into(), text(&self.broker.down.join("gitconfig"))),
            ("GIT_SSH_COMMAND".into(), format!("{} {SSH_ARG}", program()?)),
            ("GIT_SSH_VARIANT".into(), "ssh".into()),
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ]);
        Ok(())
    }

    /// Repositories the command could not use without the user's permission.
    pub fn wanted(&self) -> Vec<String> {
        self.broker.state.lock().unwrap().wanted.clone()
    }
}

/// New folders for one command: all of it, `up` and `down`.
fn folders() -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let fail = |e: std::io::Error| format!("git access could not be prepared: {e}");
    let dir = super::config::data_dir().join("agent_git").join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(dir.join("up")).map_err(fail)?;
    std::fs::create_dir_all(dir.join("down").join("bin")).map_err(fail)?;
    let dir = PathBuf::from(runtime::plain_path(&std::fs::canonicalize(&dir).map_err(fail)?.to_string_lossy()));
    let (up, down) = (dir.join("up"), dir.join("down"));
    Ok((dir, up, down))
}

static HELPER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Program that acts as Git's helper, when it is not this one (tests).
pub fn set_helper_program(p: PathBuf) {
    let _ = HELPER.set(p);
}

fn helper_program() -> Option<PathBuf> {
    let p = HELPER.get().cloned().or_else(|| std::env::current_exe().ok())?;
    let p = std::fs::canonicalize(p).ok()?;
    Some(PathBuf::from(runtime::plain_path(&p.to_string_lossy())))
}

/// This program, quoted for a POSIX shell.
fn program() -> Result<String, String> {
    let p = helper_program().ok_or("the running program was not found")?;
    let p = p.to_string_lossy();
    Ok(super::sandbox::shell_quote(&if cfg!(windows) { p.replace('\\', "/") } else { p.to_string() }))
}

/// The container side's stdin, shared by all streams.
type Pipe = Arc<tokio::sync::Mutex<ChildStdin>>;

/// The peer's end of one stream.
enum Conversation {
    Files { broker: Arc<Broker>, id: String, sent: u64 },
    Piped { to: Pipe, id: u32 },
}

/// A frame from a container: stream, tag and data. `None` at the end, or when it is not a frame.
async fn read_piped(from: &mut BufReader<ChildStdout>) -> Option<(u32, u8, Vec<u8>)> {
    let (id, tag, len) = (from.read_u32().await.ok()?, from.read_u8().await.ok()?, from.read_u32().await.ok()? as usize);
    if len > tunnel::MAX_DATA {
        return None;
    }
    let mut data = vec![0; len];
    from.read_exact(&mut data).await.ok()?;
    Some((id, tag, data))
}

impl Conversation {
    async fn send(&mut self, tag: u8, data: &[u8]) -> Result<(), String> {
        let (broker, id, sent) = match self {
            Self::Files { broker, id, sent } => (broker, id, sent),
            Self::Piped { to, id } => {
                let mut frame = Vec::with_capacity(data.len() + 9);
                frame.extend(id.to_be_bytes());
                frame.push(tag);
                frame.extend((data.len() as u32).to_be_bytes());
                frame.extend(data);
                let mut to = to.lock().await;
                to.write_all(&frame).await.map_err(|e| e.to_string())?;
                return to.flush().await.map_err(|e| e.to_string());
            }
        };
        let ack = ack_path(&broker.up, id);
        let mut wait = Wait::default();
        while *sent >= WINDOW {
            let read = read_frame(&ack).map_err(|e| e.to_string())?;
            let read = read.and_then(|(_, d)| String::from_utf8_lossy(&d).parse::<u64>().ok()).unwrap_or(0);
            if *sent - read.min(*sent) < WINDOW {
                break;
            }
            tokio::time::sleep(wait.next()).await;
        }
        write_frame(&frame_path(&broker.down, id, *sent), tag, data).map_err(|e| e.to_string())?;
        if *sent >= 2 * WINDOW {
            // Read long ago.
            let _ = std::fs::remove_file(frame_path(&broker.down, id, *sent - 2 * WINDOW));
        }
        *sent += 1;
        Ok(())
    }

    async fn data(&mut self, tag: u8, data: &[u8]) -> Result<(), String> {
        for part in data.chunks(tunnel::MAX_DATA) {
            self.send(tag, part).await?;
        }
        Ok(())
    }

    async fn message(&mut self, text: &str) -> Result<(), String> {
        self.data(tunnel::ERR, format!("mtrxAI: {text}\n").as_bytes()).await
    }

    async fn head(&mut self, status: u16, headers: Vec<(String, String)>) -> Result<(), String> {
        let head = serde_json::to_vec(&Head { status, headers }).map_err(|e| e.to_string())?;
        self.send(tunnel::HEAD, &head).await
    }

    async fn exit(&mut self, code: i32) -> Result<(), String> {
        self.send(tunnel::EXIT, code.to_string().as_bytes()).await
    }
}

/// What the command sends on one stream.
struct Incoming {
    from: Source,
    ended: bool,
}

enum Source {
    Files { up: PathBuf, id: String, read: u64 },
    Piped(mpsc::Receiver<(u8, Vec<u8>)>),
}

impl Incoming {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.ended {
            return Ok(None);
        }
        let (up, id, read) = match &mut self.from {
            Source::Files { up, id, read } => (up, id, read),
            Source::Piped(frames) => {
                let (tag, data) = frames.recv().await.ok_or("the container's side ended")?;
                self.ended = tag != tunnel::DATA;
                return Ok((!self.ended).then_some(data));
            }
        };
        let path = frame_path(up, id, *read);
        let mut wait = Wait::default();
        loop {
            if let Some((tag, data)) = read_frame(&path).map_err(|e| e.to_string())? {
                let _ = std::fs::remove_file(&path);
                *read += 1;
                self.ended = tag != tunnel::DATA;
                return Ok((!self.ended).then_some(data));
            }
            tokio::time::sleep(wait.next()).await;
        }
    }
}

/// Undo Git's quoting of one shell word.
fn unquote(s: &str) -> Option<String> {
    let (mut out, mut rest) = (String::new(), s);
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('\'') {
            let end = r.find('\'')?;
            out.push_str(&r[..end]);
            rest = &r[end + 1..];
        } else {
            let r = rest.strip_prefix('\\')?;
            let c = r.chars().next().filter(|c| matches!(c, '\'' | '!'))?;
            out.push(c);
            rest = &r[1..];
        }
    }
    Some(out)
}

/// The service and repository path in what Git asks an SSH server to run.
fn ssh_command(command: &str) -> Option<(&'static str, String)> {
    let (service, path) = command.split_once(' ')?;
    let service = SERVICES.iter().find(|s| **s == service)?;
    let path = unquote(path)?;
    let plain = !path.is_empty() && !path.starts_with('-') && !path.contains(char::is_control);
    plain.then_some((*service, path))
}

fn valid_destination(d: &str) -> bool {
    let word = |s: &str| !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    match d.split_once('@') {
        Some((user, host)) => word(user) && word(host),
        None => word(d),
    }
}

/// Repository path of a request in Git's HTTP protocol; `None` for any other request.
fn http_repository<'a>(method: &str, path: &'a str) -> Option<&'a str> {
    let repo = match method {
        "GET" => SERVICES.iter().find_map(|s| path.strip_suffix(&format!("/info/refs?service={s}")))?,
        "POST" => SERVICES.iter().find_map(|s| path.strip_suffix(&format!("/{s}")))?,
        _ => return None,
    };
    let lower = repo.to_lowercase();
    // The address must mean to the server what it means here.
    let odd = repo.contains(['?', '#', '\\', '@'])
        || repo.contains(|c: char| c.is_whitespace() || c.is_control())
        || !repo.starts_with('/')
        || repo[1..].split('/').any(|p| matches!(p, "" | "." | ".."))
        || ["%2e", "%2f", "%5c", "%00"].iter().any(|e| lower.contains(e));
    (!odd).then_some(repo)
}

impl Broker {
    fn new(up: PathBuf, down: PathBuf, allowed: Vec<String>, refused: Vec<String>, git: PathBuf) -> Result<Arc<Self>, String> {
        let http = super::vision::fetch::client(|b| {
            b.redirect(reqwest::redirect::Policy::none()).no_gzip().no_brotli().no_deflate().https_only(true)
        })?;
        Ok(Arc::new(Self { up, down, allowed, refused, git, http, state: Mutex::default(), asking: tokio::sync::Mutex::new(()) }))
    }

    /// Serve a container's requests until its side ends or the task is aborted.
    async fn run_piped(self: Arc<Self>, mut from: BufReader<ChildStdout>, to: ChildStdin) {
        let to: Pipe = Arc::new(tokio::sync::Mutex::new(to));
        let mut open: HashMap<u32, mpsc::Sender<(u8, Vec<u8>)>> = HashMap::new();
        let mut streams = tokio::task::JoinSet::new();
        while let Some((id, tag, data)) = read_piped(&mut from).await {
            if tag != tunnel::OPEN {
                // Fails when nobody needs the rest.
                let gone = match open.get(&id) {
                    Some(s) => s.send((tag, data)).await.is_err() || tag != tunnel::DATA,
                    None => false,
                };
                if gone {
                    open.remove(&id);
                }
                continue;
            }
            while streams.try_join_next().is_some() {}
            let mut out = Conversation::Piped { to: to.clone(), id };
            if streams.len() >= MAX_STREAMS {
                let _ = out.message("too many git connections at the same time").await;
                let _ = out.exit(1).await;
                continue;
            }
            let (sender, frames) = mpsc::channel(WINDOW as usize);
            open.insert(id, sender);
            let input = Incoming { from: Source::Piped(frames), ended: false };
            streams.spawn(self.clone().answer(serde_json::from_slice(&data).ok(), out, input));
        }
    }

    /// Serve the command's requests until the task is aborted.
    async fn run(self: Arc<Self>) {
        let mut seen = HashSet::new();
        let mut streams = tokio::task::JoinSet::new();
        loop {
            while streams.try_join_next().is_some() {}
            for name in std::fs::read_dir(&self.up).into_iter().flatten().flatten().map(|e| e.file_name()) {
                let name = name.to_string_lossy();
                let Some(id) = name.strip_suffix(".0") else { continue };
                let plain = id.len() <= 80 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
                if !plain || streams.len() >= MAX_STREAMS || !seen.insert(id.to_string()) {
                    continue;
                }
                streams.spawn(self.clone().serve(id.to_string()));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn serve(self: Arc<Self>, id: String) {
        let first = frame_path(&self.up, &id, 0);
        let request = read_frame(&first).ok().flatten().filter(|(t, _)| *t == tunnel::OPEN);
        let _ = std::fs::remove_file(&first);
        let out = Conversation::Files { broker: self.clone(), id: id.clone(), sent: 0 };
        let input = Incoming { from: Source::Files { up: self.up.clone(), id, read: 1 }, ended: false };
        self.answer(request.and_then(|(_, d)| serde_json::from_slice(&d).ok()), out, input).await
    }

    async fn answer(self: Arc<Self>, request: Option<Request>, mut out: Conversation, input: Incoming) {
        let r = match request {
            Some(Request::Ssh { destination, port, command, protocol }) => {
                self.ssh(&mut out, input, &destination, port, &command, protocol).await
            }
            Some(Request::Http { method, host, path, user, headers }) => {
                self.https(&mut out, input, &method, &host, &path, user, headers).await
            }
            None => Err("unreadable request".into()),
        };
        if let Err(e) = r {
            let _ = out.message(&e).await;
            let _ = out.exit(1).await;
        }
    }

    /// Whether the user approved `repo`; otherwise they are asked when the command ends.
    async fn permitted(&self, out: &mut Conversation, repo: &str) -> Result<bool, String> {
        if allows(&self.allowed, repo) {
            return Ok(true);
        }
        if self.refused.iter().any(|r| r == repo) {
            out.message(&format!("the user declined access to {repo}. Go on without it.")).await?;
            return Ok(false);
        }
        {
            let mut s = self.state.lock().unwrap();
            if !s.wanted.iter().any(|r| r == repo) && s.wanted.len() < 10 {
                s.wanted.push(repo.to_string());
            }
        }
        out.message(&format!("{repo} needs the user's permission. They are asked as soon as this command ends; then run it again.")).await?;
        Ok(false)
    }

    async fn ssh(
        &self,
        out: &mut Conversation,
        mut input: Incoming,
        destination: &str,
        port: Option<u16>,
        command: &str,
        protocol: Option<String>,
    ) -> Result<(), String> {
        let (service, path) = ssh_command(command).ok_or("only git fetch and push are available over SSH")?;
        if !valid_destination(destination) {
            return Err("unsupported SSH address".into());
        }
        let host = destination.rsplit('@').next().unwrap_or(destination);
        let host = port.filter(|p| *p != 22).map_or(host.to_string(), |p| format!("{host}:{p}"));
        if !self.permitted(out, &repository(&host, &path)).await? {
            return out.exit(128).await;
        }
        let ssh = find_program("ssh", &runtime::git_program_dirs()).into_iter().next().ok_or("ssh is not installed on this computer")?;
        let mut cmd = tokio::process::Command::new(ssh);
        // Nobody can answer questions here. A new server's key is remembered, a changed one refused.
        for o in ["BatchMode=yes", "StrictHostKeyChecking=accept-new", "ClearAllForwardings=yes", "ForwardAgent=no"] {
            cmd.args(["-o", o]);
        }
        if let Some(p) = protocol.filter(|p| p.len() < 100 && p.chars().all(|c| c.is_ascii_alphanumeric() || "=:._-".contains(c))) {
            cmd.args(["-o", "SendEnv=GIT_PROTOCOL"]).env("GIT_PROTOCOL", p);
        }
        if let Some(p) = port {
            cmd.args(["-p", &p.to_string()]);
        }
        cmd.args(["--", destination, &format!("{service} {}", super::sandbox::shell_quote(&path))]);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = no_window(&mut cmd).spawn().map_err(|e| format!("ssh could not start: {e}"))?;
        let (mut stdin, mut stdout, mut stderr) =
            (child.stdin.take(), child.stdout.take().ok_or("no output")?, child.stderr.take().ok_or("no output")?);
        // Ends with this conversation.
        let mut feeding = tokio::task::JoinSet::new();
        feeding.spawn(async move {
            while let Ok(Some(d)) = input.next().await {
                let Some(w) = stdin.as_mut() else { break };
                if w.write_all(&d).await.is_err() || w.flush().await.is_err() {
                    break;
                }
            }
            drop(stdin);
        });
        let (mut a, mut b) = (vec![0; tunnel::MAX_DATA], vec![0; 8192]);
        let (mut a_open, mut b_open) = (true, true);
        while a_open || b_open {
            tokio::select! {
                n = stdout.read(&mut a), if a_open => match n {
                    Ok(n @ 1..) => out.send(tunnel::DATA, &a[..n]).await?,
                    _ => a_open = false,
                },
                n = stderr.read(&mut b), if b_open => match n {
                    Ok(n @ 1..) => out.send(tunnel::ERR, &b[..n]).await?,
                    _ => b_open = false,
                },
            }
        }
        let code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(255);
        out.exit(code).await
    }

    /// `Authorization` value for `host`, from Git's credential helper.
    async fn login(&self, host: &str, repo_path: &str, user: Option<&str>) -> Option<String> {
        let key = (host.to_string(), repo_path.to_string(), user.map(str::to_string));
        let _one = self.asking.lock().await;
        if let Some(known) = self.state.lock().unwrap().logins.get(&key) {
            return known.clone();
        }
        let mut cmd = tokio::process::Command::new(&self.git);
        cmd.args(["credential", "fill"])
            // A folder the agent cannot change, outside any repository.
            .current_dir(&self.down)
            .env("GIT_CEILING_DIRECTORIES", self.down.parent().unwrap_or(&self.down))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut ask = format!("protocol=https\nhost={host}\npath={}\n", repo_path.trim_start_matches('/'));
        if let Some(u) = user {
            ask.push_str(&format!("username={u}\n"));
        }
        ask.push('\n');
        let found = async {
            let mut child = no_window(&mut cmd).spawn().ok()?;
            child.stdin.take()?.write_all(ask.as_bytes()).await.ok()?;
            let out = child.wait_with_output().await.ok()?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=').map(str::to_string));
            let pair = format!("{}:{}", get("username")?, get("password")?);
            Some(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair)))
        };
        // Long enough to sign in in a window the helper opens.
        let found = tokio::time::timeout(Duration::from_secs(180), found).await.ok().flatten();
        self.state.lock().unwrap().logins.insert(key, found.clone());
        found
    }

    #[allow(clippy::too_many_arguments)]
    async fn https(
        &self,
        out: &mut Conversation,
        input: Incoming,
        method: &str,
        host: &str,
        path: &str,
        user: Option<String>,
        headers: Vec<(String, String)>,
    ) -> Result<(), String> {
        let repo_path = http_repository(method, path).ok_or("only git fetch and push are available here")?;
        let url = reqwest::Url::parse(&format!("https://{host}{path}")).map_err(|e| e.to_string())?;
        let port = url.port().map_or(String::new(), |p| format!(":{p}"));
        let user = user.filter(|u| !u.is_empty());
        if format!("{}{port}", url.host_str().unwrap_or("")) != host.to_lowercase()
            || user.as_ref().is_some_and(|u| u.contains(char::is_control))
            || !url.username().is_empty()
        {
            return Err("unsupported address".into());
        }
        let host = host.to_lowercase();
        let repo = repository(&host, repo_path);
        let own_login = headers.iter().any(|(k, _)| k == "authorization");
        let request = |login: Option<&String>| {
            let mut r = self.http.request(if method == "GET" { reqwest::Method::GET } else { reqwest::Method::POST }, url.clone());
            for (k, v) in headers.iter().filter(|(k, _)| UP_HEADERS.contains(&k.as_str())) {
                r = r.header(k, v);
            }
            match login {
                Some(l) => r.header("authorization", l),
                None => r,
            }
        };
        let known = || self.state.lock().unwrap().logins.get(&(host.clone(), repo_path.to_string(), user.clone())).cloned().flatten();
        let login = if own_login || !allows(&self.allowed, &repo) { None } else { known() };

        let unreachable = |e: reqwest::Error| format!("{host} could not be reached: {e}");
        let mut answer = if method == "GET" {
            request(login.as_ref()).send().await.map_err(unreachable)?
        } else {
            let body = futures_util::stream::unfold(input, |mut i| async move {
                match i.next().await {
                    Ok(Some(d)) => Some((Ok::<_, std::io::Error>(d), i)),
                    Ok(None) => None,
                    Err(e) => Some((Err(std::io::Error::other(e)), i)),
                }
            });
            request(login.as_ref()).body(reqwest::Body::wrap_stream(body)).send().await.map_err(unreachable)?
        };
        if method == "GET" && answer.status() == 401 && !own_login {
            if !self.permitted(out, &repo).await? {
                out.head(403, Vec::new()).await?;
                return out.exit(0).await;
            }
            if login.is_none() {
                match self.login(&host, repo_path, user.as_deref()).await {
                    Some(l) => answer = request(Some(&l)).send().await.map_err(unreachable)?,
                    None => {
                        out.message(&format!("Git on this computer is not signed in to {host}. The user can sign in by using git there once.")).await?
                    }
                }
            }
            if answer.status() == 401 {
                out.message(&format!("{host} did not accept the sign-in saved on this computer.")).await?;
            }
        }
        // 401 would make Git ask for a password.
        let status = if answer.status() == 401 { 403 } else { answer.status().as_u16() };
        let mut send: Vec<(String, String)> = Vec::new();
        for k in DOWN_HEADERS {
            if let Some(v) = answer.headers().get(*k).and_then(|v| v.to_str().ok()) {
                send.push((k.to_string(), v.to_string()));
            }
        }
        if answer.status().is_redirection() {
            // Followed by Git, through here again.
            let to = answer.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|l| url.join(l).ok());
            let to = to.filter(|t| t.scheme() == "https").ok_or("the server redirects to an unsupported address")?;
            send.push(("location".into(), to.to_string()));
        }
        out.head(status, send).await?;
        let mut body = answer.bytes_stream();
        while let Some(part) = body.next().await {
            out.data(tunnel::DATA, &part.map_err(|e| format!("{host}: {e}"))?).await?;
        }
        out.exit(0).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories_are_named_the_same_however_they_are_reached() {
        for s in ["https://github.com/Me/App.git", "git@github.com:me/app.git", "ssh://git@github.com/me/app", "github.com/me/app/", "https://me@github.com/me/app"] {
            assert_eq!(parse_entry(s).unwrap(), "github.com/me/app", "{s}");
        }
        assert_eq!(parse_entry("host:8443/a/b").unwrap(), "host:8443/a/b");
        assert_eq!(parse_entry("github.com/me/*").unwrap(), "github.com/me/*");
        for s in ["", "github.com", "*", "*/a", "github.com/*/x", "github.com/ a"] {
            assert!(parse_entry(s).is_err(), "{s}");
        }
        let list = vec!["github.com/me/*".to_string(), "h/one".to_string()];
        assert!(allows(&list, "github.com/me/app") && allows(&list, "h/one"));
        assert!(!allows(&list, "github.com/men/app") && !allows(&list, "h/one2"));
    }

    #[test]
    fn only_git_requests_pass() {
        assert_eq!(http_repository("GET", "/a/b.git/info/refs?service=git-upload-pack"), Some("/a/b.git"));
        assert_eq!(http_repository("POST", "/a/b.git/git-receive-pack"), Some("/a/b.git"));
        for (m, p) in [
            ("GET", "/a/b"),
            ("GET", "/a/b/info/refs?service=other"),
            ("DELETE", "/a/b/git-receive-pack"),
            ("POST", "/ok/../b/git-receive-pack"),
            ("POST", "/ok/%2E%2e/b/git-receive-pack"),
            ("POST", "/ok?x=/git-receive-pack"),
            ("POST", "//b/git-receive-pack"),
        ] {
            assert_eq!(http_repository(m, p), None, "{m} {p}");
        }
        assert_eq!(ssh_command("git-upload-pack 'me/it'\\''s.git'"), Some(("git-upload-pack", "me/it's.git".into())));
        for c in ["ls", "git-upload-pack 'a'; id", "git-upload-pack a", "git-upload-pack '--x'", "sh 'a'", "git-upload-pack 'a' 'b'"] {
            assert_eq!(ssh_command(c), None, "{c}");
        }
        assert!(valid_destination("git@github.com") && valid_destination("work"));
        for d in ["-oProxyCommand=x", "a@-x", "a b", "", "a@b@c"] {
            assert!(!valid_destination(d), "{d}");
        }
    }

    #[test]
    fn settings_are_written_the_way_git_reads_them() {
        let f = config_file(&[("user.name".into(), "A \"B\" \\ C".into()), ("url.x::https://.insteadof".into(), "https://".into())]);
        assert_eq!(f, "[user]\n\tname = \"A \\\"B\\\" \\\\ C\"\n[url \"x::https://\"]\n\tinsteadof = \"https://\"\n");
    }
}
