//! Personal device link: a dedicated libp2p node that connects a user's own devices (phone ↔
//! desktop) for agent remote control. It is independent from clusters and swarms (which are only
//! for inference): own identity, own protocol, no catalog/gossip, only paired devices are served.
//!
//! Connectivity: direct TCP (LAN, VPN such as Tailscale, or a forwarded port announced with
//! `MTRXAI_AGENT_LINK_ANNOUNCE`), plus optional libp2p circuit relays (`relay_addrs` in the
//! harness config or `MTRXAI_AGENT_LINK_RELAYS`) with DCUtR hole punching to upgrade to a direct
//! connection when possible. Noise authenticates both ends; every request is additionally signed
//! with the per-device pairing secret (see [`super::remote`]).

use super::config::data_dir;
use super::remote::{handle_control, ControlEnvelope, Transport};
use crate::llm_proxy::ProxyState;
use futures_util::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::swarm::{NetworkBehaviour, SwarmEvent};
use libp2p::{
    dcutr, identify, identity, noise, ping, relay, request_response, tcp, yamux, Multiaddr, PeerId,
    StreamProtocol, SwarmBuilder,
};
use once_cell::sync::OnceCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, RwLock};

pub const LINK_PROTOCOL: &str = "/mtrxai/agent-link/1.0.0";
pub const DEFAULT_LINK_PORT: u16 = 4021;
const CALL_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(NetworkBehaviour)]
struct LinkBehaviour {
    relay_client: relay::client::Behaviour,
    dcutr: dcutr::Behaviour,
    identify: identify::Behaviour,
    ping: ping::Behaviour,
    rr: request_response::json::Behaviour<ControlEnvelope, String>,
}

enum LinkCmd {
    Call {
        peer: PeerId,
        addrs: Vec<Multiaddr>,
        env: ControlEnvelope,
        reply: oneshot::Sender<Result<String, String>>,
    },
}

pub struct AgentLink {
    pub peer_id: PeerId,
    cmd_tx: mpsc::Sender<LinkCmd>,
    listen_addrs: Arc<RwLock<Vec<Multiaddr>>>,
    relay_addrs: Arc<RwLock<Vec<Multiaddr>>>,
    /// Addresses learned for remote peers via identify (newest first).
    learned: Arc<RwLock<HashMap<PeerId, Vec<Multiaddr>>>>,
    /// Why the link task stopped, if it did (shown in errors and in the agent info).
    stopped: std::sync::Mutex<Option<String>>,
}

static LINK: OnceCell<Arc<AgentLink>> = OnceCell::new();

pub fn get() -> Option<Arc<AgentLink>> {
    LINK.get().cloned()
}

fn key_path() -> std::path::PathBuf {
    data_dir().join("agent_link.key")
}

fn load_or_create_key() -> anyhow::Result<identity::Keypair> {
    let path = key_path();
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok(k) = identity::Keypair::from_protobuf_encoding(&bytes) {
            return Ok(k);
        }
    }
    let k = identity::Keypair::generate_ed25519();
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(&path, k.to_protobuf_encoding()?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(k)
}

