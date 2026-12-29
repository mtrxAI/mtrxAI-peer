//! Linux: Landlock decides which files and TCP ports a command may use; a small seccomp filter
//! closes what Landlock does not cover. Both work for normal users on any kernel since 5.13.

use super::{inside, tools, without, Policy, Support};
use std::ffi::{CString, OsStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

// linux/landlock.h
const FS_EXECUTE: u64 = 1 << 0;
const FS_WRITE_FILE: u64 = 1 << 1;
const FS_READ_FILE: u64 = 1 << 2;
const FS_READ_DIR: u64 = 1 << 3;
const FS_MAKE_CHAR: u64 = 1 << 6;
const FS_MAKE_BLOCK: u64 = 1 << 11;
const FS_REFER: u64 = 1 << 13;
const FS_TRUNCATE: u64 = 1 << 14;
const FS_IOCTL_DEV: u64 = 1 << 15;
const NET_CONNECT_TCP: u64 = 1 << 1;
const SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1 << 0;
const SCOPE_SIGNAL: u64 = 1 << 1;
const RULE_PATH_BENEATH: libc::c_int = 1;
const RULE_NET_PORT: libc::c_int = 2;

const READ: u64 = FS_EXECUTE | FS_READ_FILE | FS_READ_DIR;
/// Rights that make sense on a single file; the kernel refuses the others there.
const ON_FILES: u64 = FS_EXECUTE | FS_WRITE_FILE | FS_READ_FILE | FS_TRUNCATE | FS_IOCTL_DEV;

/// First Landlock version that can restrict TCP connections (Linux 6.7).
const ABI_NET: i32 = 4;

/// The system itself, readable like for any program.
const SYSTEM: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc", "/opt", "/nix", "/gnu", "/snap", "/proc", "/sys",
    "/home/linuxbrew", "/var/lib/flatpak/exports", "/var/lib/snapd/snap",
    // Where /etc/resolv.conf leads, and NixOS' current system.
    "/run/systemd/resolve", "/run/resolvconf", "/run/NetworkManager/resolv.conf", "/run/current-system", "/mnt/wsl/resolv.conf",
];
const DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full", "/dev/random", "/dev/urandom"];

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

#[repr(C)]
struct NetPortAttr {
    allowed_access: u64,
    port: u64,
}

/// Landlock version of the running kernel; 0 when missing or turned off.
fn abi() -> i32 {
    // SAFETY: with a null attribute and the VERSION flag the call only returns a number.
    let v = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0usize, 1u32) };
    v.max(0) as i32
}

pub fn support() -> Result<Support, String> {
    if AUDIT_ARCH.is_none() {
        return Err("protecting the computer from agents is not available on this processor yet".into());
    }
    match abi() {
        0 => Err("this Linux system does not offer Landlock (it needs kernel 5.13 or later with Landlock turned on)".into()),
        v => Ok(Support { name: "Landlock", network: v >= ABI_NET, listen: v >= ABI_NET }),
    }
}

fn handled_fs(abi: i32) -> u64 {
    let mut all = (1 << 13) - 1;
    if abi >= 2 {
        all |= FS_REFER;
    }
    if abi >= 3 {
        all |= FS_TRUNCATE;
    }
    if abi >= 5 {
        all |= FS_IOCTL_DEV;
    }
    all
}

