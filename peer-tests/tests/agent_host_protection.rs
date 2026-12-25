//! Agents running directly on the computer are confined: they work in their folders, but reach
//! neither the peer's data nor its API, where they could approve their own requests.

#![cfg(target_os = "linux")]

mod common;

use common::test_app_state;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::{proxy_router, ProxyState};
use peer::agent_harness::{harness, runtime::ExecutionMode, sandbox, AgentHarness};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};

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

async fn run(h: &AgentHarness, id: &str, script: &str) -> (bool, String) {
    let meta = h.get(id).await.unwrap().meta().await;
    let spec = h.sandbox_spec(&meta).await.unwrap();
    sandbox::ensure_running(&spec).await.unwrap();
    let out = sandbox::exec_script(&spec, script, &[], None, Duration::from_secs(20)).await.unwrap();
    println!("$ {script}\n{}{}", out.stdout, out.stderr);
    (out.success(), out.stdout.trim().to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_sessions_cannot_reach_the_peer() {
    if let Err(e) = agent_sandbox::support() {
        println!("skipped: {e}");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("mtrxai-agent-protect-{}", uuid::Uuid::new_v4()));
    let (data, project, documents) = (tmp.join("data"), tmp.join("projects/app"), tmp.join("documents"));
    for d in [&data, &project, &documents] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(documents.join("diary.txt"), "private").unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    std::env::set_var("MTRXAI_AGENT_LINK_PORT", "0");
    // No container engine, and nothing set by the user.
    std::fs::write(data.join("agent_harness.json"), json!({"docker_bin": "/nonexistent/docker"}).to_string()).unwrap();

    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = proxy_state("http://127.0.0.1:9", port);
    let app = peer::agent_harness::api::router(state.clone()).merge(proxy_router(state.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://127.0.0.1:{port}/api/client/agent");
    let info: Value = reqwest::get(format!("{base}/info")).await.unwrap().json().await.unwrap();
    // Works out of the box: without Docker the default is this computer, protected.
    assert_eq!(info["execution"]["default"], "host", "{info}");
    assert!(info["execution"]["host_protection"]["name"].is_string(), "{info}");

    let h = harness(&state);
    let create = |body: Value| h.create_session(serde_json::from_value(body).unwrap(), None);
    let meta = create(json!({"model": "llama3", "mounts": [project.display().to_string()]})).await.unwrap();
    assert_eq!(meta.execution, ExecutionMode::Host);
    let id = meta.id.as_str();

    // Its own work goes on as usual.
    let (ok, out) = run(&h, id, "echo hi > a.txt && cat a.txt && sh -c 'echo child'").await;
    assert!(ok);
    assert_eq!(out, "hi\nchild");
    assert!(project.join("a.txt").is_file());

    // The API answers on this computer, but not to the agent.
    let get = "import sys,urllib.request; print(urllib.request.urlopen(sys.argv[1], timeout=5).status)";
    let url = format!("{base}/sessions");
    let outside = std::process::Command::new("python3").env("NO_PROXY", "*").args(["-c", get, &url]).output();
    if outside.is_ok_and(|o| o.status.success()) {
        for host in ["127.0.0.1", "0.0.0.0", "localhost"] {
            let url = url.replace("127.0.0.1", host);
            assert!(!run(&h, id, &format!("NO_PROXY='*' python3 -c '{get}' {url}")).await.0, "{url}");
        }
    }

    // Nor are the peer's files or the user's.
    let d = data.display();
    for script in [
        format!("cat {d}/agent_harness.json"),
        format!("echo '{{\"protect_computer\":false}}' > {d}/agent_harness.json"),
        format!("cat {d}/agent_sessions/{id}.json"),
        format!("touch {d}/client_config.json"),
        format!("cat {}/diary.txt", documents.display()),
        "cat /proc/$PPID/environ".to_string(),
    ] {
        let (ok, out) = run(&h, id, &script).await;
        assert!(!ok && out.is_empty(), "{script}");
    }

    // A session without a folder works in its scratch folder, inside the data folder.
    let scratch = create(json!({"model": "llama3"})).await.unwrap();
    assert!(run(&h, &scratch.id, "echo x > f && cat f").await.0);
    assert!(!run(&h, &scratch.id, &format!("ls {d}/agent_workspaces")).await.0);

    // Switched off by the user, commands have the user's access again.
    let mut cfg = h.config.read().await.clone();
    cfg.protect_computer = false;
    h.save_config(cfg).await.unwrap();
    assert_eq!(run(&h, id, &format!("cat {}/diary.txt", documents.display())).await.1, "private");

    let _ = std::fs::remove_dir_all(&tmp);
}
