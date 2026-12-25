//! Peers the lobby blocks for the whole network (for example a provider whose inference cell
//! was caught tampered with).
//!
//! Connected peers hear about a block at once (`PeerBanned` / `PeerUnbanned` on the lobby
//! WebSocket). Swarm peers may not keep that socket open, so every peer also polls
//! [`BLOCKED_PEERS_PATH`]. A blocked peer is refused in both directions: it is never picked
//! as a provider and its requests are not served.
//!
//! Lobby blocks are stored with source `system`; blocks the user set by hand (`local`) are
//! never changed here. The same poll fetches the official icell builds
//! ([`CELL_BUILDS_PATH`]) that provider cells are checked against.

use crate::tx_db::TxStore;
use mtrxai_protocol::cell_report::{
    BlockedPeersResponse, CellBuildsResponse, BAN_REASON_CELL_TAMPERED, BLOCKED_PEERS_PATH,
    CELL_BUILDS_PATH,
};
use std::collections::HashSet;
use std::time::Duration;

const SOURCE: &str = "system";
const POLL_EVERY: Duration = Duration::from_secs(300);

fn describe(reason: Option<&str>) -> String {
    match reason {
        Some(BAN_REASON_CELL_TAMPERED) => "blocked by lobby: tampered inference cell".to_string(),
        Some(r) if !r.is_empty() => format!("blocked by lobby: {r}"),
        _ => "banned by lobby".to_string(),
    }
}

/// Apply a lobby block, unless the user already blocked the peer by hand.
pub async fn apply_ban(tx_store: &TxStore, peer_id: &str, reason: Option<&str>) {
    if let Ok(list) = tx_store.list_blocked_peers().await {
        if list
            .iter()
            .any(|b| b.peer_id == peer_id && b.source != SOURCE)
        {
            return;
        }
    }
    if let Err(e) = tx_store
        .block_peer(peer_id, SOURCE, Some(&describe(reason)))
        .await
    {
        eprintln!("⚠️ Could not store the lobby block of {peer_id}: {e}");
    }
}

/// Lift a lobby block (an admin decided). Blocks set by hand stay. The cell is attested
/// again before it gets prompts, so a local quarantine is lifted too.
pub async fn apply_unban(tx_store: &TxStore, peer_id: &str) {
    if let Ok(list) = tx_store.list_blocked_peers().await {
        if list
            .iter()
            .any(|b| b.peer_id == peer_id && b.source == SOURCE)
        {
            let _ = tx_store.unblock_peer(peer_id).await;
        }
    }
    crate::cell_attest::release(peer_id);
}

/// Make the local `system` blocks match the lobby's list.
pub async fn sync(tx_store: &TxStore, listed: &BlockedPeersResponse) {
    let wanted: HashSet<&str> = listed.peers.iter().map(|p| p.peer_id.as_str()).collect();
    let current = tx_store.list_blocked_peers().await.unwrap_or_default();
    for b in current.iter().filter(|b| b.source == SOURCE) {
        if !wanted.contains(b.peer_id.as_str()) {
            let _ = tx_store.unblock_peer(&b.peer_id).await;
        }
    }
    for p in &listed.peers {
        if !current.iter().any(|b| b.peer_id == p.peer_id) {
            apply_ban(tx_store, &p.peer_id, p.reason.as_deref()).await;
        }
    }
}

/// Poll the lobby's list of blocked peers for as long as the process runs.
pub fn spawn_poller(http: reqwest::Client, lobby_host: String, tx_store: std::sync::Arc<TxStore>) {
    if lobby_host.trim().is_empty() {
        return;
    }
    tokio::spawn(async move {
        let url = crate::lobby_url::lobby_api_url(&lobby_host, BLOCKED_PEERS_PATH);
        let builds_url = crate::lobby_url::lobby_api_url(&lobby_host, CELL_BUILDS_PATH);
        loop {
            if let Ok(resp) = http.get(&builds_url).send().await {
                if resp.status().is_success() {
                    match resp.json::<CellBuildsResponse>().await {
                        Ok(list) => crate::cell_attest::set_official_builds(list),
                        Err(e) => {
                            eprintln!("⚠️ Unreadable official icell builds from the lobby: {e}")
                        }
                    }
                }
            }
            match http.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<BlockedPeersResponse>().await {
                        Ok(list) => sync(&tx_store, &list).await,
                        Err(e) => eprintln!("⚠️ Unreadable blocked-peer list from the lobby: {e}"),
                    }
                }
                // Older lobbies do not have the list: nothing to sync.
                Ok(_) | Err(_) => {}
            }
            tokio::time::sleep(POLL_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtrxai_protocol::cell_report::BlockedPeer;

    fn listed(ids: &[&str]) -> BlockedPeersResponse {
        BlockedPeersResponse {
            peers: ids
                .iter()
                .map(|id| BlockedPeer {
                    peer_id: id.to_string(),
                    reason: Some(BAN_REASON_CELL_TAMPERED.into()),
                    since: 0,
                })
                .collect(),
        }
    }

    #[tokio::test]
    async fn sync_follows_the_lobby_and_keeps_manual_blocks() {
        let store = TxStore::open_in_memory().unwrap();
        store
            .block_peer("mine", "local", Some("spam"))
            .await
            .unwrap();

        sync(&store, &listed(&["bad", "mine"])).await;
        assert!(store.is_peer_blocked("bad").await.unwrap());
        let mine = store.list_blocked_peers().await.unwrap();
        assert!(mine
            .iter()
            .any(|b| b.peer_id == "mine" && b.source == "local"));

        // Unblocked by an admin: the lobby block goes, the user's own stays.
        sync(&store, &listed(&[])).await;
        assert!(!store.is_peer_blocked("bad").await.unwrap());
        assert!(store.is_peer_blocked("mine").await.unwrap());

        apply_ban(&store, "bad", Some(BAN_REASON_CELL_TAMPERED)).await;
        apply_unban(&store, "mine").await;
        assert!(store.is_peer_blocked("bad").await.unwrap());
        assert!(store.is_peer_blocked("mine").await.unwrap());
    }
}
