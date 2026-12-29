//! Confines the commands agents run directly on the user's computer (sessions without a
//! container), using only what the operating system already offers: nothing to install, no
//! administrator rights, no extra user accounts.
//!
//! | System  | Built on |
//! |---------|----------|
//! | Linux   | Landlock and seccomp, applied to the child between fork and exec |
//! | macOS   | Seatbelt, through the system's `sandbox-exec` |
//! | Windows | Microsoft Execution Containers (MXC), through a helper process |
//!
//! A confined command can use the session's folders, a private home folder and the installed
//! programs. It cannot see the rest of the user's files, reach the peer's own API (where approvals
//! are given), talk to other programs through local sockets, or read secrets from the environment.
//! Confinement is inherited by everything the command starts and cannot be lifted from inside.

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub mod git;
mod tools;
pub mod tunnel;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod imp;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod imp;
#[cfg(windows)]
#[path = "windows.rs"]
mod imp;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[path = "unsupported.rs"]
mod imp;

/// Set in the environment of confined commands.
pub const ENV_MARK: &str = "MTRXAI_SANDBOX";

/// What a confined command may use. Everything else is out of reach.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Policy {
    /// Folders it may read, as canonical paths.
    pub read: Vec<PathBuf>,
    /// Folders it may read and change, as canonical paths.
    pub write: Vec<PathBuf>,
    /// Never reachable, even inside an allowed folder. An allowed folder inside a protected one
    /// stays allowed: the closest entry decides.
    pub protected: Vec<PathBuf>,
    /// Folder holding the commands' own home and temporary folders. It must not be writable by
    /// confined commands itself.
    pub private: PathBuf,
    /// TCP ports of the peer, unreachable on any address of this computer.
    pub blocked_ports: Vec<u16>,
}

/// What confinement means on this computer.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Support {
    /// Name of the system feature in use.
    pub name: &'static str,
    /// Whether confined commands have network access.
    pub network: bool,
    /// Whether programs on this computer can connect to a confined command.
    pub listen: bool,
}

/// Whether commands can be confined here, or why not (worded for the user).
pub fn support() -> Result<Support, String> {
    static SUPPORT: std::sync::OnceLock<Result<Support, String>> = std::sync::OnceLock::new();
    SUPPORT.get_or_init(imp::support).clone()
}

impl Policy {
    fn home(&self) -> PathBuf {
        self.private.join("home")
    }

    fn tmp(&self) -> PathBuf {
        self.private.join("tmp")
    }

    /// The private folders a command may write to.
    fn private_dirs(&self) -> Vec<PathBuf> {
        let mut v = vec![self.home(), self.tmp()];
        if cfg!(windows) {
            v.push(self.private.join("roaming"));
            v.push(self.private.join("local"));
        }
        v
    }

    /// Create the private folders. Call it before the first [`command`].
    pub fn prepare(&self) -> io::Result<()> {
        self.private_dirs().iter().try_for_each(std::fs::create_dir_all)
    }

    fn is_protected(&self, p: &Path) -> bool {
        self.protected.iter().any(|x| p.starts_with(x))
    }
}

/// `program args…`, confined to `policy`. The caller sets the working directory and stdio, and may
/// add environment variables; variables of the peer that look like secrets are already left out.
pub fn command<S: AsRef<OsStr>>(policy: &Policy, program: &Path, args: &[S], extra_path: &[PathBuf]) -> io::Result<Command> {
    let user_home = tools::user_home();
    let mut cmd = imp::command(policy, program, args, extra_path, user_home.as_deref())?;
    for (k, _) in std::env::vars_os() {
        if tools::is_private_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    for (k, v) in tools::environment(policy, user_home.as_deref(), extra_path) {
        cmd.env(k, v);
    }
    Ok(cmd)
}

/// Program to start as the helper process, when it is not the running one (tests).
#[cfg(windows)]
pub fn set_helper(path: impl Into<PathBuf>) {
    imp::set_helper(path.into());
}

/// Entry point of the helper process some systems need. Programs using this crate call it first
/// thing in `main`; it returns when the process was started normally.
pub fn run_helper_if_requested() {
    git::run_if_requested();
    imp::run_helper_if_requested();
}

/// Entries of `paths` strictly inside `root`.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn inside(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| p.starts_with(root) && *p != root).cloned().collect()
}

/// `root` without the protected paths inside it: `root` itself when there are none, else what is
/// next to them. Symbolic links met on the way are left out, since they may lead anywhere.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without(root: &Path, protected: &[PathBuf]) -> Vec<PathBuf> {
    if protected.iter().any(|p| root.starts_with(p)) {
        return Vec::new();
    }
    if !protected.iter().any(|p| p.starts_with(root)) {
        return vec![root.to_path_buf()];
    }
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_symlink()))
        .flat_map(|e| without(&e.path(), protected))
        .collect()
}

/// Arguments that make busybox-w32 (`sh`) run as if called with `args`. As the first program in a
/// Windows container it does not see its parent, takes itself for an orphan, and exits without
/// waiting for a program it replaces itself with. So another shell stays outside.
pub fn busybox_args(sh: &Path, args: &[&str]) -> Vec<String> {
    let sh = sh.to_string_lossy().replace('\\', "/");
    let outer = ["-c", r#""$0" "$@"; exit $?"#, &sh];
    outer.iter().chain(args).map(|a| a.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_are_cut_out() {
        let base = std::env::temp_dir().join(format!("agent-sandbox-cut-{}", std::process::id()));
        for d in ["a/secret", "a/open", "b"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        let protected = vec![base.join("a/secret")];
        let mut got = without(&base, &protected);
        got.sort();
        assert_eq!(got, vec![base.join("a/open"), base.join("b")]);
        assert_eq!(without(&base.join("b"), &protected), vec![base.join("b")]);
        assert!(without(&base.join("a/secret/deep"), &protected).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
