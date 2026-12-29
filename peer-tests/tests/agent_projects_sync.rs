//! A project made on the computer shows on the paired phone at once, before it has any session, and
//! the other way round. Computer and phone are separate processes on the device link; no Docker needed.

use serde_json::{json, Value};
use std::io::BufRead;
use std::time::Duration;

struct Node {
    child: std::process::Child,
    base: String,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_node(dir: &std::path::Path, name: &str) -> Node {
    let data = dir.join(name);
    std::fs::create_dir_all(&data).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agent_link_node"))
        .env("MTRXAI_AGENT_DATA_DIR", &data)
        .env("MTRXAI_CONFIG_PATH", data.join("client_config.json"))
        .env("MTRXAI_AGENT_LINK_PORT", "0")
        .env_remove("MTRXAI_AGENT_LINK_RELAYS")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let port = loop {
        let line = lines.next().expect("helper exited").unwrap();
        if let Some(p) = line.strip_prefix("READY ") {
            break p.trim().to_string();
        }
    };
    std::thread::spawn(move || for _ in lines {});
    Node { child, base: format!("http://127.0.0.1:{port}") }
}

struct Pair {
    http: reqwest::Client,
    desk: Node,
    phone: Node,
    remote: String,
}

impl Pair {
    async fn send(&self, method: &str, url: String, body: Value) -> (u16, Value) {
        let mut req = self.http.request(method.parse().unwrap(), url);
        if !body.is_null() {
            req = req.json(&body);
        }
        let res = req.send().await.unwrap();
        (res.status().as_u16(), res.json().await.unwrap_or(Value::Null))
    }

    /// From the dashboard of the computer.
    async fn on_desk(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        self.send(method, format!("{}/api/client/agent/{path}", self.desk.base), body).await
    }

    /// From the phone, over the device link.
    async fn from_phone(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let call = json!({"method": method, "path": format!("/api/client/agent/{path}"), "body": body});
        self.send("POST", format!("{}/api/client/agent/remotes/{}/call", self.phone.base, self.remote), call).await
    }
}

async fn pair(dir: &std::path::Path) -> Pair {
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(60)).build().unwrap();
    let mut p = Pair { http, desk: spawn_node(dir, "desk"), phone: spawn_node(dir, "phone"), remote: String::new() };
    let mut code = Value::Null;
    for _ in 0..100 {
        code = p.on_desk("POST", "pairing", json!({})).await.1["code"].clone();
        if code.is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (_, v) = p.send("POST", format!("{}/api/client/agent/remotes", p.phone.base), json!({"code": code})).await;
    assert!(v["warning"].is_null(), "{v}");
    let (_, v) = p.send("GET", format!("{}/api/client/agent/remotes", p.phone.base), Value::Null).await;
    p.remote = v["remotes"][0]["remote_id"].as_str().unwrap_or_else(|| panic!("{v}")).to_string();
    p
}

#[tokio::test(flavor = "multi_thread")]
async fn computer_and_phone_show_the_same_projects() {
    let dir = std::env::temp_dir().join(format!("mtrxai-projects-sync-{}", uuid::Uuid::new_v4()));
    let (shared, private) = (dir.join("shared"), dir.join("private"));
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    let mut p = pair(&dir).await;
    let (s, v) = p.on_desk("PUT", "config", json!({"allowed_mount_roots": [&shared], "default_model": "m"})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(p.from_phone("GET", "info", Value::Null).await.1["projects"], true);

    // Made on the computer: on the phone with its settings, before any session exists.
    let website = json!({
        "name": "Website", "network": "none", "approval_mode": "auto", "model": "m",
        "mounts": [{"host": &shared, "container": "/workspace", "mode": "rw"}],
        "ports": [{"inside": 3000, "outside": null, "protocol": "tcp"}],
    });
    let (s, v) = p.on_desk("PUT", "projects/p1", website.clone()).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = p.from_phone("GET", "projects", Value::Null).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["projects"].as_array().unwrap().len(), 1, "{v}");
    for (k, want) in website.as_object().unwrap() {
        assert_eq!(&v["projects"][0][k], want, "{k}");
    }

    // Its first session, started on the computer, is in the project on the phone too.
    let (s, v) = p
        .on_desk("POST", "sessions", json!({"project": "p1", "execution": "container", "mounts": website["mounts"], "network": "none"}))
        .await;
    assert_eq!(s, 200, "{v}");
    let session = v["session"]["id"].as_str().unwrap().to_string();
    let (_, v) = p.from_phone("GET", "sessions", Value::Null).await;
    assert_eq!(v["sessions"][0]["project"], "p1", "{v}");

    // The phone renames it; the container's settings stay those of the computer.
    let mut renamed = website.clone();
    renamed["name"] = json!("Shop");
    renamed["network"] = json!("bridge");
    let (s, v) = p.from_phone("PUT", "projects/p1", renamed).await;
    assert_eq!(s, 200, "{v}");
    let (_, v) = p.on_desk("GET", "projects", Value::Null).await;
    assert_eq!((&v["projects"][0]["name"], &v["projects"][0]["network"]), (&json!("Shop"), &json!("none")));

    // Made on the phone, only with folders it may use.
    let (s, v) = p.from_phone("PUT", "projects/p2", json!({"name": "Secret", "mounts": [{"host": &private, "mode": "rw"}]})).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = p.from_phone("PUT", "projects/p2", json!({"name": "Phone", "mounts": [{"host": &shared, "mode": "ro"}]})).await;
    assert_eq!(s, 200, "{v}");

    // Moved from the phone, and still there after the computer's peer restarts.
    let (s, v) = p.from_phone("PUT", &format!("sessions/{session}/project"), json!({"project": "p2"})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(p.on_desk("PUT", &format!("sessions/{session}/project"), json!({"project": "gone"})).await.0, 400);
    p.desk = {
        drop(std::mem::replace(&mut p.desk, spawn_node(&dir, "unused")));
        spawn_node(&dir, "desk")
    };
    let (_, v) = p.on_desk("GET", "projects", Value::Null).await;
    assert_eq!(v["projects"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(v["sessions"][&session], "p2", "{v}");

    // Deleting a project keeps its sessions.
    let (_, v) = p.on_desk("DELETE", "projects/p2", Value::Null).await;
    assert_eq!((v["projects"].as_array().unwrap().len(), &v["sessions"]), (1, &json!({})), "{v}");
    assert_eq!(p.on_desk("GET", &format!("sessions/{session}"), Value::Null).await.0, 200);
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}