fn check(ret: libc::c_long) -> io::Result<libc::c_long> {
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

struct Ruleset {
    fd: OwnedFd,
    fs: u64,
}

impl Ruleset {
    fn new(abi: i32) -> io::Result<Self> {
        let attr = RulesetAttr {
            handled_access_fs: handled_fs(abi),
            handled_access_net: if abi >= ABI_NET { NET_CONNECT_TCP } else { 0 },
            scoped: if abi >= 6 { SCOPE_ABSTRACT_UNIX_SOCKET | SCOPE_SIGNAL } else { 0 },
        };
        // Older kernels only know the first fields.
        let size: usize = match abi {
            6.. => 24,
            ABI_NET..=5 => 16,
            _ => 8,
        };
        // SAFETY: `attr` outlives the call and is at least `size` bytes long.
        let fd = check(unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &attr as *const RulesetAttr, size, 0u32) })?;
        // SAFETY: the kernel just returned this descriptor (close-on-exec) and nobody else owns it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        Ok(Self { fd, fs: attr.handled_access_fs })
    }

    /// Allow `access` on `path`, which must be canonical: confined commands can swap folders they
    /// may write to for links, so what was opened must still be at the expected place.
    fn allow(&self, path: &Path, access: u64) -> io::Result<()> {
        let c = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: `c` is a valid C string for the duration of the call.
        let raw = check(unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW) } as libc::c_long)?;
        // SAFETY: just opened, owned by nobody else.
        let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
        if std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))? != path {
            return Err(io::Error::other(format!("{} was replaced by a link", path.display())));
        }
        let mut allowed_access = access & self.fs;
        if !std::fs::symlink_metadata(path)?.is_dir() {
            allowed_access &= ON_FILES;
        }
        let rule = PathBeneathAttr { allowed_access, parent_fd: fd.as_raw_fd() };
        self.add(RULE_PATH_BENEATH, &rule)
    }

    /// Allow connections to every TCP port except `blocked`. Landlock has no "all but" rule.
    fn allow_ports_except(&self, blocked: &[u16]) -> io::Result<()> {
        (0..=u16::MAX)
            .filter(|p| !blocked.contains(p))
            .try_for_each(|p| self.add(RULE_NET_PORT, &NetPortAttr { allowed_access: NET_CONNECT_TCP, port: p.into() }))
    }

    fn add<T>(&self, kind: libc::c_int, rule: &T) -> io::Result<()> {
        // SAFETY: `rule` is the structure `kind` stands for and outlives the call.
        check(unsafe { libc::syscall(libc::SYS_landlock_add_rule, self.fd.as_raw_fd(), kind, rule as *const T, 0u32) }).map(|_| ())
    }
}

fn ruleset(policy: &Policy, abi: i32, extra_path: &[PathBuf], home: Option<&Path>) -> io::Result<Ruleset> {
    let rules = Ruleset::new(abi)?;
    let mut hidden = policy.protected.clone();
    hidden.push(policy.private.clone());
    hidden.extend(tools::tool_secrets(home));

    let system = SYSTEM.iter().filter_map(|p| std::fs::canonicalize(p).ok());
    for root in system.chain(tools::program_paths(policy, home, extra_path)) {
        for p in without(&root, &hidden) {
            // Installed programs may change meanwhile; what cannot be opened stays closed.
            let _ = rules.allow(&p, READ);
        }
    }
    for d in DEVICES {
        let _ = rules.allow(Path::new(d), FS_READ_FILE | FS_WRITE_FILE);
    }
    // Rules only add rights, so a read-only folder inside a writable one is cut out of it.
    let all = !(FS_MAKE_CHAR | FS_MAKE_BLOCK);
    for root in &policy.write {
        let hidden = inside(root, &policy.protected);
        let read_only = inside(root, &policy.read);
        for p in without(root, &[hidden.clone(), read_only].concat()) {
            rules.allow(&p, all)?;
        }
        for p in without(root, &hidden) {
            rules.allow(&p, READ)?;
        }
    }
    for root in &policy.read {
        for p in without(root, &inside(root, &policy.protected)) {
            rules.allow(&p, READ)?;
        }
    }
    for p in policy.private_dirs() {
        rules.allow(&std::fs::canonicalize(p)?, all)?;
    }
    if abi >= ABI_NET {
        rules.allow_ports_except(&policy.blocked_ports)?;
    }
    Ok(rules)
}

#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: Option<u32> = Some(0xC000_003E);
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: Option<u32> = Some(0xC000_00B7);
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const AUDIT_ARCH: Option<u32> = None;

/// Capabilities a peer running as root leaves to its agents, the same as in a container. The
/// others open ways around the sandbox: CAP_PERFMON alone is enough to read the peer's memory.
const KEPT_CAPABILITIES: u32 = 1 << 0 // CHOWN
    | 1 << 1 // DAC_OVERRIDE
    | 1 << 3 // FOWNER
    | 1 << 4 // FSETID
    | 1 << 5 // KILL
    | 1 << 6 // SETGID
    | 1 << 7 // SETUID
    | 1 << 10; // NET_BIND_SERVICE

/// Drop every other capability for good. Only makes system calls (see `pre_exec` below).
///
/// # Safety
/// Affects the calling thread only; meant for the child between fork and exec.
unsafe fn drop_capabilities() -> io::Result<()> {
    #[repr(C)]
    struct Header {
        version: u32,
        pid: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const VERSION_3: u32 = 0x2008_0522;
    libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0);
    for cap in 0..64u32 {
        if cap < 32 && KEPT_CAPABILITIES & (1 << cap) != 0 {
            continue;
        }
        // Fails for normal users, who have none, and past the last capability of this kernel.
        libc::prctl(libc::PR_CAPBSET_DROP, cap as libc::c_ulong, 0, 0, 0);
    }
    let mut header = Header { version: VERSION_3, pid: 0 };
    let mut data = [Data::default(); 2];
    check(libc::syscall(libc::SYS_capget, &mut header, data.as_mut_ptr()))?;
    data[0].effective &= KEPT_CAPABILITIES;
    data[0].permitted &= KEPT_CAPABILITIES;
    data[0].inheritable = 0;
    data[1] = Data::default();
    check(libc::syscall(libc::SYS_capset, &header, data.as_ptr())).map(|_| ())
}

