//! Keeping the computer awake while a paired phone uses it: signed calls of the phone reach the real
//! sleep lock, which talks to stand-ins for the desktop session and systemd-logind on a private
//! D-Bus daemon. Skipped where `dbus-daemon` is not installed.

#![cfg(target_os = "linux")]

mod common;

use common::test_app_state;
use peer::agent_harness::keep_awake::{KeepAwakeConfig, KeepAwakeMode};
use peer::agent_harness::remote::{handle_control, ControlEnvelope, Transport};
use peer::agent_harness::{api, harness};
use peer::client_config::ClientConfig;
use peer::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use zbus::message::Header;
use zbus::zvariant::OwnedFd;

const PHONE_SECRET: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

struct Bus {
    daemon: Child,
    address: String,
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn start_bus() -> Option<Bus> {
    let mut daemon = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
    Some(Bus { daemon, address: address.trim().to_string() })
}

/// `(D-Bus sender, flags)` of every request.
#[derive(Clone, Default)]
struct Desktop(Arc<StdMutex<Vec<(String, u32)>>>);

#[zbus::interface(name = "org.gnome.SessionManager")]
impl Desktop {
    fn inhibit(&self, app: &str, _window: u32, reason: &str, flags: u32, #[zbus(header)] h: Header<'_>) -> u32 {
        assert!(app == "mtrxAI" && !reason.is_empty());
        self.0.lock().unwrap().push((h.sender().unwrap().to_string(), flags));
        1
    }
}

/// What was blocked, and our end of the descriptor handed out.
#[derive(Clone, Default)]
struct Logind(Arc<StdMutex<Vec<(String, UnixStream)>>>);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
        assert_eq!(mode, "block");
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        self.0.lock().unwrap().push((what.to_string(), ours));
        std::os::fd::OwnedFd::from(theirs).into()
    }
}

fn proxy_state(port: u16) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let client_config =
        ClientConfig { setup_complete: true, peer_id: Some("desk-peer".to_string()), ..Default::default() };
    ProxyState::new(
        Arc::new(Mutex::new(test_app_state(proxy_cmd_tx))),
        Arc::new(RwLock::new(client_config.clone())),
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

/// A signed call of the paired phone.
async fn phone(state: &ProxyState, method: &str, path: &str, body: Option<Value>) -> (u64, Value) {
    let mut call = ControlEnvelope {
        v: 1,
        device_id: Some("phone-1".into()),
        ts: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        nonce: uuid::Uuid::new_v4().to_string(),
        method: method.into(),
        path: format!("/api/client/agent{path}"),
        body: body.map(|b| b.to_string()).unwrap_or_default(),
        sig: None,
        ceiling: None,
    };
    call.sign(PHONE_SECRET);
    let text = handle_control(state, &call, Transport::DeviceLink { peer: "phone-link".into() }).await;
    let v: Value = serde_json::from_str(&text).unwrap();
    (v["status"].as_u64().unwrap(), v["body"].clone())
}

async fn eventually(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    for _ in 0..100 {
        if ok().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn phone_keeps_the_computer_awake() {
    let (Some(session_bus), Some(system_bus)) = (start_bus(), start_bus()) else {
        eprintln!("dbus-daemon is not installed: skipped");
        return;
    };
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &session_bus.address);
    std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &system_bus.address);
    let data = std::env::temp_dir().join(format!("mtrxai-agent-awake-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("MTRXAI_AGENT_DATA_DIR", &data);
    std::env::set_var("MTRXAI_CONFIG_PATH", data.join("client_config.json"));
    let config = json!({"paired_devices": [{"device_id": "phone-1", "name": "My phone", "secret": PHONE_SECRET,
        "created_at": 1, "claimed": true, "link_peer_id": "phone-link"}]});
    std::fs::write(data.join("agent_harness.json"), config.to_string()).unwrap();

    let (desktop, logind) = (Desktop::default(), Logind::default());
    let session = zbus::connection::Builder::address(session_bus.address.as_str())
        .unwrap()
        .serve_at("/org/gnome/SessionManager", desktop.clone())
        .unwrap()
        .name("org.gnome.SessionManager")
        .unwrap()
        .build()
        .await
        .unwrap();
    let _system = zbus::connection::Builder::address(system_bus.address.as_str())
        .unwrap()
        .serve_at("/org/freedesktop/login1", logind.clone())
        .unwrap()
        .name("org.freedesktop.login1")
        .unwrap()
        .build()
        .await
        .unwrap();
    let dbus = zbus::fdo::DBusProxy::new(&session).await.unwrap();
    let connected = async |name: &str| dbus.name_has_owner(name.try_into().unwrap()).await.unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let state = proxy_state(listener.local_addr().unwrap().port());
    let routes = api::router(state.clone());
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let h = harness(&state);

    let st = h.update_keep_awake().await;
    assert!(!st.awake && st.reason.is_none(), "nothing needs the computer yet: {st:?}");

    // Any call of the phone is enough; the lock stops only the automatic suspend.
    assert_eq!(phone(&state, "GET", "/sessions", None).await.0, 200);
    eventually("the phone keeps the computer awake", async || h.update_keep_awake().await.awake).await;
    let (sender, flags) = desktop.0.lock().unwrap()[0].clone();
    assert_eq!(flags, 4);
    assert!(connected(&sender).await);
    let (_, v) = phone(&state, "GET", "/keep-awake", None).await;
    assert_eq!((v["awake"].as_bool(), v["reason"].as_str()), (Some(true), Some("device")), "{v}");

    // A longer time asked for from the phone, then let go: the lock is released and an app that
    // only refreshes does not take it again.
    let (_, v) = phone(&state, "POST", "/keep-awake", Some(json!({"minutes": 480}))).await;
    assert_eq!(v["reason"], "hold", "{v}");
    let (_, v) = phone(&state, "POST", "/keep-awake", Some(json!({"minutes": 0}))).await;
    assert_eq!(v["awake"], false, "{v}");
    eventually("the desktop sees the lock released", async || !connected(&sender).await).await;
    phone(&state, "GET", "/sessions", None).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!h.update_keep_awake().await.awake);
    assert_eq!(desktop.0.lock().unwrap().len(), 1, "one lock for all calls");

    // Without a desktop session, systemd-logind is asked.
    session.release_name("org.gnome.SessionManager").await.unwrap();
    let mut cfg = h.config.read().await.clone();
    cfg.keep_awake = KeepAwakeConfig { mode: KeepAwakeMode::Always, ..Default::default() };
    h.save_config(cfg.clone()).await.unwrap();
    let st = h.update_keep_awake().await;
    assert!(st.awake, "{st:?}");
    let (what, mut held) = logind.0.lock().unwrap().pop().unwrap();
    assert_eq!(what, "sleep:idle");
    let mut buf = [0u8; 1];
    assert_eq!(held.read(&mut buf).unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "still held");

    // Turned off on the computer: the phone cannot override it, nor change the setting.
    cfg.keep_awake.mode = KeepAwakeMode::Off;
    h.save_config(cfg).await.unwrap();
    assert!(!h.update_keep_awake().await.awake);
    eventually("logind sees the lock released", async || matches!(held.read(&mut buf), Ok(0))).await;
    assert_eq!(phone(&state, "POST", "/keep-awake", Some(json!({"minutes": 60}))).await.0, 400);
    assert_eq!(phone(&state, "PUT", "/config", Some(json!({"keep_awake": {"mode": "always"}}))).await.0, 403);

    let _ = std::fs::remove_dir_all(&data);
}
