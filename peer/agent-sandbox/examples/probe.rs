//! Temporary: how child programs behave inside the Windows sandbox.
use agent_sandbox::{command, Policy};
use std::process::{Command, Stdio};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    agent_sandbox::run_helper_if_requested();
    let base = std::env::temp_dir().join("probe");
    for d in ["project", "data/home"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    let strip = |p: std::path::PathBuf| std::path::PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"));
    let base = strip(std::fs::canonicalize(&base).unwrap());
    let policy = Policy { read: vec![], write: vec![base.join("project")], protected: vec![base.join("data")], private: base.join("data/home"), blocked_ports: vec![] };
    policy.prepare().unwrap();
    let sys = r"C:\Windows\System32\";
    let mut probes: Vec<(String, Vec<String>)> = vec![
        (format!("{sys}cmd.exe"), vec!["/c".into(), "echo direct".into()]),
        (format!("{sys}cmd.exe"), vec!["/c".into(), "cmd /c echo nested & echo after %errorlevel%".into()]),
        (format!("{sys}cmd.exe"), vec!["/c".into(), "whoami & echo rc %errorlevel%".into()]),
        (format!("{sys}WindowsPowerShell\\v1.0\\powershell.exe"), vec!["-NoProfile".into(), "-Command".into(), "whoami; cmd /c echo nested; $LASTEXITCODE; [Console]::Out.Flush()".into()]),
    ];
    for sh in &args[1..] {
        for s in ["echo plain", "cmd.exe /c echo one", "cmd.exe /c echo two; echo rc=$?", "whoami.exe; echo rc=$?", "(echo sub); echo rc=$?", "x=$(echo cap); echo $x", "echo a | cat; echo rc=$?", "echo b > f; mv f g; echo rc=$?; cat g", "sh -c 'echo inner'; echo rc=$?"] {
            probes.push((sh.clone(), vec!["-c".into(), s.into()]));
        }
    }
    for (program, a) in probes {
        for (mode, piped) in [("null", false), ("pipe", true)] {
            for confined in [false, true] {
                let p = std::path::Path::new(&program);
                let mut c = if confined {
                    command(&policy, p, &a, &[p.parent().unwrap().to_path_buf()]).unwrap()
                } else {
                    let mut c = Command::new(p);
                    c.args(&a);
                    c
                };
                c.current_dir(base.join("project")).stdin(if piped { Stdio::piped() } else { Stdio::null() });
                let o = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap().wait_with_output().unwrap();
                println!("{} {:?} stdin={mode} confined={confined} -> {:?} out={:?} err={:?}", p.file_name().unwrap().to_string_lossy(), a, o.status.code().map(|c| format!("{c:x}")), String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr).chars().take(400).collect::<String>());
            }
        }
    }
}
