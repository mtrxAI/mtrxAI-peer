//! What a confined command can and cannot do, on the system the tests run on.
//!
//! On Windows `MTRXAI_TEST_SH` names a busybox shell (Git's own sh cannot start in there).

use agent_sandbox::{busybox_args, command, support, Policy};
use std::path::{Path, PathBuf};
use std::process::Output;

struct Fixture {
    base: PathBuf,
    policy: Policy,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn plain(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).unwrap();
    PathBuf::from(c.to_string_lossy().trim_start_matches(r"\\?\"))
}

/// A project, a read-only folder, and the peer's data next to them, all under one folder.
fn fixture() -> Fixture {
    let base = std::env::temp_dir().join(format!("agent-sandbox-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&base);
    for d in ["project", "docs", "data/agent_home", "documents"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    let base = plain(&base);
    std::fs::write(base.join("data/agent_harness.json"), "pairing-secret").unwrap();
    std::fs::write(base.join("documents/diary.txt"), "private").unwrap();
    std::fs::write(base.join("docs/readme.txt"), "hello docs").unwrap();
    let policy = Policy {
        read: vec![base.join("docs")],
        write: vec![base.join("project")],
        protected: vec![base.join("data")],
        private: base.join("data/agent_home"),
        blocked_ports: Vec::new(),
    };
    policy.prepare().unwrap();
    Fixture { base, policy }
}

fn shell() -> (PathBuf, Vec<PathBuf>) {
    if cfg!(windows) {
        let sh = PathBuf::from(std::env::var_os("MTRXAI_TEST_SH").expect("MTRXAI_TEST_SH: path of busybox, named sh.exe"));
        let dir = sh.parent().unwrap().to_path_buf();
        (sh, vec![dir])
    } else {
        ("/bin/sh".into(), Vec::new())
    }
}

fn run(f: &Fixture, script: &str) -> Output {
    run_in(f, &f.base.join("project"), script)
}

fn run_in(f: &Fixture, dir: &Path, script: &str) -> Output {
    let (sh, path) = shell();
    let args = if cfg!(windows) { busybox_args(&sh, &["-c", script]) } else { vec!["-c".into(), script.into()] };
    let mut cmd = command(&f.policy, &sh, &args, &path).unwrap();
    cmd.current_dir(dir);
    let out = cmd.output().unwrap();
    println!("$ {script}\n{}{}[{:?}]", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr), out.status.code());
    out
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn sh_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Runs first thing in every test: on Windows this same program is the helper process.
fn ready() -> bool {
    #[cfg(windows)]
    agent_sandbox::set_helper(env!("CARGO_BIN_EXE_agent-sandbox-helper"));
    match support() {
        Ok(s) => {
            println!("confined with {s:?}");
            true
        }
        // CI sets this so that a missing feature cannot pass for a success.
        Err(e) if std::env::var_os("MTRXAI_TEST_REQUIRE_SANDBOX").is_some() => panic!("{e}"),
        Err(e) => {
            println!("skipped: {e}");
            false
        }
    }
}

#[test]
fn works_in_the_session_folders() {
    if !ready() {
        return;
    }
    let f = fixture();
    let out = run(&f, "mkdir -p src && echo one > src/a.txt && mv src/a.txt b.txt && cat b.txt && rm b.txt && echo kept > c.txt");
    assert!(out.status.success());
    assert_eq!(stdout(&out), "one");
    assert_eq!(std::fs::read_to_string(f.base.join("project/c.txt")).unwrap().trim(), "kept");

    let docs = sh_path(&f.base.join("docs"));
    assert_eq!(stdout(&run(&f, &format!("cat '{docs}/readme.txt'"))), "hello docs");
    assert!(!run(&f, &format!("echo x >> '{docs}/readme.txt'")).status.success());
    assert!(!run(&f, &format!("echo x > '{docs}/new.txt'")).status.success());
    assert_eq!(std::fs::read_to_string(f.base.join("docs/readme.txt")).unwrap(), "hello docs");

    // A home and a temporary folder of its own, and pipes, children and exit codes as usual.
    assert!(run(&f, r#"echo x > "$HOME/f" && echo y > "$TMPDIR/f" && cat "$HOME/f" "$TMPDIR/f""#).status.success());
    assert_eq!(stdout(&run(&f, "printf 'b\\na\\n' | sort | head -n 1")), "a");
    assert_eq!(run(&f, "exit 7").status.code(), Some(7));
}

#[test]
fn cannot_reach_the_peer_or_the_users_files() {
    if !ready() {
        return;
    }
    let f = fixture();
    let (data, documents) = (sh_path(&f.base.join("data")), sh_path(&f.base.join("documents")));
    // Commands do run, so the failures below are refusals.
    assert_eq!(stdout(&run(&f, "echo ok")), "ok");
    for script in [
        format!("cat '{data}/agent_harness.json'"),
        format!("echo '{{}}' > '{data}/agent_harness.json'"),
        format!("rm -f '{data}/agent_harness.json'; test ! -e '{data}/agent_harness.json'"),
        format!("ls '{data}'"),
        format!("cat '{documents}/diary.txt'"),
        format!("echo x > '{documents}/new.txt'"),
        "cat ../data/agent_harness.json".to_string(),
    ] {
        let out = run(&f, &script);
        assert!(!stdout(&out).contains("pairing-secret") && !stdout(&out).contains("private"), "{script}");
        if !script.starts_with("rm") {
            assert!(!out.status.success(), "{script}");
        }
    }
    assert_eq!(std::fs::read_to_string(f.base.join("data/agent_harness.json")).unwrap(), "pairing-secret");
    assert!(!f.base.join("documents/new.txt").exists());
}

#[test]
fn a_scratch_folder_inside_the_peers_data_works() {
    if !ready() {
        return;
    }
    let mut f = fixture();
    let scratch = f.base.join("data/agent_workspaces/one");
    std::fs::create_dir_all(&scratch).unwrap();
    f.policy.write = vec![scratch.clone()];
    let s = sh_path(&scratch);
    let out = run_in(&f, &scratch, "echo x > f && cat f && pwd && cd . && ls");
    assert!(stdout(&out).starts_with('x') && out.stderr.is_empty());
    assert!(!run_in(&f, &scratch, &format!("cat '{s}/../../agent_harness.json'")).status.success());
    assert!(!run_in(&f, &scratch, &format!("ls '{s}/..'")).status.success());
}

#[test]
fn secrets_of_the_peer_are_not_in_the_environment() {
    if !ready() {
        return;
    }
    let f = fixture();
    std::env::set_var("MTRXAI_PROXY_TOKEN", "peer-token");
    std::env::set_var("SOME_API_KEY", "peer-key");
    let out = stdout(&run(&f, r#"echo "[$MTRXAI_PROXY_TOKEN$SOME_API_KEY][$MTRXAI_SANDBOX]""#));
    assert_eq!(out, "[][1]");
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn usual_programs_start() {
        if !ready() {
            return;
        }
        let f = fixture();
        assert_eq!(stdout(&run(&f, "cmd.exe /c echo hi")), "hi");
        assert_eq!(run(&f, "exec cmd.exe /c exit 3").status.code(), Some(3));
        assert_eq!(stdout(&run(&f, r#"exec timeout 20 sh -c 'echo "a  b"; x=$(cmd.exe /c echo c); echo "$x"' "#)).replace('\r', ""), "a  b\nc");
        assert_eq!(stdout(&run(&f, "powershell.exe -NoProfile -Command \"'a b' + 'c'\"")), "a bc");
        assert!(run(&f, "ls -la && grep -rn x . ; find . -type f; true").status.success());
    }

    #[test]
    fn this_computers_services_are_closed() {
        if !ready() {
            return;
        }
        let f = fixture();
        let peer = TcpListener::bind("0.0.0.0:0").unwrap();
        peer.set_nonblocking(true).unwrap();
        let port = peer.local_addr().unwrap().port();
        let own = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr()));
        let mut addresses = vec!["127.0.0.1".to_string(), "localhost".into(), "[::ffff:127.0.0.1]".into()];
        addresses.extend(own.map(|a| a.ip().to_string()));
        for a in &addresses {
            let out = run(&f, &format!("curl.exe -sS --noproxy '*' --max-time 4 http://{a}:{port}/"));
            assert!(!out.status.success(), "{a}");
            assert!(peer.accept().is_err(), "{a}");
        }
        // The internet is reachable.
        assert!(run(&f, "curl.exe -sS --max-time 30 -o page https://github.com && test -s page").status.success());
    }
}

#[cfg(unix)]
mod unix {
    use super::*;

    #[test]
    fn links_do_not_lead_out() {
        if !ready() {
            return;
        }
        let f = fixture();
        let out = run(&f, "ln -s ../data d && cat d/agent_harness.json");
        assert!(!out.status.success() && stdout(&out).is_empty());
        // Its folders themselves stay in place.
        let project = f.base.join("project");
        let gone = r#"cd "$TMPDIR" && { mv "$HOME" h || mv "$1" p || rmdir "$1"; }"#;
        assert!(!run(&f, &format!("set -- '{}'; {gone}", project.display())).status.success());
        assert!(project.is_dir());
        // Replacing a session folder by a link must not open what it points to next time.
        std::fs::remove_dir_all(f.base.join("project")).unwrap();
        std::fs::create_dir(f.base.join("project")).unwrap();
        let sub = f.base.join("project/sub");
        std::os::unix::fs::symlink(f.base.join("documents"), &sub).unwrap();
        let mut policy = f.policy.clone();
        policy.write = vec![sub];
        let opened = command(&policy, Path::new("/bin/sh"), &["-c", &format!("cat '{}/diary.txt'", f.base.join("documents").display())], &[])
            .and_then(|mut c| c.output())
            .map(|o| o.status.success());
        assert!(!opened.unwrap_or(false));
    }

    #[test]
    fn a_read_only_folder_inside_a_writable_one_stays_read_only() {
        if !ready() {
            return;
        }
        let mut f = fixture();
        std::fs::create_dir_all(f.base.join("project/vendor")).unwrap();
        std::fs::create_dir_all(f.base.join("project/src")).unwrap();
        std::fs::write(f.base.join("project/vendor/lib.txt"), "lib").unwrap();
        f.policy.read.push(f.base.join("project/vendor"));
        assert!(run(&f, "cat vendor/lib.txt && echo x > src/new.txt && ls . >/dev/null").status.success());
        assert!(!run(&f, "echo x > vendor/lib.txt").status.success());
    }
}

/// Python tries what a determined command would.
#[cfg(unix)]
mod network {
    use super::*;
    use std::net::TcpListener;

    fn python(f: &Fixture, code: &str) -> Output {
        let file = f.base.join("project/t.py");
        std::fs::write(&file, code).unwrap();
        run(f, "python3 t.py")
    }

    fn python_works(f: &Fixture) -> bool {
        python(f, "print('ok')").status.success()
    }

    /// First address of this computer that is not loopback, if it has one.
    fn own_address() -> Option<String> {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect("192.0.2.1:9").ok()?;
        Some(s.local_addr().ok()?.ip().to_string())
    }

    #[test]
    fn the_peers_port_is_closed_and_others_are_open() {
        if !ready() {
            return;
        }
        let mut f = fixture();
        if !python_works(&f) {
            println!("skipped: no python3");
            return;
        }
        let peer = TcpListener::bind("0.0.0.0:0").unwrap();
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let (peer, other) = (peer.local_addr().unwrap().port(), other.local_addr().unwrap().port());
        f.policy.blocked_ports = vec![peer];
        let own = own_address();
        let mut addresses = vec!["127.0.0.1", "0.0.0.0", "localhost"];
        addresses.extend(own.as_deref());
        for a in addresses {
            let out = python(&f, &format!("import socket; socket.create_connection(('{a}', {peer}), 5); print('in')"));
            assert_ne!(stdout(&out), "in", "{a}");
        }
        if support().unwrap().network {
            let out = python(&f, &format!("import socket; socket.create_connection(('127.0.0.1', {other}), 5); print('in')"));
            assert_eq!(stdout(&out), "in");
            // Its own servers work too.
            let out = python(
                &f,
                "import socket\ns=socket.create_server(('127.0.0.1',0)); c=socket.create_connection(s.getsockname()); print('in')",
            );
            assert_eq!(stdout(&out), "in");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_side_doors_to_the_peers_port() {
        if !ready() {
            return;
        }
        let mut f = fixture();
        if !python_works(&f) {
            return;
        }
        let peer = TcpListener::bind("127.0.0.1:0").unwrap();
        peer.set_nonblocking(true).unwrap();
        let port = peer.local_addr().unwrap().port();
        f.policy.blocked_ports = vec![port];
        let attempts = [
            // Multipath TCP and SMC fall back to TCP with a peer that does not speak them.
            format!("s=socket.socket(socket.AF_INET, socket.SOCK_STREAM, 262); s.connect(('127.0.0.1',{port}))"),
            "socket.socket(43, socket.SOCK_STREAM, 0)".to_string(),
            // Fast open connects while sending.
            format!("s=socket.socket(); s.sendto(b'x', 0x20000000, ('127.0.0.1',{port}))"),
            format!("s=socket.socket(); s.sendmsg([b'x'], [], 0x20000000, ('127.0.0.1',{port}))"),
            // Unspecified address, IPv4 inside IPv6.
            format!("s=socket.socket(socket.AF_INET6, socket.SOCK_STREAM); s.connect(('::ffff:127.0.0.1',{port}))"),
        ];
        for a in attempts {
            let out = python(&f, &format!("import socket\n{a}\nprint('in')"));
            assert_ne!(stdout(&out), "in", "{a}");
            assert!(peer.accept().is_err(), "{a}");
        }
    }

    #[test]
    fn local_sockets_of_other_programs_are_closed() {
        if !ready() {
            return;
        }
        let f = fixture();
        if !python_works(&f) {
            return;
        }
        // Short path: socket names are limited to about 100 bytes.
        let path = std::path::PathBuf::from(format!("/tmp/as-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _docker = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let out = python(
            &f,
            &format!("import socket\ns=socket.socket(socket.AF_UNIX); s.connect('{}'); print('in')", path.display()),
        );
        let _ = std::fs::remove_file(&path);
        assert_ne!(stdout(&out), "in");
        // Pairs, which programs use between their own processes, still work.
        let out = python(&f, "import socket\na,b=socket.socketpair(); a.send(b'in'); print(b.recv(2).decode())");
        assert_eq!(stdout(&out), "in");
    }

    #[test]
    fn cannot_touch_the_peers_process() {
        if !ready() {
            return;
        }
        let f = fixture();
        if !python_works(&f) {
            return;
        }
        // Whatever it says, the environment must not end up in the test's output.
        for file in ["environ", "maps", "cwd/Cargo.toml", "root/etc/hostname"] {
            let code = format!("open('/proc/{}/{file}','rb').read(1); print('in')", std::process::id());
            assert_ne!(stdout(&python(&f, &code)), "in", "{file}");
        }
        let mem = format!("open('/proc/{}/mem','r+b'); print('in')", std::process::id());
        assert_ne!(stdout(&python(&f, &mem)), "in");
        let out = python(&f, "import subprocess\nsubprocess.run(['true'], check=True); print('ok')");
        assert_eq!(stdout(&out), "ok");
    }
}