const NR: u32 = 0;
const ARCH: u32 = 4;
/// Offset of the low half of a system call argument (little endian).
const fn arg(n: u32) -> u32 {
    16 + 8 * n
}

/// System call filter. What it refuses, and why:
/// - Unix sockets (and other local families): Docker, the desktop bus or systemd would run
///   commands outside the sandbox. Socket pairs keep working.
/// - Ways to open a TCP connection that Landlock does not see: MPTCP and SMC sockets, which fall
///   back to plain TCP, "fast open" sends, raw sockets and io_uring.
/// - All internet sockets where Landlock cannot block the peer's port (before Linux 6.7).
/// - The user's keyring, typing into a terminal, and kernel interfaces only root could use.
fn filter(abi: i32) -> Vec<libc::sock_filter> {
    const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    const JEQ: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    const JGE: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
    const JSET: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
    const AND: u16 = (libc::BPF_ALU | libc::BPF_AND | libc::BPF_K) as u16;
    const RET: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
    const MSG_FASTOPEN: u32 = 0x2000_0000;
    let op = |code: u16, k: u32, jt: u8, jf: u8| libc::sock_filter { code, jt, jf, k };
    let refuse = |errno: i32| op(RET, libc::SECCOMP_RET_ERRNO | errno as u32, 0, 0);
    let allow = op(RET, libc::SECCOMP_RET_ALLOW, 0, 0);

    let mut f = vec![
        op(LOAD, ARCH, 0, 0),
        op(JEQ, AUDIT_ARCH.unwrap_or(0), 1, 0),
        op(RET, libc::SECCOMP_RET_KILL_PROCESS, 0, 0),
        op(LOAD, NR, 0, 0),
    ];
    if cfg!(target_arch = "x86_64") {
        // The x32 calls are the same ones under other numbers.
        f.extend([op(JGE, 0x4000_0000, 0, 1), refuse(libc::ENOSYS)]);
    }
    let mut refused = vec![
        (libc::SYS_io_uring_setup, libc::ENOSYS),
        (libc::SYS_io_uring_enter, libc::ENOSYS),
        (libc::SYS_io_uring_register, libc::ENOSYS),
        (libc::SYS_keyctl, libc::EPERM),
        (libc::SYS_add_key, libc::EPERM),
        (libc::SYS_request_key, libc::EPERM),
        (libc::SYS_bpf, libc::EPERM),
        (libc::SYS_perf_event_open, libc::EPERM),
        (libc::SYS_userfaultfd, libc::EPERM),
        (libc::SYS_open_by_handle_at, libc::EPERM),
        (libc::SYS_kexec_load, libc::EPERM),
        (libc::SYS_init_module, libc::EPERM),
        (libc::SYS_finit_module, libc::EPERM),
        (libc::SYS_delete_module, libc::EPERM),
    ];
    if abi < 3 {
        // Landlock does not check it there, and it would empty files outside the sandbox.
        refused.push((libc::SYS_truncate, libc::EPERM));
    }
    for (nr, errno) in refused {
        f.extend([op(JEQ, nr as u32, 0, 1), refuse(errno)]);
    }
    // Each block below starts with the call number loaded and ends in a verdict.
    for (nr, flags) in [(libc::SYS_sendto, 3), (libc::SYS_sendmsg, 2), (libc::SYS_sendmmsg, 3)] {
        f.extend([
            op(JEQ, nr as u32, 0, 4),
            op(LOAD, arg(flags), 0, 0),
            op(JSET, MSG_FASTOPEN, 0, 1),
            refuse(libc::EOPNOTSUPP),
            allow,
        ]);
    }
    f.extend([
        op(JEQ, libc::SYS_ioctl as u32, 0, 4),
        op(LOAD, arg(1), 0, 0),
        op(JEQ, libc::TIOCSTI as u32, 0, 1),
        refuse(libc::EPERM),
        allow,
    ]);
    f.extend([op(JEQ, libc::SYS_socket as u32, 1, 0), allow, op(LOAD, arg(0), 0, 0)]);
    f.extend([op(JEQ, libc::AF_NETLINK as u32, 0, 1), allow]);
    f.extend([op(JEQ, libc::AF_INET as u32, 2, 0), op(JEQ, libc::AF_INET6 as u32, 1, 0), refuse(libc::EACCES)]);
    if abi < ABI_NET {
        f.push(refuse(libc::EACCES));
        return f;
    }
    f.extend([
        op(LOAD, arg(1), 0, 0),
        op(AND, 0xf, 0, 0),
        op(JEQ, libc::SOCK_STREAM as u32, 2, 0),
        op(JEQ, libc::SOCK_DGRAM as u32, 1, 0),
        refuse(libc::EPERM),
        op(LOAD, arg(2), 0, 0),
    ]);
    for proto in [0, libc::IPPROTO_TCP, libc::IPPROTO_UDP, libc::IPPROTO_ICMP, libc::IPPROTO_ICMPV6] {
        f.extend([op(JEQ, proto as u32, 0, 1), allow]);
    }
    f.push(refuse(libc::EPROTONOSUPPORT));
    f
}

