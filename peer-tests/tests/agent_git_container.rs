//! Commands in a container use Git with the user's own access, over HTTPS and SSH, without ever
//! getting a key or a password.
//!
//! The container program is a stand-in that runs the command here with an empty environment. With
//! `MTRXAI_TEST_CONTAINER=<name>` a running Docker container is used (it needs Git and Python 3).
#![cfg(unix)]

use peer::agent_harness::git_access::GitAccess;
use peer::agent_harness::runtime::{ContainerCli, Flavor};
use peer::agent_harness::sandbox::{self, Backend, SandboxSpec};
use std::io::BufRead;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

const TOKEN: &str = "s3cret-token";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn certificates(dir: &Path) {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair};
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name.push(rcgen::DnType::CommonName, "test ca");
    let ca = ca.self_signed(&ca_key).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".to_string()]).unwrap().signed_by(&key, &ca, &ca_key).unwrap();
    std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
    std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.join("key.pem"), key.serialize_pem()).unwrap();
}

/// Ends with the test, also when it fails.
struct Server(std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

/// Run `command` with access to `allowed`: whether it worked, its output, and what it lacked.
async fn run(spec: &SandboxSpec, allowed: &[String], command: &str) -> (bool, String, Vec<String>) {
    let access = GitAccess::start_in_container(allowed.to_vec(), Vec::new(), spec).await.unwrap().unwrap();
    let mut spec = spec.clone();
    access.open(&mut spec).unwrap();
    let out = sandbox::exec(&spec, &["sh", "-c", command], None, Duration::from_secs(120)).await.unwrap();
    let text = format!("{}{}", out.stdout, out.stderr);
    println!("$ {command}\n{text}\n");
    assert!(!text.contains(TOKEN), "the password reached the agent");
    (out.success(), text, access.wanted())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn containers_use_the_users_git_access() {
    let tmp = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("mtrxai-git-container-{}", uuid::Uuid::new_v4()));
    let (private, repos, bin, work) = (tmp.join("private"), tmp.join("repos"), tmp.join("bin"), tmp.join("work"));
    for d in [&private, &repos, &bin, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    let script = |name: &str, text: String| {
        let p = bin.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };

    std::fs::write(
        private.join("gitconfig"),
        format!("[user]\n\tname = Ada\n\temail = ada@example.com\n[credential]\n\thelper =\n\thelper = store --file='{}'\n", private.join("credentials").display()),
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", private.join("gitconfig"));
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    std::env::set_var("TEST_GIT_ROOT", &repos);
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", tmp.join("data"));

    let path = std::env::var("PATH").unwrap();
    // docker exec [-i] -w <dir> [-e K=V]… <name> <command>…
    let fake = script(
        "docker",
        format!(
            "#!/bin/bash\nshift\nvars=()\nwhile :; do case \"$1\" in -i) shift;; -w) cd \"$2\"; shift 2;; -e) vars+=(\"$2\"); shift 2;; *) break;; esac; done\n\
shift\nexec env -i PATH='{path}' HOME='{}' \"${{vars[@]}}\" \"$@\"\n",
            work.display()
        ),
    );
    std::fs::copy(env!("CARGO_BIN_EXE_agent-helper"), bin.join("ssh")).unwrap();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));

    let seed = tmp.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&seed, &["init", "-q"]);
    std::fs::write(seed.join("readme.txt"), "hello\n").unwrap();
    // Larger than what is on its way at one time.
    let noise: Vec<u8> = (0..12_000_000u64).map(|i| (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 37) as u8).collect();
    std::fs::write(seed.join("noise.bin"), noise).unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "first"]);
    for r in ["app", "public", "other"] {
        let to = repos.join(format!("me/{r}.git"));
        git(&seed, &["clone", "-q", "--bare", ".", &to.to_string_lossy()]);
        git(&to, &["config", "http.receivepack", "true"]);
    }

    certificates(&tmp);
    let mut server = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/agent_git_server.py"))
        .args([&repos, &tmp.join("cert.pem"), &tmp.join("key.pem")])
        .arg(format!("me:{TOKEN}"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map(Server)
        .unwrap();
    let mut port = String::new();
    std::io::BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let host = format!("localhost:{}", port.trim());
    std::fs::write(private.join("credentials"), format!("https://me:{TOKEN}@{}\n", host.replace(':', "%3a"))).unwrap();
    std::env::set_var("SSL_CERT_FILE", tmp.join("ca.pem"));
    std::env::set_var("NO_PROXY", "localhost,127.0.0.1");

    let real = std::env::var("MTRXAI_TEST_CONTAINER").ok();
    let program = if real.is_some() { "docker".into() } else { fake };
    let folder = format!("/tmp/mtrxai-test-{}", uuid::Uuid::new_v4());
    let mut spec = SandboxSpec {
        backend: Backend::Container(ContainerCli::new(program, Flavor::Docker)),
        runtime: None,
        container_name: real.clone().unwrap_or_else(|| "box".into()),
        session_id: "s".into(),
        image: String::new(),
        saved_image: None,
        network: "bridge".into(),
        mounts: Vec::new(),
        ports: Vec::new(),
        workdir: "/tmp".into(),
        memory: String::new(),
        cpus: String::new(),
        pids_limit: 0,
        run_as_host_user: false,
        workspace: None,
        confine: None,
        env: Vec::new(),
    };
    if real.is_some() {
        // The stand-in must not shadow the real program.
        std::fs::remove_file(bin.join("docker")).unwrap();
    }
    let made = sandbox::exec(&spec, &["mkdir", &folder], None, Duration::from_secs(20)).await.unwrap();
    assert!(made.success(), "{}", made.stderr);
    spec.workdir = folder.clone();

    // Public repositories need nothing from the user, also when they moved.
    for r in ["public", "moved"] {
        let (ok, _, wanted) = run(&spec, &[], &format!("git clone -q https://{host}/me/{r}.git && cat {r}/readme.txt")).await;
        assert!(ok && wanted.is_empty(), "{r}");
    }

    // A private one needs permission.
    let clone = format!("git clone -q https://{host}/me/app.git");
    let (ok, text, wanted) = run(&spec, &[], &clone).await;
    assert!(!ok && text.contains("permission"), "{text}");
    assert_eq!(wanted, [format!("{host}/me/app")]);
    let allowed = [format!("{host}/me/app"), "git.example.com/me/other".to_string()];
    assert!(run(&spec, &allowed, &clone).await.0);
    let user = "git config user.name Bot && git config user.email bot@example.com";
    let change = "cat noise.bin readme.txt > copy.bin && git add . && git commit -qm second";
    assert!(run(&spec, &allowed, &format!("cd app && {user} && {change} && git push -q origin HEAD:refs/heads/work && git fetch -q")).await.0);
    assert_eq!(git(&repos.join("me/app.git"), &["log", "-1", "--format=%an %s", "work"]), "Bot second");
    // The address stays the one that was typed.
    assert!(run(&spec, &allowed, "grep url app/.git/config").await.1.contains(&format!("https://{host}/me/app.git")));
    // A password of the command's own is used as it is.
    assert!(!run(&spec, &allowed, &format!("git ls-remote https://me:wrong@{host}/me/app.git")).await.0);

    // SSH, with the user's keys on the outside.
    let clone = "git clone -q git@git.example.com:me/other.git";
    let (ok, text, wanted) = run(&spec, &[], clone).await;
    assert!(!ok && text.contains("permission") && wanted == ["git.example.com/me/other"], "{text}");
    assert!(run(&spec, &allowed, clone).await.0);
    assert!(run(&spec, &allowed, &format!("cd other && {user} && {change} && git push -q origin HEAD:refs/heads/work")).await.0);
    assert_eq!(git(&repos.join("me/other.git"), &["log", "-1", "--format=%s", "work"]), "second");

    // Nothing leads to the login, and nothing stays behind.
    let (ok, _, _) = run(&spec, &allowed, &format!("printf 'protocol=https\\nhost={host}\\n\\n' | git credential fill")).await;
    assert!(!ok);
    let left = "sleep 2; ls -d \"$(dirname \"$1\")\"";
    let access = GitAccess::start_in_container(Vec::new(), Vec::new(), &spec).await.unwrap().unwrap();
    let mut opened = spec.clone();
    access.open(&mut opened).unwrap();
    let config = opened.env.iter().find(|(k, _)| k == "GIT_CONFIG_SYSTEM").unwrap().1.clone();
    drop(access);
    let out = sandbox::exec(&spec, &["sh", "-c", left, "sh", &config], None, Duration::from_secs(20)).await.unwrap();
    assert!(!out.success(), "{}", out.stdout);
    assert!(std::fs::read_dir(tmp.join("data/agent_git")).unwrap().next().is_none());

    let _ = sandbox::exec(&SandboxSpec { workdir: "/tmp".into(), ..spec }, &["rm", "-rf", &folder], None, Duration::from_secs(20)).await;
    let _ = std::fs::remove_dir_all(&tmp);
}
