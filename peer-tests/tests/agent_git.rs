//! Agents confined to their folders use Git with the user's own access, over HTTPS and SSH: each
//! repository after one approval, and without ever getting a key or a password.

mod common;

use common::test_app_state;
use peer::agent_harness::{git_access, harness, AgentHarness};
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const TOKEN: &str = "s3cret-token";

/// A model that runs the next command, then stops.
#[derive(Clone, Default)]
struct Script(Arc<std::sync::Mutex<Vec<String>>>);

impl Respond for Script {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let message = match self.0.lock().unwrap().pop() {
            Some(command) => json!({"role": "assistant", "content": "", "tool_calls": [{
                "id": format!("c{}", uuid::Uuid::new_v4()), "type": "function",
                "function": {"name": "bash", "arguments": json!({"command": command, "timeout_secs": 120}).to_string()},
            }]}),
            None => json!({"role": "assistant", "content": "done"}),
        };
        ResponseTemplate::new(200).set_body_json(json!({"choices": [{"message": message}]}))
    }
}

fn proxy_state(server_uri: &str, port: u16) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(test_app_state(proxy_cmd_tx)));
    let client_config = ClientConfig {
        setup_complete: true,
        peer_id: Some("desk-peer".to_string()),
        llm_servers: vec![LlmServerEntry {
            id: "test-ollama".to_string(),
            kind: "ollama".to_string(),
            url: server_uri.to_string(),
            label: None,
            attached: true,
            order: 0,
            source: "test".to_string(),
            api_type: None,
            models: Vec::new(),
            advertise_to_cluster: true,
        }],
        ..Default::default()
    };
    let config = Arc::new(RwLock::new(client_config.clone()));
    ProxyState::new(
        shared_state,
        config,
        "127.0.0.1:8080".to_string(),
        port,
        "127.0.0.1".to_string(),
        runtime_event_tx,
        room_notify_tx,
        swarm_notify_tx,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &client_config,
    )
}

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

struct Agent {
    h: Arc<AgentHarness>,
    base: String,
    id: String,
    script: Script,
}