fn env_list(name: &str) -> Vec<String> {
    std::env::var(name)
        .ok()
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn link_port() -> u16 {
    std::env::var("MTRXAI_AGENT_LINK_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_LINK_PORT)
}

/// Should this address be shared in pairing codes?
fn shareable(addr: &Multiaddr) -> bool {
    for p in addr.iter() {
        match p {
            Protocol::Ip4(ip) => return !ip.is_loopback() && !ip.is_unspecified(),
            Protocol::Ip6(ip) => return !ip.is_loopback() && !ip.is_unspecified(),
            _ => {}
        }
    }
    true
}

impl AgentLink {
    /// `Some(reason)` once the link task has exited.
    pub fn stopped_reason(&self) -> Option<String> {
        self.stopped.lock().ok().and_then(|g| g.clone())
    }

    /// Dialable addresses (each ending with `/p2p/<id>`) for pairing codes.
    pub async fn shareable_addrs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let port = self
            .listen_addrs
            .read()
            .await
            .iter()
            .find_map(|a| {
                a.iter().find_map(|p| match p {
                    Protocol::Tcp(port) => Some(port),
                    _ => None,
                })
            })
            .unwrap_or(link_port());
        for host in env_list("MTRXAI_AGENT_LINK_ANNOUNCE") {
            let ma = if host.starts_with('/') {
                host.clone()
            } else if host.parse::<std::net::Ipv4Addr>().is_ok() {
                format!("/ip4/{host}/tcp/{port}")
            } else if host.parse::<std::net::Ipv6Addr>().is_ok() {
                format!("/ip6/{host}/tcp/{port}")
            } else {
                format!("/dns/{host}/tcp/{port}")
            };
            out.push(ma);
        }
        for a in self.listen_addrs.read().await.iter().filter(|a| shareable(a)) {
            out.push(a.to_string());
        }
        for r in self.relay_addrs.read().await.iter() {
            out.push(r.clone().with(Protocol::P2pCircuit).to_string());
        }
        let suffix = format!("/p2p/{}", self.peer_id);
        let mut seen = std::collections::HashSet::new();
        out.into_iter()
            .map(|a| if a.ends_with(&suffix) { a } else { format!("{a}{suffix}") })
            .filter(|a| seen.insert(a.clone()))
            .collect()
    }

    pub async fn learned_addrs(&self, peer: &PeerId) -> Vec<String> {
        self.learned
            .read()
            .await
            .get(peer)
            .map(|v| v.iter().map(|a| a.to_string()).collect())
            .unwrap_or_default()
    }

    /// Send a signed envelope to `peer`, dialing `addrs` when not yet connected.
    pub async fn call(&self, peer: &str, addrs: &[String], env: ControlEnvelope) -> Result<String, String> {
        let peer: PeerId = peer.parse().map_err(|_| "invalid link peer id".to_string())?;
        let mut parsed: Vec<Multiaddr> = addrs.iter().filter_map(|a| a.parse().ok()).collect();
        parsed.extend(self.learned.read().await.get(&peer).cloned().unwrap_or_default());
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(LinkCmd::Call { peer, addrs: parsed, env, reply: tx })
            .await
            .map_err(|_| match self.stopped_reason() {
                Some(why) => format!("device link is not running ({why})"),
                None => "device link is not running".to_string(),
            })?;
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("device link dropped the request".into()),
            Err(_) => Err("the paired peer did not answer in time".into()),
        }
    }
}

/// Start the device link once per process. Failures are logged; the rest of the peer runs on.
pub fn spawn(state: ProxyState) {
    if LINK.get().is_some() {
        return;
    }
    let key = match load_or_create_key() {
        Ok(k) => k,
        Err(e) => {
            eprintln!("⚠️  Agent device link disabled (key): {e}");
            return;
        }
    };
    let peer_id = key.public().to_peer_id();
    let (cmd_tx, cmd_rx) = mpsc::channel(64);
    let link = Arc::new(AgentLink {
        peer_id,
        cmd_tx,
        listen_addrs: Arc::new(RwLock::new(Vec::new())),
        relay_addrs: Arc::new(RwLock::new(Vec::new())),
        learned: Arc::new(RwLock::new(HashMap::new())),
        stopped: std::sync::Mutex::new(None),
    });
    if LINK.set(link.clone()).is_err() {
        return;
    }
    tokio::spawn(async move {
        let why = match run(state, key, link.clone(), cmd_rx).await {
            Ok(()) => "stopped".to_string(),
            Err(e) => e.to_string(),
        };
        eprintln!("⚠️  Agent device link stopped: {why}");
        if let Ok(mut g) = link.stopped.lock() {
            *g = Some(why);
        }
    });
}

