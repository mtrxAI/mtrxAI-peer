//! Proof of who a swarm peer is, and whether it runs an official build.
//!
//! A swarm token only proves membership: any member could claim any peer id. So each peer signs
//! its lobby id together with its libp2p id, using the key it registered at the lobby. libp2p
//! authenticates the libp2p id of every connection, which makes the statement useless to
//! anyone else. The lobby tells which key belongs to a peer id and what that peer attested.

use mtrxai_attestation::peer_auth::{sign_peer_message, verify_peer_message};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_SKEW_SECS: u64 = 600;
/// How long a lobby answer is used before asking again.
const TTL: Duration = Duration::from_secs(300);
/// How long an answer survives when the lobby cannot be reached.
const STALE_TTL: Duration = Duration::from_secs(3600);
/// Unknown peers, and lobbies that did not answer, are not asked about again sooner than this.
const RETRY: Duration = Duration::from_secs(30);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_IDS: usize = 100;
const MAX_CACHED: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmIdentityProof {
    pub peer_id: String,
    pub libp2p_id: String,
    pub timestamp: u64,
    pub signature: String,
}

fn signed_bytes(namespace: &str, peer_id: &str, libp2p_id: &str, timestamp: u64) -> Vec<u8> {
    format!("mtrxai-swarm-identity-v1|{namespace}|{peer_id}|{libp2p_id}|{timestamp}").into_bytes()
}

fn unix_now() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

/// This peer's proof for the swarm with `namespace` (hash of the token).
pub async fn build(
    tx_store: &crate::tx_db::TxStore,
    namespace: &str,
    peer_id: &str,
    libp2p_id: &str,
) -> anyhow::Result<SwarmIdentityProof> {
    let store = tx_store.clone();
    let key = tokio::task::spawn_blocking(move || {
        crate::security::load_or_create_peer_signing_key(&store)
    })
    .await??;
    let timestamp = unix_now();
    let message = signed_bytes(namespace, peer_id, libp2p_id, timestamp);
    Ok(SwarmIdentityProof {
        peer_id: peer_id.to_string(),
        libp2p_id: libp2p_id.to_string(),
        timestamp,
        signature: sign_peer_message(&key, &message),
    })
}

#[derive(Debug, Clone)]
struct Known {
    /// `None`: the lobby does not know this peer.
    peer: Option<(String, u64)>,
    at: Instant,
}

#[derive(Default)]
struct Cache {
    peers: HashMap<String, Known>,
    lobby_failed_at: Option<Instant>,
}

/// What the lobby says about peers, shared by all swarms of this process.
pub struct Directory {
    url: String,
    http: reqwest::Client,
    cache: Mutex<Cache>,
}

#[derive(Deserialize)]
struct LobbyPeer {
    peer_id: String,
    public_key: String,
    attestation_flags: i64,
}

impl Directory {
    pub fn new(http: reqwest::Client, lobby_host: &str) -> Self {
        Self {
            url: crate::lobby_url::lobby_api_url(lobby_host, "/api/public/peers/attestation"),
            http,
            cache: Mutex::new(Cache::default()),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn known(&self, peer_id: &str) -> Option<(String, u64)> {
        let cache = self.cache();
        let known = cache.peers.get(peer_id)?;
        (known.at.elapsed() < STALE_TTL)
            .then(|| known.peer.clone())
            .flatten()
    }

    /// Attestation flags of a peer; 0 when the lobby has not vouched for it.
    pub fn flags(&self, peer_id: &str) -> u64 {
        self.known(peer_id).map_or(0, |(_, flags)| flags)
    }

    /// Ask the lobby about the peers whose answer is missing or old.
    pub async fn refresh<'a>(&self, peer_ids: impl IntoIterator<Item = &'a str>) {
        self.refresh_older_than(peer_ids, TTL).await;
    }

    async fn refresh_older_than<'a>(
        &self,
        peer_ids: impl IntoIterator<Item = &'a str>,
        max_age: Duration,
    ) {
        let wanted: Vec<String> = {
            let cache = self.cache();
            if cache.lobby_failed_at.is_some_and(|at| at.elapsed() < RETRY) {
                return;
            }
            peer_ids
                .into_iter()
                .filter(|id| uuid::Uuid::parse_str(id).is_ok())
                .filter(|id| {
                    cache.peers.get(*id).is_none_or(|k| {
                        k.at.elapsed() >= if k.peer.is_some() { max_age } else { RETRY }
                    })
                })
                .map(str::to_string)
                .collect()
        };
        for ids in wanted.chunks(MAX_IDS) {
            let answer = self.ask_lobby(ids).await;
            let mut cache = self.cache();
            match answer {
                Ok(list) => {
                    cache.lobby_failed_at = None;
                    if cache.peers.len() > MAX_CACHED {
                        cache.peers.retain(|_, k| k.at.elapsed() < TTL);
                    }
                    let mut found: HashMap<String, (String, u64)> = list
                        .into_iter()
                        .map(|p| {
                            let flags = p.attestation_flags.max(0) as u64;
                            (p.peer_id, (p.public_key, flags))
                        })
                        .collect();
                    for id in ids {
                        let peer = found.remove(id);
                        let at = Instant::now();
                        cache.peers.insert(id.clone(), Known { peer, at });
                    }
                }
                Err(e) => {
                    eprintln!("⚠️ Swarm peers' attestation could not be checked: {e}");
                    cache.lobby_failed_at = Some(Instant::now());
                    return;
                }
            }
        }
    }