impl Agent {
    /// Let the agent run `command`, answering requests with `approve`. Returns the command's result
    /// and what the user was asked.
    async fn run(&self, command: &str, approve: bool) -> (String, Vec<Value>) {
        self.script.0.lock().unwrap().push(command.to_string());
        self.h.send_message(&self.id, "go".into(), false, Vec::new()).await.unwrap();
        let (http, url) = (reqwest::Client::new(), format!("{}/sessions/{}", self.base, self.id));
        let session = self.h.get(&self.id).await.unwrap();
        let mut asked = Vec::new();
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let s: Value = http.get(&url).send().await.unwrap().json().await.unwrap();
            for call in s["pending_approvals"].as_array().unwrap() {
                let events: Value = http.get(format!("{url}/events?after=0")).send().await.unwrap().json().await.unwrap();
                let event = events["events"].as_array().unwrap().iter().rev().find(|e| e["type"] == "approval_required" && &e["call_id"] == call);
                asked.push(event.unwrap()["change"].clone());
                let answer = http.post(format!("{url}/approvals/{}", call.as_str().unwrap())).json(&json!({"approve": approve}));
                assert!(answer.send().await.unwrap().status().is_success());
            }
            let finished = session.task.lock().await.as_ref().is_none_or(|t| t.is_finished());
            if finished {
                break;
            }
        }
        let messages = session.data.lock().await.messages.clone();
        let last = messages.iter().rev().find(|m| m["role"] == "tool").expect("the command ran");
        let out = last["content"].as_str().unwrap().to_string();
        println!("$ {command}\n{out}\n");
        assert!(!out.contains(TOKEN), "the password reached the agent");
        (out, asked)
    }

    async fn ok(&self, command: &str) -> String {
        let (out, asked) = self.run(command, false).await;
        assert!(out.contains("[exit code: 0]"), "{command}");
        assert!(asked.is_empty(), "{asked:?}");
        out
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn confined_agents_use_the_users_git_access() {
    if let Err(e) = agent_sandbox::support() {
        assert!(std::env::var_os("MTRXAI_TEST_REQUIRE_SANDBOX").is_none(), "{e}");
        println!("skipped: {e}");
        return;
    }
    let helper = env!("CARGO_BIN_EXE_agent-helper");
    #[cfg(windows)]
    agent_sandbox::set_helper(helper);
    git_access::set_helper_program(helper.into());

    let tmp = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("mtrxai-agent-git-{}", uuid::Uuid::new_v4()));
    let tmp = std::path::PathBuf::from(peer::agent_harness::runtime::plain_path(&tmp.to_string_lossy()));
    let (data, project, private, repos, bin) =
        (tmp.join("data"), tmp.join("project"), tmp.join("private"), tmp.join("repos"), tmp.join("bin"));
    for d in [&data, &project, &private, &repos, &bin] {
        std::fs::create_dir_all(d).unwrap();
    }

    // The user's Git: signed in through a credential helper, with a secret in the settings as well.
    let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let gitconfig = private.join("gitconfig");
    std::fs::write(
        &gitconfig,
        format!(
            "[user]\n\tname = Ada\n\temail = ada@example.com\n[init]\n\tdefaultBranch = main\n[http]\n\textraHeader = X-Key: {TOKEN}\n\
[commit]\n\tgpgsign = true\n[credential]\n\thelper =\n\thelper = store --file='{}'\n",
            slashes(&private.join("credentials"))
        ),
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &gitconfig);
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    std::env::set_var("TEST_GIT_ROOT", &repos);

    // An SSH "server", and repositories with one commit.
    let ssh = bin.join(format!("ssh{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(helper, &ssh).unwrap();
    let path_var = std::env::var_os("PATH").unwrap();
    std::env::set_var("PATH", std::env::join_paths([bin.clone()].into_iter().chain(std::env::split_paths(&path_var))).unwrap());
    let seed = tmp.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&seed, &["init", "-q"]);
    std::fs::write(seed.join("readme.txt"), "hello\n").unwrap();
    // Larger than what is on its way at one time.
    let noise: Vec<u8> = (0..12_000_000u64).map(|i| (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 37) as u8).collect();
    std::fs::write(seed.join("noise.bin"), noise).unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["-c", "commit.gpgsign=false", "commit", "-qm", "first"]);
    for r in ["app", "public", "other"] {
        let to = repos.join(format!("me/{r}.git"));
        git(&seed, &["clone", "-q", "--bare", ".", &to.to_string_lossy()]);
        git(&to, &["config", "http.receivepack", "true"]);
    }

    certificates(&tmp);
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut server = std::process::Command::new(python)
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

    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    std::fs::write(data.join("agent_harness.json"), json!({"docker_bin": "/nonexistent/docker"}).to_string()).unwrap();

    let llm = MockServer::start().await;
    let script = Script::default();
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(common::ollama_tags_response()))
        .mount(&llm)
        .await;
    Mock::given(method("POST")).and(path("/v1/chat/completions")).respond_with(script.clone()).mount(&llm).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state(&llm.uri(), port);
    {
        let cfg = state.client_config.read().await.clone();
        state.llm_registry.inner.sync_from_config(&cfg).await.unwrap();
        let catalog = state.llm_registry.inner.rebuild_catalog(peer::ollama_client::gpu_probe_mode()).await.unwrap();
        let mut app = state.shared_state.lock().await;
        app.local_models = catalog.model_names.clone();
        app.local_models_full = catalog.models.clone();
    }
    let routes = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let h = harness(&state);
    // Even a session that runs without asking.
    let new = json!({"model": "llama3", "approval_mode": "auto", "mounts": [project.display().to_string()]});
    let meta = h.create_session(serde_json::from_value(new).unwrap(), None).await.unwrap();
    let agent = Agent { h: h.clone(), base: format!("http://127.0.0.1:{port}/api/client/agent"), id: meta.id, script };

    // Public repositories need nothing from the user, also when they moved.
    agent.ok(&format!("git clone -q https://{host}/me/public.git && cat public/readme.txt && cmp public/noise.bin public/noise.bin")).await;
    agent.ok(&format!("git clone -q https://{host}/me/moved.git && cat moved/readme.txt")).await;

    // A private one is refused, then allowed.
    let clone = format!("git clone -q https://{host}/me/app.git");
    let (out, asked) = agent.run(&clone, false).await;
    assert!(!out.contains("[exit code: 0]") && out.contains("declined"));
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["changes"][0]["to"], format!("{host}/me/app"));
    assert_eq!(asked[0]["owner_only"], true);
    let (out, asked) = agent.run(&clone, true).await;
    assert!(!out.contains("[exit code: 0]") && out.contains("Run the git command again"));
    assert_eq!(asked.len(), 1);
    agent.ok(&clone).await;

    // Work as usual, as the user.
    agent.ok("cd app && git switch -qc work && echo more >> readme.txt && git commit -qam second && git push -q -u origin work").await;
    assert_eq!(git(&repos.join("me/app.git"), &["log", "-1", "--format=%an %s", "work"]), "Ada second");
    // A push too large for one request.
    agent.ok("cd app && cat noise.bin readme.txt > copy.bin && git add . && git commit -qm third && git push -q && git pull -q").await;
    assert_eq!(git(&repos.join("me/app.git"), &["log", "-1", "--format=%s", "work"]), "third");

    // SSH, with the user's keys on the outside.
    let clone = "git clone -q git@git.example.com:me/other.git";
    let (out, asked) = agent.run(clone, true).await;
    assert!(out.contains("Run the git command again") && asked[0]["changes"][0]["to"] == "git.example.com/me/other");
    agent.ok(clone).await;
    agent.ok("cd other && cat noise.bin readme.txt > copy.bin && git add . && git commit -qm by-ssh && git push -q origin HEAD:refs/heads/work").await;
    assert_eq!(git(&repos.join("me/other.git"), &["log", "-1", "--format=%s", "work"]), "by-ssh");
    let log = std::fs::read_to_string(repos.join("ssh.log")).unwrap();
    assert!(log.contains("BatchMode=yes") && log.ends_with("--\ngit@git.example.com\ngit-receive-pack 'me/other.git'"), "{log}");

    // One approval opens one repository.
    let (out, asked) = agent.run(&format!("git clone -q https://{host}/me/other.git other2"), false).await;
    assert!(!out.contains("[exit code: 0]") && asked.len() == 1);

    // Nothing leads to the login.
    let (out, _) = agent.run("if env | grep -q s3cret; then echo leaked; fi; git config --list; cat \"$MTRXAI_GIT_DIR\"/down/gitconfig", false).await;
    assert!(out.contains("Ada") && !out.contains("leaked") && !out.to_lowercase().contains("extraheader"));
    let secrets = slashes(&private);
    let (out, _) = agent.run(&format!("cat {secrets}/credentials || cat {secrets}/gitconfig"), false).await;
    assert!(!out.contains("[exit code: 0]"));
    let (out, _) = agent.run("echo x > \"$MTRXAI_GIT_DIR\"/down/gitconfig || echo refused", false).await;
    assert!(out.contains("refused"));
    let (out, _) = agent.run(&format!("printf 'protocol=https\\nhost={host}\\n\\n' | git credential fill"), false).await;
    assert!(!out.contains("[exit code: 0]"));
    assert!(std::fs::read_dir(data.join("agent_git")).unwrap().next().is_none(), "tunnels are removed");

    // Without the protection, for this session alone.
    let url = format!("{}/sessions/{}/protection", agent.base, agent.id);
    let off = reqwest::Client::new().put(&url).json(&json!({"protected": false})).send().await.unwrap();
    assert!(off.status().is_success(), "{}", off.text().await.unwrap());
    agent.ok(&format!("cat {secrets}/credentials > /dev/null")).await;
    let other = json!({"model": "llama3", "approval_mode": "auto", "mounts": [project.display().to_string()]});
    let other = h.create_session(serde_json::from_value(other).unwrap(), None).await.unwrap();
    let agent = Agent { id: other.id, ..agent };
    let (out, _) = agent.run(&format!("cat {secrets}/credentials > /dev/null"), false).await;
    assert!(!out.contains("[exit code: 0]"));
    let phone = json!({"model": "llama3", "execution": "host", "unprotected": true});
    let mut cfg = h.config.read().await.clone();
    cfg.allow_host_for_remote = true;
    h.save_config(cfg).await.unwrap();
    assert!(h.create_session(serde_json::from_value(phone).unwrap(), Some("phone".into())).await.is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}
