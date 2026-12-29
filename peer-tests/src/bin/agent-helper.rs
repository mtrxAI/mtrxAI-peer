//! Stands in for the peer's program in tests: the test runner cannot be started as the helper that
//! confined commands use. Under the name `ssh` it is an SSH server's end of Git instead.

fn main() {
    let exe = std::env::current_exe().unwrap();
    if exe.file_stem().is_some_and(|n| n == "ssh") {
        std::process::exit(ssh());
    }
    peer::agent_harness::run_sandbox_helper_if_requested();
}

/// Serves the repositories in `$TEST_GIT_ROOT` and writes down how it was called.
fn ssh() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::path::PathBuf::from(std::env::var_os("TEST_GIT_ROOT").unwrap());
    std::fs::write(root.join("ssh.log"), args.join("\n")).unwrap();
    let command = args.last().unwrap();
    let (service, path) = command.split_once(' ').unwrap();
    let path = root.join(path.trim_matches('\''));
    let status = std::process::Command::new("git").arg(service.trim_start_matches("git-")).arg(path).status().unwrap();
    status.code().unwrap_or(1)
}
