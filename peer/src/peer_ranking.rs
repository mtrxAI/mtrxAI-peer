use crate::p2p_protocol::CachedPeerRecord;
use crate::shared::{GpuHostStatus, PeerInfo};
use mtrxai_protocol::{estimated_rtt_ms, host_load_score, route_score};
use std::collections::{HashMap, HashSet};

pub use mtrxai_protocol::{asn_key, haversine_km, peer_load_score};

/// This peer's own recent routing, used to spread its requests and keep conversations on the
/// peer that already has their prompt cached.
#[derive(Debug, Default, Clone)]
pub struct RoutingHints {
    /// Unfinished requests by remote peer id.
    pub in_flight: HashMap<String, u32>,
    /// Peer that last served the requested model.
    pub last_provider: Option<String>,
}

pub fn rank_peers_for_model(
    requester: Option<&PeerInfo>,
    model: &str,
    peers: &[CachedPeerRecord],
    requester_peer_id: &str,
    blocked: &HashSet<String>,
) -> Vec<String> {
    let mut candidates: Vec<(String, f64)> = Vec::new();
    for peer in peers {
        if peer.peer_id == requester_peer_id {
            continue;
        }
        if blocked.contains(&peer.peer_id) {
            continue;
        }
        let Some(model_entry) = peer
            .models
            .iter()
            .find(|m| m.get("name").and_then(|n| n.as_str()) == Some(model))
        else {
            continue;
        };

        let score = route_score(
            peer_load_score(model_entry, &peer.gpu_host),
            estimated_rtt_ms(requester, peer.peer_info.as_ref()),
            0,
            false,
        );
        candidates.push((peer.peer_id.clone(), score));
    }

    candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    candidates.into_iter().map(|(id, _)| id).collect()
}

/// Swarm peer ranking: model availability, then the lowest sum of load, measured RTT and
/// requests in flight (no ASN/geo). Peers never reached (no RTT) come after the others.
pub fn rank_swarm_peers_for_model(
    model: &str,
    peers: &[CachedPeerRecord],
    requester_peer_id: &str,
    blocked: &HashSet<String>,
    latency_ms: &HashMap<String, u64>,
) -> Vec<String> {
    rank_swarm_peers_for_model_with_tee(
        model,
        peers,
        requester_peer_id,
        blocked,
        latency_ms,
        false,
        &RoutingHints::default(),
    )
}

pub fn rank_swarm_peers_for_model_with_tee(
    model: &str,
    peers: &[CachedPeerRecord],
    requester_peer_id: &str,
    blocked: &HashSet<String>,
    latency_ms: &HashMap<String, u64>,
    require_tee: bool,
    hints: &RoutingHints,
) -> Vec<String> {
    let mut candidates: Vec<(String, bool, bool, f64)> = Vec::new();
    for peer in peers {
        if peer.peer_id == requester_peer_id {
            continue;
        }
        if blocked.contains(&peer.peer_id) {
            continue;
        }
        if !peer.accepting_jobs {
            continue;
        }
        if require_tee && !peer.tee_capable {
            continue;
        }
        let Some(model_entry) = peer
            .models
            .iter()
            .find(|m| m.get("name").and_then(|n| n.as_str()) == Some(model))
        else {
            continue;
        };
        let rtt_ms = latency_ms.get(&peer.peer_id).map(|ms| *ms as f64);
        let score = route_score(
            peer_load_score(model_entry, &peer.gpu_host),
            rtt_ms,
            hints.in_flight.get(&peer.peer_id).copied().unwrap_or(0),
            hints.last_provider.as_deref() == Some(peer.peer_id.as_str()),
        );
        let tee_rank = peer.tee_capable || peer.trust_level.as_deref() == Some("tee_gpu");
        candidates.push((peer.peer_id.clone(), tee_rank, rtt_ms.is_some(), score));
    }

    candidates.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(b.2.cmp(&a.2))
            .then(a.3.total_cmp(&b.3))
            .then_with(|| a.0.cmp(&b.0))
    });

    candidates.into_iter().map(|(id, _, _, _)| id).collect()
}

pub fn peer_can_host(
    gpu_host: &Option<GpuHostStatus>,
    vram_needed_mb: u64,
    accepting_jobs: bool,
) -> bool {
    if !accepting_jobs {
        return false;
    }
    let Some(gpu) = gpu_host else {
        return false;
    };
    gpu.available && gpu.memory_free_mb >= vram_needed_mb
}

pub fn select_provider_peer(
    peers: &[CachedPeerRecord],
    vram_needed_mb: u64,
    requester_peer_id: &str,
) -> Option<String> {
    let requester = peers.iter().find(|p| p.peer_id == requester_peer_id);
    if requester.is_some_and(|p| peer_can_host(&p.gpu_host, vram_needed_mb, p.accepting_jobs)) {
        return Some(requester_peer_id.to_string());
    }
    let requester_info = requester.and_then(|p| p.peer_info.as_ref());

    peers
        .iter()
        .filter(|p| p.peer_id != requester_peer_id)
        .filter(|p| peer_can_host(&p.gpu_host, vram_needed_mb, p.accepting_jobs))
        .map(|p| {
            let rtt = estimated_rtt_ms(requester_info, p.peer_info.as_ref());
            let score = route_score(host_load_score(&p.gpu_host), rtt, 0, false);
            (score, &p.peer_id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)))
        .map(|(_, id)| id.clone())
}

