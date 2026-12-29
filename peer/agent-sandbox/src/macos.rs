//! macOS: a Seatbelt profile applied by the system's own `sandbox-exec`.

use super::{tools, Policy, Support};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

pub fn support() -> Result<Support, String> {
    if Path::new(SANDBOX_EXEC).is_file() {
        Ok(Support { name: "Seatbelt", network: true, listen: true })
    } else {
        Err("this version of macOS no longer includes sandbox-exec".into())
    }
}

/// Everything is refused unless allowed here; for files and network the last matching rule wins.
///
/// Left out on purpose: the keychain (`com.apple.SecurityServer`), Launch Services and `launchd`
/// jobs, the pasteboard and the window server, all of which act outside the sandbox.
const BASE: &str = r#"(version 1)
(deny default)
(import "system.sb")
(allow process-exec process-fork)
(allow process-info* (target same-sandbox))
(allow signal (target same-sandbox))
(allow sysctl-read)
(allow ipc-posix-sem)
(allow file-map-executable)
(allow file-ioctl (literal "/dev/null") (literal "/dev/zero") (literal "/dev/random") (literal "/dev/urandom"))
(allow file-write-data (literal "/dev/null") (literal "/dev/zero"))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.system.opendirectoryd.membership")
  (global-name "com.apple.SystemConfiguration.configd")
  (global-name "com.apple.SystemConfiguration.DNSConfiguration")
  (global-name "com.apple.networkd")
  (global-name "com.apple.trustd")
  (global-name "com.apple.trustd.agent")
  (global-name "com.apple.dnssd.service"))
(allow system-socket)
(allow network-outbound (remote ip "*:*") (literal "/private/var/run/mDNSResponder"))
(allow network-inbound (local ip "*:*"))
(allow network-bind (local ip "*:*"))
(allow file-read*)
(deny file-read* (subpath "/Users") (subpath "/Volumes") (subpath "/private/tmp") (subpath "/private/var/folders") (subpath "/private/var/root"))
"#;

/// A path as a string of the profile language.
fn quoted(p: &Path) -> String {
    format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
}

fn profile(policy: &Policy, extra_path: &[PathBuf], home: Option<&Path>) -> io::Result<String> {
    let mut p = BASE.to_string();
    let private = policy.private_dirs().iter().map(std::fs::canonicalize).collect::<Result<Vec<_>, _>>()?;
    let within = std::fs::canonicalize(&policy.private)?;
    if private.iter().any(|d| d.parent() != Some(&*within)) {
        return Err(io::Error::other("the agents' home was replaced by a link"));
    }
    let programs = tools::program_paths(policy, home, extra_path);
    if let Some(h) = home.and_then(|h| std::fs::canonicalize(h).ok()) {
        p.push_str(&format!("(deny file-read* (subpath {}))\n", quoted(&h)));
    }
    // Programs look at the folders above their files; that shows their names, not what is inside.
    let readable = programs.iter().chain(&policy.read).chain(&policy.write).chain(&private);
    let mut parents: Vec<&Path> = readable.flat_map(|d| d.ancestors().skip(1)).collect();
    parents.sort();
    parents.dedup();

    // The last matching rule wins, so going from outer to inner folders the closest one decides.
    // For the same folder the stricter rule comes last.
    const READ: &[&str] = &["allow file-read*", "deny file-write*"];
    const WRITE: &[&str] = &["allow file-read* file-write*"];
    const NOTHING: &[&str] = &["deny file-read* file-write*"];
    let secrets = tools::tool_secrets(home);
    let mut rules: Vec<(&Path, u8, &[&str])> = Vec::new();
    rules.extend(policy.write.iter().chain(&private).map(|d| (d.as_path(), 0, WRITE)));
    rules.extend(programs.iter().chain(&policy.read).map(|d| (d.as_path(), 1, READ)));
    rules.extend(policy.protected.iter().chain([&policy.private]).chain(&secrets).map(|d| (d.as_path(), 2, NOTHING)));
    rules.sort_by_key(|(d, strictness, _)| (d.components().count(), *strictness));
    for (d, _, verbs) in rules {
        for verb in verbs {
            p.push_str(&format!("({verb} (subpath {}))\n", quoted(d)));
        }
    }
    // Taking away such a folder itself would allow a link in its place, followed by the next command
    // or by the peer.
    for d in policy.write.iter().chain(&private) {
        p.push_str(&format!("(deny file-write-unlink (literal {}))\n", quoted(d)));
    }
    for d in parents {
        p.push_str(&format!("(allow file-read-metadata (literal {}))\n", quoted(d)));
    }
    for port in &policy.blocked_ports {
        p.push_str(&format!("(deny network-outbound (remote ip \"*:{port}\"))\n"));
    }
    Ok(p)
}

pub fn command<S: AsRef<OsStr>>(
    policy: &Policy,
    program: &Path,
    args: &[S],
    extra_path: &[PathBuf],
    home: Option<&Path>,
) -> io::Result<Command> {
    support().map_err(io::Error::other)?;
    let mut cmd = Command::new(SANDBOX_EXEC);
    cmd.arg("-p").arg(profile(policy, extra_path, home)?).arg(program).args(args);
    Ok(cmd)
}

pub fn run_helper_if_requested() {}