    async fn ask_lobby(&self, ids: &[String]) -> Result<Vec<LobbyPeer>, String> {
        let resp = self
            .http
            .get(&self.url)
            .query(&[("ids", ids.join(","))])
            .timeout(LOOKUP_TIMEOUT)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("lobby answered {}", resp.status()));
        }
        resp.json().await.map_err(|e| e.to_string())
    }

    /// Check a proof received over the connection of `libp2p_id`. Returns the attestation
    /// flags of the peer it identifies.
    pub async fn verify(
        &self,
        proof: &SwarmIdentityProof,
        namespace: &str,
        libp2p_id: &str,
    ) -> Result<u64, String> {
        if proof.libp2p_id != libp2p_id {
            return Err("the peer identity belongs to another connection".into());
        }
        if proof.timestamp.abs_diff(unix_now()) > MAX_SKEW_SECS {
            return Err("the peer identity expired (check the clock)".into());
        }
        let message = signed_bytes(namespace, &proof.peer_id, libp2p_id, proof.timestamp);
        let signed_by = |known: &Option<(String, u64)>| {
            known.as_ref().is_some_and(|(key, _)| {
                verify_peer_message(key, &message, &proof.signature).is_ok()
            })
        };
        let id = proof.peer_id.as_str();
        self.refresh([id]).await;
        let mut known = self.known(id);
        if known.is_some() && !signed_by(&known) {
            // The peer may have registered a new key since the last answer.
            self.refresh_older_than([id], RETRY).await;
            known = self.known(id);
        }
        if !signed_by(&known) {
            return Err(match known {
                Some(_) => "the peer identity is not signed by that peer".into(),
                None => "the lobby does not vouch for this peer".to_string(),
            });
        }
        Ok(known.map_or(0, |(_, flags)| flags))
    }

    #[cfg(test)]
    fn learn(&self, peer_id: &str, public_key: &str, flags: u64) {
        self.cache().peers.insert(
            peer_id.to_string(),
            Known {
                peer: Some((public_key.to_string(), flags)),
                at: Instant::now(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx_db::TxStore;

    const PEER: &str = "7f3c1a52-1111-4222-8333-444455556666";

    fn directory() -> Directory {
        // Nothing listens there: only what the test teaches is known.
        Directory::new(reqwest::Client::new(), "127.0.0.1:9")
    }

    #[tokio::test]
    async fn a_proof_only_works_for_its_signer_swarm_and_connection() {
        let store = TxStore::open_in_memory().unwrap();
        let key = crate::security::peer_public_key_hex(&store).unwrap();
        let proof = build(&store, "ns", PEER, "conn-a").await.unwrap();
        let dir = directory();

        assert!(dir.verify(&proof, "ns", "conn-a").await.is_err());
        dir.learn(PEER, &key, 1);
        assert_eq!(dir.verify(&proof, "ns", "conn-a").await, Ok(1));
        assert_eq!(dir.flags(PEER), 1);

        // Replayed on another connection, in another swarm, or for another peer.
        assert!(dir.verify(&proof, "ns", "conn-b").await.is_err());
        assert!(dir.verify(&proof, "other", "conn-a").await.is_err());
        let mut moved = proof.clone();
        moved.libp2p_id = "conn-b".into();
        assert!(dir.verify(&moved, "ns", "conn-b").await.is_err());
        let mut old = proof.clone();
        old.timestamp -= MAX_SKEW_SECS + 5;
        assert!(dir.verify(&old, "ns", "conn-a").await.is_err());

        // Another member that claims this peer id signs with its own key.
        let other = TxStore::open_in_memory().unwrap();
        let forged = build(&other, "ns", PEER, "conn-c").await.unwrap();
        assert!(dir.verify(&forged, "ns", "conn-c").await.is_err());
    }

    #[test]
    fn unknown_peers_are_not_attested() {
        assert_eq!(directory().flags(PEER), 0);
    }
}