pub fn peers_with_loaded_model(peers: &[CachedPeerRecord], model: &str) -> Vec<String> {
    let mut out = Vec::new();
    for peer in peers {
        for m in &peer.models {
            if m.get("name").and_then(|n| n.as_str()) != Some(model) {
                continue;
            }
            let loaded = m
                .get("_status")
                .and_then(|s| s.get("loaded"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if loaded {
                out.push(peer.peer_id.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn peer(id: &str, asn: &str, lat: f64, lon: f64, model: &str) -> CachedPeerRecord {
        CachedPeerRecord {
            peer_id: id.to_string(),
            models: vec![json!({
                "name": model,
                "_status": { "loaded": true, "cpu_pct": 10, "gpu_pct": 0 }
            })],
            peer_info: Some(PeerInfo {
                lat,
                lon,
                asn: asn.to_string(),
                city: None,
                country: None,
            }),
            gpu_host: None,
            accepting_jobs: true,
            listen_addrs: Vec::new(),
            tee_capable: false,
            trust_level: None,
            gpu_model: None,
            provider_static_pk: None,
            cell_e2ee: None,
        }
    }

    #[test]
    fn rank_swarm_peers_prefers_low_latency() {
        let peers = vec![
            CachedPeerRecord {
                peer_id: "near".into(),
                models: vec![json!({"name": "llama3", "_status": {"loaded": true}})],
                peer_info: None,
                gpu_host: None,
                accepting_jobs: true,
                listen_addrs: Vec::new(),
                tee_capable: false,
                trust_level: None,
                gpu_model: None,
                provider_static_pk: None,
                cell_e2ee: None,
            },
            CachedPeerRecord {
                peer_id: "far".into(),
                models: vec![json!({"name": "llama3", "_status": {"loaded": true}})],
                peer_info: None,
                gpu_host: None,
                accepting_jobs: true,
                listen_addrs: Vec::new(),
                tee_capable: false,
                trust_level: None,
                gpu_model: None,
                provider_static_pk: None,
                cell_e2ee: None,
            },
        ];
        let latency = HashMap::from([("near".into(), 5), ("far".into(), 200)]);
        let ranked = rank_swarm_peers_for_model("llama3", &peers, "me", &HashSet::new(), &latency);
        assert_eq!(ranked, vec!["near".to_string(), "far".to_string()]);
    }

    fn swarm_peer(id: &str, gpu_utilization: u8, loaded: bool) -> CachedPeerRecord {
        let mut record = peer(id, "AS1", 0.0, 0.0, "llama3");
        record.models = vec![json!({
            "name": "llama3",
            "_status": { "loaded": loaded, "cpu_pct": 0, "gpu_pct": if loaded { 100 } else { 0 } }
        })];
        record.gpu_host = serde_json::from_value(json!({
            "available": true,
            "utilization_pct": gpu_utilization,
            "memory_used_mb": 0,
            "memory_total_mb": 0,
            "memory_free_mb": 0
        }))
        .unwrap();
        record
    }

    fn rank_swarm(
        peers: &[CachedPeerRecord],
        rtt: &[(&str, u64)],
        hints: &RoutingHints,
    ) -> Vec<String> {
        let latency = rtt.iter().map(|(id, ms)| (id.to_string(), *ms)).collect();
        rank_swarm_peers_for_model_with_tee(
            "llama3",
            peers,
            "me",
            &HashSet::new(),
            &latency,
            false,
            hints,
        )
    }

    #[test]
    fn swarm_busy_near_peer_loses_to_idle_farther_peer() {
        let rtt = [("near", 5), ("far", 40)];
        let hints = RoutingHints::default();
        let idle = [swarm_peer("near", 5, true), swarm_peer("far", 5, true)];
        assert_eq!(rank_swarm(&idle, &rtt, &hints), ["near", "far"]);
        let busy = [swarm_peer("near", 90, true), swarm_peer("far", 5, true)];
        assert_eq!(rank_swarm(&busy, &rtt, &hints), ["far", "near"]);
    }

    #[test]
    fn swarm_in_flight_requests_spread_and_last_provider_is_sticky() {
        let rtt = [("a", 10), ("b", 12)];
        let peers = [swarm_peer("a", 5, true), swarm_peer("b", 5, true)];
        let mut hints = RoutingHints::default();
        hints.in_flight.insert("a".to_string(), 1);
        assert_eq!(rank_swarm(&peers, &rtt, &hints), ["b", "a"]);
        hints.last_provider = Some("a".to_string());
        assert_eq!(rank_swarm(&peers, &rtt, &hints), ["a", "b"]);
    }

    #[test]
    fn swarm_loaded_model_and_reachable_peer_come_first() {
        let hints = RoutingHints::default();
        let peers = [swarm_peer("cold", 0, false), swarm_peer("warm", 30, true)];
        assert_eq!(
            rank_swarm(&peers, &[("cold", 5), ("warm", 50)], &hints),
            ["warm", "cold"]
        );
        let peers = [
            swarm_peer("unreached", 0, true),
            swarm_peer("measured", 95, true),
        ];
        assert_eq!(
            rank_swarm(&peers, &[("measured", 100)], &hints),
            ["measured", "unreached"]
        );
    }

    #[test]
    fn rank_prefers_same_asn() {
        let requester = PeerInfo {
            lat: 45.0,
            lon: 9.0,
            asn: "AS100 ISP".to_string(),
            city: None,
            country: None,
        };
        let peers = vec![
            peer("a-other-asn", "AS200 Other", 45.01, 9.01, "llama3"),
            peer("b-same-asn", "AS100 ISP", 45.01, 9.01, "llama3"),
        ];
        let ranked =
            rank_peers_for_model(Some(&requester), "llama3", &peers, "me", &HashSet::new());
        assert_eq!(ranked[0], "b-same-asn");
    }
}