async fn run(
    state: ProxyState,
    key: identity::Keypair,
    link: Arc<AgentLink>,
    mut cmd_rx: mpsc::Receiver<LinkCmd>,
) -> anyhow::Result<()> {
    let local = key.public().to_peer_id();
    let (dns_cfg, dns_opts, dns_fallback) = crate::dns_config::resolver();
    if dns_fallback {
        println!("ℹ️  Agent device link: no system DNS configuration, using public resolvers");
    }
    let mut swarm = SwarmBuilder::with_existing_identity(key)
        .with_tokio()
        .with_tcp(tcp::Config::default().nodelay(true), noise::Config::new, yamux::Config::default)?
        .with_dns_config(dns_cfg, dns_opts)
        .with_relay_client(noise::Config::new, yamux::Config::default)?
        .with_behaviour(|key, relay_client| LinkBehaviour {
            relay_client,
            dcutr: dcutr::Behaviour::new(key.public().to_peer_id()),
            identify: identify::Behaviour::new(identify::Config::new(
                "/mtrxai/agent-link/1.0.0".into(),
                key.public(),
            )),
            ping: ping::Behaviour::new(ping::Config::new()),
            rr: request_response::json::Behaviour::new(
                [(StreamProtocol::new(LINK_PROTOCOL), request_response::ProtocolSupport::Full)],
                request_response::Config::default().with_request_timeout(CALL_TIMEOUT),
            ),
        })?
        .with_swarm_config(|c| c.with_idle_connection_timeout(Duration::from_secs(120)))
        .build();

    let port = link_port();
    let v4: Multiaddr = format!("/ip4/0.0.0.0/tcp/{port}").parse()?;
    if swarm.listen_on(v4).is_err() {
        swarm.listen_on("/ip4/0.0.0.0/tcp/0".parse()?)?;
    }
    let _ = swarm.listen_on(format!("/ip6/::/tcp/{port}").parse()?);

    // Relays: configured addresses must include `/p2p/<relay id>`.
    let relays: Vec<Multiaddr> = {
        let h = super::harness(&state);
        let mut v = h.config.read().await.relay_addrs.clone();
        v.extend(env_list("MTRXAI_AGENT_LINK_RELAYS"));
        v.iter().filter_map(|a| a.parse().ok()).collect()
    };
    for r in &relays {
        match swarm.listen_on(r.clone().with(Protocol::P2pCircuit)) {
            Ok(_) => link.relay_addrs.write().await.push(r.clone()),
            Err(e) => eprintln!("⚠️  Agent link relay {r}: {e}"),
        }
    }
    println!("🔗 Agent device link {local} on tcp/{port}");

    let (resp_tx, mut resp_rx) =
        mpsc::channel::<(request_response::ResponseChannel<String>, String)>(64);
    let mut pending: HashMap<request_response::OutboundRequestId, oneshot::Sender<Result<String, String>>> =
        HashMap::new();

    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => match cmd {
                LinkCmd::Call { peer, addrs, env, reply } => {
                    for a in addrs {
                        let a = strip_p2p(a);
                        swarm.add_peer_address(peer, a);
                    }
                    let id = swarm.behaviour_mut().rr.send_request(&peer, env);
                    pending.insert(id, reply);
                }
            },
            Some((channel, body)) = resp_rx.recv() => {
                let _ = swarm.behaviour_mut().rr.send_response(channel, body);
            }
            event = swarm.select_next_some() => match event {
                SwarmEvent::NewListenAddr { address, .. } => {
                    let mut l = link.listen_addrs.write().await;
                    if !l.contains(&address) && !address.iter().any(|p| p == Protocol::P2pCircuit) {
                        l.push(address);
                    }
                }
                SwarmEvent::ExpiredListenAddr { address, .. } => {
                    link.listen_addrs.write().await.retain(|a| a != &address);
                }
                SwarmEvent::Behaviour(LinkBehaviourEvent::Identify(identify::Event::Received { peer_id, info, .. })) => {
                    let addrs: Vec<Multiaddr> = info.listen_addrs.into_iter().filter(shareable).collect();
                    if !addrs.is_empty() {
                        link.learned.write().await.insert(peer_id, addrs);
                    }
                }
                SwarmEvent::Behaviour(LinkBehaviourEvent::Rr(request_response::Event::Message { peer, message })) => {
                    match message {
                        request_response::Message::Request { request, channel, .. } => {
                            let st = state.clone();
                            let tx = resp_tx.clone();
                            tokio::spawn(async move {
                                let body = handle_control(&st, &request, Transport::DeviceLink { peer: peer.to_string() }).await;
                                let _ = tx.send((channel, body)).await;
                            });
                        }
                        request_response::Message::Response { request_id, response } => {
                            if let Some(tx) = pending.remove(&request_id) {
                                let _ = tx.send(Ok(response));
                            }
                        }
                    }
                }
                SwarmEvent::Behaviour(LinkBehaviourEvent::Rr(request_response::Event::OutboundFailure { request_id, error, .. })) => {
                    if let Some(tx) = pending.remove(&request_id) {
                        let _ = tx.send(Err(format!("paired peer unreachable: {error}")));
                    }
                }
                _ => {}
            }
        }
    }
}

fn strip_p2p(mut a: Multiaddr) -> Multiaddr {
    // Keep `/p2p/<relay>/p2p-circuit`, drop only a trailing `/p2p/<target>`.
    if matches!(a.iter().last(), Some(Protocol::P2p(_))) {
        a.pop();
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_target_peer_only() {
        let relay = PeerId::random();
        let target = PeerId::random();
        let a: Multiaddr = format!("/ip4/1.2.3.4/tcp/4001/p2p/{relay}/p2p-circuit/p2p/{target}")
            .parse()
            .unwrap();
        let s = strip_p2p(a).to_string();
        assert!(s.ends_with("/p2p-circuit"), "{s}");
        let d: Multiaddr = format!("/ip4/10.0.0.2/tcp/4021/p2p/{target}").parse().unwrap();
        assert_eq!(strip_p2p(d).to_string(), "/ip4/10.0.0.2/tcp/4021");
    }

    #[test]
    fn loopback_not_shared() {
        assert!(!shareable(&"/ip4/127.0.0.1/tcp/1".parse().unwrap()));
        assert!(shareable(&"/ip4/192.168.1.5/tcp/1".parse().unwrap()));
    }
}
