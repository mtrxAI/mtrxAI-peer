//! Agents on a device without containers (the Android app): sessions run on the device whatever was
//! asked for, and only inside the agents' own folder.
//!
//! With `toybox` and `mksh` installed the tools run on the same command-line tools Android ships;
//! otherwise the system `sh` is used.

#![cfg(unix)]

mod common;

use common::test_app_state;
use peer::agent_harness::{harness, tools};
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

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

/// `PATH` folder with only the tools Android has (toybox applets and awk). Returns its shell.
fn android_tools(dir: &Path) -> Option<PathBuf> {
    let toybox = Path::new("/usr/bin/toybox");
    let mksh = ["/bin/mksh", "/usr/bin/mksh"].iter().map(Path::new).find(|p| p.is_file())?;
    let awk = ["/usr/bin/original-awk", "/usr/bin/awk"].iter().map(Path::new).find(|p| p.is_file())?;
    if !toybox.is_file() {
        return None;
    }
    std::fs::create_dir_all(dir).unwrap();
    let applets = std::process::Command::new(toybox).output().ok()?;
    for name in String::from_utf8_lossy(&applets.stdout).split_whitespace() {
        let _ = std::os::unix::fs::symlink(toybox, dir.join(name));
    }
    for (name, target) in [("sh", mksh), ("awk", awk)] {
        let _ = std::fs::remove_file(dir.join(name));
        std::os::unix::fs::symlink(target, dir.join(name)).unwrap();
    }
    Some(dir.join("sh"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_run_on_the_device_in_their_own_folder() {
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-device-{}", uuid::Uuid::new_v4()));
    let data = tmp.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    std::env::set_var("MTRXAI_AGENT_CONTAINERS", "off");
    let mut cfg = json!({"default_model": "llama3", "allowed_mount_roots": ["/usr"]});
    if let Some(sh) = android_tools(&tmp.join("bin")) {
        println!("using Android-like tools");
        std::env::set_var("PATH", tmp.join("bin"));
        cfg["host_shell"] = json!(sh);
    }
    std::fs::write(data.join("agent_harness.json"), cfg.to_string()).unwrap();

    let server = MockServer::start().await;
    Mock::given(path("/page"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html><body><p>Hello page</p></body></html>"))
        .mount(&server)
        .await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state(&server.uri(), port);
    let app = peer::agent_harness::api::router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}/api/client/agent");
    let http = reqwest::Client::new();

    let info: Value = http.get(format!("{base}/info")).send().await.unwrap().json().await.unwrap();
    let root = std::fs::canonicalize(data.join("agent_workspaces")).unwrap();
    assert_eq!(info["execution"]["container_supported"], false, "{info}");
    assert_eq!(info["execution"]["default"], "host", "{info}");
    assert_eq!(info["execution"]["host_available"], true, "{info}");
    assert_eq!(info["execution"]["workspace_root"], json!(root), "{info}");
    assert_eq!(info["allowed_mount_roots"], json!([root]), "{info}");

    // A project saved with a container still works, and its folder is created.
    let app_dir = root.join("my-app");
    let created: Value = http
        .post(format!("{base}/sessions"))
        .json(&json!({"execution": "container", "network": "none", "mounts": [{"host": app_dir}, {"host": "notes", "mode": "ro"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created["session"]["execution"], "host", "{created}");
    assert_eq!(created["session"]["network"], "host", "{created}");
    assert!(app_dir.is_dir() && root.join("notes").is_dir());

    // Nothing outside the agents' folder can be chosen, not even a configured desktop root.
    for bad in ["/usr/share", "../"] {
        let r = http
            .post(format!("{base}/sessions"))
            .json(&json!({"mounts": [{"host": bad}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{bad}");
    }

    let h = harness(&state);
    let meta = h.list_sessions().await.pop().unwrap();
    let spec = h.sandbox_spec(&meta).await.unwrap();
    peer::agent_harness::sandbox::ensure_running(&spec).await.unwrap();
    let run = |name: &'static str, args: Value| {
        let spec = spec.clone();
        async move { tools::execute(&spec, name, &args, 20).await }
    };

    let o = run("write_file", json!({"path": "src/a.txt", "content": "hello old world\n"})).await;
    assert!(o.ok, "{o:?}");
    let o = run("edit_file", json!({"path": "src/a.txt", "old_string": "old", "new_string": "new"})).await;
    assert!(o.ok, "{o:?}");
    let o = run("read_file", json!({"path": "src/a.txt"})).await;
    assert!(o.ok && o.output.contains("hello new world"), "{o:?}");
    let o = run("list_dir", json!({})).await;
    assert!(o.ok && o.output.contains("src"), "{o:?}");
    let o = run("find_files", json!({"pattern": "*.txt"})).await;
    assert!(o.output.contains("src/a.txt"), "{o:?}");
    let o = run("grep", json!({"pattern": "new w", "include": "*.txt"})).await;
    assert!(o.ok && o.output.contains("a.txt:1:hello new world"), "{o:?}");
    // Heredocs need a writable temp folder.
    let o = run("bash", json!({"command": "pwd; echo $HOME; cat <<E\nfrom heredoc\nE"})).await;
    assert!(o.ok && o.output.contains("from heredoc"), "{o:?}");
    assert!(o.output.contains(&*app_dir.to_string_lossy()), "{o:?}");
    let o = run("web_fetch", json!({"url": format!("{}/page", server.uri())})).await;
    assert!(o.ok && o.output == "Hello page", "{o:?}");

    // The app's settings hold pairing secrets.
    let o = run("read_file", json!({"path": "../../agent_harness.json"})).await;
    assert!(!o.ok && o.output.contains("outside"), "{o:?}");
    let o = run("grep", json!({"pattern": "llama3", "path": data})).await;
    assert!(!o.ok, "{o:?}");
    let o = run("write_file", json!({"path": root.join("notes/x.md"), "content": "x"})).await;
    assert!(!o.ok && o.output.contains("read-only"), "{o:?}");

    // Deleting the session keeps the folder.
    h.delete(&meta.id).await.unwrap();
    assert!(app_dir.join("src/a.txt").is_file());
    let _ = std::fs::remove_dir_all(&tmp);
}
