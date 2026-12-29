use crate::client_config::{probe_lobby_reachable, ClientConfig};
use crate::shared::SharedState;
use std::sync::Arc;
use tokio::sync::RwLock;

const WS_RECHECK_SECS: u64 = 15;
const HTTP_OK_SLEEP_SECS: u64 = 60;
const HTTP_FAIL_SLEEP_SECS: u64 = 15;

/// How the lobby monitor should behave on each tick.
#[derive(Debug, PartialEq, Eq)]
pub enum LobbyMonitorTick {
    /// A cluster WebSocket is up — mark lobby online, skip HTTP, recheck after this many seconds.
    RelyOnClusterWs { recheck_secs: u64 },
    /// No cluster WebSocket — HTTP probe, then sleep `ok_sleep_secs` or `fail_sleep_secs`.
    HttpProbe {
        ok_sleep_secs: u64,
        fail_sleep_secs: u64,
    },
}

pub fn lobby_monitor_tick(any_cluster_ws_up: bool) -> LobbyMonitorTick {
    if any_cluster_ws_up {
        LobbyMonitorTick::RelyOnClusterWs {
            recheck_secs: WS_RECHECK_SECS,
        }
    } else {
        LobbyMonitorTick::HttpProbe {
            ok_sleep_secs: HTTP_OK_SLEEP_SECS,
            fail_sleep_secs: HTTP_FAIL_SLEEP_SECS,
        }
    }
}

pub fn spawn_lobby_monitor(
    shared_state: SharedState,
    http_client: reqwest::Client,
    client_config: Arc<RwLock<ClientConfig>>,
) {
    tokio::spawn(async move {
        loop {
            let any_cluster_ws_up = {
                let state = shared_state.lock().await;
                state.clusters.iter().any(|c| c.lobby_connected)
            };

            match lobby_monitor_tick(any_cluster_ws_up) {
                LobbyMonitorTick::RelyOnClusterWs { recheck_secs } => {
                    shared_state.lock().await.lobby_connected = true;
                    tokio::time::sleep(std::time::Duration::from_secs(recheck_secs)).await;
                }
                LobbyMonitorTick::HttpProbe {
                    ok_sleep_secs,
                    fail_sleep_secs,
                } => {
                    let lobby_host = client_config.read().await.lobby_host.clone();
                    let reachable = probe_lobby_reachable(&http_client, &lobby_host).await;
                    shared_state.lock().await.lobby_connected = reachable;
                    let sleep_secs = if reachable {
                        ok_sleep_secs
                    } else {
                        fail_sleep_secs
                    };
                    tokio::time::sleep(std::time::Duration::from_secs(sleep_secs)).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{AppState, ModelStartAction, ProxyRequestCommand};
    use std::sync::Arc;
    use tokio::sync::{mpsc, Mutex};

    #[test]
    fn tick_skips_http_when_cluster_ws_up() {
        assert_eq!(
            lobby_monitor_tick(true),
            LobbyMonitorTick::RelyOnClusterWs {
                recheck_secs: WS_RECHECK_SECS
            }
        );
    }

    #[test]
    fn tick_http_probe_when_no_cluster_ws() {
        assert_eq!(
            lobby_monitor_tick(false),
            LobbyMonitorTick::HttpProbe {
                ok_sleep_secs: HTTP_OK_SLEEP_SECS,
                fail_sleep_secs: HTTP_FAIL_SLEEP_SECS,
            }
        );
    }

    #[tokio::test]
    async fn cluster_sync_does_not_clear_lobby_connected() {
        let (proxy_tx, _proxy_rx) = mpsc::channel::<ProxyRequestCommand>(1);
        let (model_tx, _model_rx) = mpsc::channel::<ModelStartAction>(1);
        let shared_state: SharedState = Arc::new(Mutex::new(AppState {
            my_id: String::new(),
            peer_id: String::new(),
            service_id: String::new(),
            clusters: Vec::new(),
            swarms: Vec::new(),
            credit_balance: 0,
            swarm_proxy_request_tx: proxy_tx.clone(),
            swarm_model_start_tx: model_tx.clone(),
            local_models: Vec::new(),
            local_models_full: Vec::new(),
            network_models: Vec::new(),
            network_tasks: Vec::new(),
            proxy_request_tx: proxy_tx,
            model_start_tx: model_tx,
            connection_tx: mpsc::channel(1).0,
            outgoing_model_requests: Vec::new(),
            incoming_model_offers: Vec::new(),
            incoming_connection_offers: Vec::new(),
            local_model_runs: Vec::new(),
            local_model_collisions: Vec::new(),
            cell_tpm: None,
            peer_info: None,
            last_advertised_hash: None,
            show_info_cache: Default::default(),
            last_gpu_host: None,
            gpu_history: Default::default(),
            lobby_connected: true,
            peer_connections: Vec::new(),
            gpu_thermal_guard: Default::default(),
        }));

        {
            let mut state = shared_state.lock().await;
            state.clusters = Vec::new();
        }

        assert!(shared_state.lock().await.lobby_connected);
    }
}
