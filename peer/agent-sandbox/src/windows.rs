//! Windows: Microsoft Execution Containers (MXC), the process isolation of up-to-date Windows 11.
//!
//! MXC starts the confined process itself, while the harness works with ordinary child processes.
//! A helper sits in between: this same program, started again with [`HELPER_ARG`], which starts the
//! command in a container with its own stdin, stdout and stderr and passes on the exit code.

use super::{inside, tools, Policy, Support};
use mxc_sdk::v1::{
    self, ClipboardPolicy, ContainerRequest, FilesystemPolicy, NetworkAction, NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy, SpawnExtendedOptions,
    SpawnStdio, UiPolicy, WaitResult,
};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const HELPER_ARG: &str = "--mtrxai-agent-sandbox";
/// Exit code when the command could not be started at all.
const FAILED: i32 = 126;

static HELPER: OnceLock<PathBuf> = OnceLock::new();

pub fn set_helper(path: PathBuf) {
    let _ = HELPER.set(path);
}

/// What the helper needs to know, passed as its second argument.
#[derive(Serialize, Deserialize)]
struct Job {
    read: Vec<String>,
    write: Vec<String>,
    denied: Vec<String>,
}

fn text(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

pub fn support() -> Result<Support, String> {
    let s = v1::platform_support();
    if s.available_methods.iter().any(|m| m == "processcontainer") {
        // MXC could let this computer's programs in, but then the command also reaches theirs,
        // among them the peer.
        Ok(Support { name: "Microsoft Execution Containers", network: true, listen: false })
    } else {
        Err("this version of Windows cannot protect the computer from agents yet: it needs Windows 11 24H2 or later with current updates".into())
    }
}

pub fn command<S: AsRef<OsStr>>(
    policy: &Policy,
    program: &Path,
    args: &[S],
    extra_path: &[PathBuf],
    home: Option<&Path>,
) -> io::Result<Command> {
    support().map_err(io::Error::other)?;
    let private: Vec<PathBuf> = policy.private_dirs();
    let write: Vec<&PathBuf> = policy.write.iter().chain(&private).collect();
    let read: Vec<PathBuf> = tools::program_paths(policy, home, extra_path).into_iter().chain(policy.read.iter().cloned()).collect();
    // Everything is denied unless allowed, so only what sits inside an allowed folder needs naming.
    let mut hidden = policy.protected.clone();
    hidden.extend(tools::tool_secrets(home));
    let mut denied: Vec<String> = read.iter().chain(write.iter().copied()).flat_map(|r| inside(r, &hidden)).map(|p| text(&p)).collect();
    denied.sort();
    denied.dedup();
    let job = Job { read: read.iter().map(|p| text(p)).collect(), write: write.into_iter().map(|p| text(p)).collect(), denied };

    let helper = match HELPER.get() {
        Some(h) => h.clone(),
        None => std::env::current_exe()?,
    };
    let mut cmd = Command::new(helper);
    cmd.arg(HELPER_ARG).arg(serde_json::to_string(&job)?).arg(program).args(args);
    Ok(cmd)
}

/// One argument the way Windows programs split their command line.
fn quoted(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in a.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        out.push(c);
    }
    out.push_str(&"\\".repeat(backslashes));
    out.push('"');
    out
}

fn run_job(job: Job, argv: &[String]) -> Result<i32, String> {
    let line = argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ");
    let request = ContainerRequest {
        filesystem: Some(FilesystemPolicy {
            readonly_paths: job.read,
            readwrite_paths: job.write,
            denied_paths: job.denied,
            clear_policy_on_exit: None,
        }),
        // Out to the internet and the local network, never to this computer's own services (among
        // them the peer), whatever their port.
        network: Some(NetworkPolicy {
            egress: Some(NetworkEgressPolicy { default: Some(NetworkAction::Allow), ..Default::default() }),
            ingress: Some(NetworkIngressPolicy { default: Some(NetworkAction::Deny), host_loopback: Some(NetworkAction::Deny) }),
            runtime_config: None,
        }),
        // Neither the clipboard nor synthetic input, which could click in the peer's own window.
        // Windows as such stay allowed: without them user32.dll does not load, and even console
        // programs such as busybox and PowerShell need it to start.
        ui: Some(UiPolicy { disable: false, clipboard: ClipboardPolicy::None, allow_input_injection: false }),
        working_directory: std::env::current_dir().ok().map(|d| text(&d)),
        environment: Some(std::env::vars().collect()),
        ..ContainerRequest::new(line)
    };
    let mut options = SpawnExtendedOptions::default();
    options.stdio = SpawnStdio::Inherit;
    let mut process = v1::spawn_with_extended_options(request, options).map_err(|e| e.to_string())?;
    match process.wait_detailed().map_err(|e| e.to_string())? {
        WaitResult::Exited(code) => Ok(code),
        _ => Err("the command was stopped".into()),
    }
}

pub fn run_helper_if_requested() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(HELPER_ARG) {
        return;
    }
    let code = args
        .next()
        .ok_or_else(|| "missing job".to_string())
        .and_then(|j| serde_json::from_str::<Job>(&j).map_err(|e| e.to_string()))
        .and_then(|job| run_job(job, &args.collect::<Vec<_>>()))
        .unwrap_or_else(|e| {
            eprintln!("the agent sandbox could not start the command: {e}");
            FAILED
        });
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_for_windows() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("a b"), "\"a b\"");
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quoted(r#"\" x"#), r#""\\\" x""#);
    }
}
