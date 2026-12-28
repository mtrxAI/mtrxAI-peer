//! Test helper: a minimal "desktop" peer exposing the agent API and the device link, used by
//! `tests/agent_harness.rs` to exercise phone ↔ desktop control across two real processes.
//! Env: MTRXAI_AGENT_DATA_DIR, MTRXAI_CONFIG_PATH, MTRXAI_AGENT_LINK_PORT, TEST_LOBBY_HOST.

#[allow(dead_code)]
#[path = "../../tests/common/mod.rs"]
mod common;

use peer::client_config::ClientConfig;
use peer::llm_proxy::ProxyState;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};

#[tokio::main]
async fn main() {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let shared = Arc::new(Mutex::new(common::test_app_state(proxy_cmd_tx)));
    let cfg = ClientConfig {
        setup_complete: true,
        peer_id: Some("desktop-peer".into()),
        service_name: Some("Test desktop".into()),
        ..Default::default()
    };
    let (rt_tx, c_tx, s_tx) = common::test_notify_channels();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = ProxyState::new(
        shared,
        Arc::new(RwLock::new(cfg.clone())),
        std::env::var("TEST_LOBBY_HOST").unwrap_or_else(|_| "127.0.0.1:9".into()),
        port,
        "127.0.0.1".into(),
        rt_tx,
        c_tx,
        s_tx,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &cfg,
    );
    peer::agent_harness::link::spawn(state.clone());
    let app = peer::agent_harness::api::router(state);
    println!("READY {port}");
    axum::serve(listener, app).await.unwrap();
}