pub fn command<S: AsRef<OsStr>>(
    policy: &Policy,
    program: &Path,
    args: &[S],
    extra_path: &[PathBuf],
    home: Option<&Path>,
) -> io::Result<Command> {
    support().map_err(io::Error::other)?;
    command_for(abi(), policy, program, args, extra_path, home)
}

/// [`command`] using only what Landlock version `abi` has.
fn command_for<S: AsRef<OsStr>>(
    abi: i32,
    policy: &Policy,
    program: &Path,
    args: &[S],
    extra_path: &[PathBuf],
    home: Option<&Path>,
) -> io::Result<Command> {
    let rules = ruleset(policy, abi, extra_path, home)?.fd;
    let filter = filter(abi);
    let mut cmd = Command::new(program);
    cmd.args(args);
    // SAFETY: the closure runs between fork and exec and only makes system calls; everything it
    // uses was allocated before.
    unsafe {
        cmd.pre_exec(move || {
            // Away from the peer's terminal, if it has one.
            libc::setsid();
            // Nothing the peer has open may leak in (std already marks its own descriptors).
            const CLOSE_RANGE_CLOEXEC: libc::c_uint = 4;
            check(libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, CLOSE_RANGE_CLOEXEC))?;
            drop_capabilities()?;
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) as libc::c_long)?;
            check(libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32))?;
            let prog = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr() as *mut libc::sock_filter };
            check(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog as *const libc::sock_fprog) as libc::c_long)?;
            Ok(())
        });
    }
    Ok(cmd)
}

pub fn run_helper_if_requested() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every jump of the filter lands on an instruction, and it ends in a verdict.
    #[test]
    fn filters_are_well_formed() {
        for abi in 1..=7 {
            let f = filter(abi);
            for (i, op) in f.iter().enumerate() {
                if u32::from(op.code) & 0x7 == libc::BPF_JMP {
                    assert!(i + 1 + usize::from(op.jt.max(op.jf)) < f.len(), "abi {abi}, instruction {i}");
                }
            }
            assert_eq!(u32::from(f.last().unwrap().code) & 0x7, libc::BPF_RET);
        }
    }

    /// Older kernels: files are protected the same, and without port rules there is no network.
    #[test]
    fn older_kernels_lose_the_network_not_the_protection() {
        if support().is_err() {
            return;
        }
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("agent-sandbox-abi-{}", std::process::id()));
        for d in ["work", "data"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        let secret = base.join("data/secret");
        std::fs::write(&secret, "secret").unwrap();
        let policy = Policy {
            write: vec![base.join("work")],
            protected: vec![base.join("data")],
            private: base.join("data/private"),
            ..Default::default()
        };
        policy.prepare().unwrap();
        let run = |abi: i32, script: &str| {
            let mut c = command_for(abi, &policy, Path::new("/bin/sh"), &["-c", script], &[], None).unwrap();
            c.current_dir(base.join("work")).output().unwrap().status.success()
        };
        for abi in 1..=3 {
            assert!(run(abi, "echo x > a && cat a"), "abi {abi}");
            assert!(!run(abi, "cat ../data/secret"), "abi {abi}");
            // By path, truncate(2) is not an open file for writing.
            let _ = run(abi, "python3 -c \"import os; os.truncate('../data/secret', 0)\"");
            assert_eq!(std::fs::read_to_string(&secret).unwrap(), "secret", "abi {abi}");
            assert!(!run(abi, "python3 -c 'import socket; socket.socket()'"), "abi {abi}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
