//! Personal device link: a dedicated libp2p node that connects a user's own devices (phone ↔
//! desktop) for agent remote control. It is independent from clusters and swarms (which are only
//! for inference): own identity, own protocol, no catalog/gossip, only paired devices are served.
//!
//! Connectivity: direct TCP (LAN, VPN such as Tailscale, or a forwarded port announced with
//! `MTRXAI_AGENT_LINK_ANNOUNCE`), and libp2p circuit relays with DCUtR hole punching to upgrade to
//! a direct connection when possible. The relays are the lobby's own (its bootnode, looked up at run
//! time, `lobby_relay` in the harness config) plus `relay_addrs` and `MTRXAI_AGENT_LINK_RELAYS`.
//! They are only contacted once a device is paired. Noise authenticates and encrypts end to end, so
//! a relay sees ciphertext; every request is additionally signed with the per-device pairing secret
//! (see [`super::remote`]).

use super::config::data_dir;
use super::remote::{handle_control, ControlEnvelope, Transport};
use crate::llm_proxy::ProxyState;
use futures_util::StreamExt;
use libp2p::multiaddr::Protocol;
use libp2p::core::transport::ListenerId;
use libp2p::swarm::{NetworkBehaviour, Swarm, SwarmEvent};
use libp2p::{
    dcutr, identify, identity, noise, ping, relay, request_response, tcp, yamux, Multiaddr, PeerId,
    StreamProtocol, SwarmBuilder,
};
use once_cell::sync::OnceCell;
use std::collections::HashMap;
use std::num::NonZeroU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch, Notify, RwLock};

pub const LINK_PROTOCOL: &str = "/mtrxai/agent-link/1.0.0";
pub const DEFAULT_LINK_PORT: u16 = 4021;
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
/// How often the relays in use are compared with the settings, and lost reservations retried.
const RELAY_TICK: Duration = Duration::from_secs(10);
const RELAY_RETRY_MAX: Duration = Duration::from_secs(5 * 60);
/// The lobby's relay changes identity rarely (new bootnode key).
const LOBBY_RELAY_TTL: Duration = Duration::from_secs(10 * 60);
const LOBBY_RELAY_RETRY: Duration = Duration::from_secs(30);
const LOBBY_RELAY_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// Relays in use (each ending with `/p2p/<relay id>`); `None` until first looked up.
    relays: watch::Sender<Option<Vec<Multiaddr>>>,
    /// Relays that currently hold a reservation for this peer.
    reserved: std::sync::Mutex<Vec<Multiaddr>>,
    /// Relays are needed before the first pairing is saved (a pairing is being made).
    relays_wanted: AtomicBool,
    relays_changed: Notify,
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
    fn set_reserved(&self, change: impl FnOnce(&mut Vec<Multiaddr>)) {
        if let Ok(mut r) = self.reserved.lock() {
            change(&mut r);
        }
    }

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
        for r in self.relays().await {
            out.push(r.with(Protocol::P2pCircuit).to_string());
        }
        let suffix = format!("/p2p/{}", self.peer_id);
        let mut seen = std::collections::HashSet::new();
        out.into_iter()
            .map(|a| if a.ends_with(&suffix) { a } else { format!("{a}{suffix}") })
            .filter(|a| seen.insert(a.clone()))
            .collect()
    }

    /// Relays in use. The first call looks them up, which takes a few seconds at most.
    pub async fn relays(&self) -> Vec<Multiaddr> {
        let mut rx = self.relays.subscribe();
        if rx.borrow().is_none() {
            self.relays_wanted.store(true, Ordering::Relaxed);
            self.relays_changed.notify_one();
        }
        let known = tokio::time::timeout(LOBBY_RELAY_TIMEOUT * 2, rx.wait_for(|r| r.is_some())).await;
        match known {
            Ok(Ok(r)) => r.clone().unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Apply a change of the settings or of the paired devices now instead of at the next tick.
    pub fn refresh_relays(&self) {
        self.relays_changed.notify_one();
    }

    /// Can this peer be reached from another network? `off`: no relay is configured or available,
    /// `connecting`: no relay has accepted this peer yet, `ready`.
    pub fn relay_status(&self) -> &'static str {
        if self.reserved.lock().is_ok_and(|r| !r.is_empty()) {
            return "ready";
        }
        match self.relays.borrow().as_ref() {
            Some(r) if !r.is_empty() => "connecting",
            _ => "off",
        }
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
        // Also through the relays, for peers paired before they had one or that changed network.
        for r in self.relays().await {
            let a = r.with(Protocol::P2pCircuit);
            if !parsed.iter().any(|p| strip_p2p(p.clone()) == a) {
                parsed.push(a);
            }
        }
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
        relays: watch::channel(None).0,
        reserved: std::sync::Mutex::new(Vec::new()),
        relays_wanted: AtomicBool::new(false),
        relays_changed: Notify::new(),
        learned: Arc::new(RwLock::new(HashMap::new())),
        stopped: std::sync::Mutex::new(None),
    });
    if LINK.set(link.clone()).is_err() {
        return;
    }
    tokio::spawn(watch_relays(state.clone(), link.clone()));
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

/// Keep `link.relays` in step with the settings and, once a device is paired, with the lobby.
async fn watch_relays(state: ProxyState, link: Arc<AgentLink>) {
    let mut lobby: Vec<String> = Vec::new();
    let mut next_lookup = Instant::now();
    let mut asked = false;
    loop {
        let cfg = super::harness(&state).config.read().await.clone();
        let needed = link.relays_wanted.load(Ordering::Relaxed)
            || !cfg.paired_devices.is_empty()
            || !cfg.remotes.is_empty();
        if needed {
            let mut found = cfg.relay_addrs.clone();
            found.extend(env_list("MTRXAI_AGENT_LINK_RELAYS"));
            // The variable replaces the lobby's relay; set but empty means no relay at all.
            if cfg.lobby_relay && std::env::var_os("MTRXAI_AGENT_LINK_RELAYS").is_none() {
                if Instant::now() >= next_lookup {
                    let lookup = crate::client_config::fetch_bootnodes_from_lobby(&state.http_client, &state.lobby_host);
                    let fresh = tokio::time::timeout(LOBBY_RELAY_TIMEOUT, lookup).await.unwrap_or_default();
                    // Keep the last answer while the lobby cannot be asked.
                    let wait = if fresh.is_empty() { LOBBY_RELAY_RETRY } else { LOBBY_RELAY_TTL };
                    if !fresh.is_empty() {
                        lobby = fresh;
                    }
                    next_lookup = Instant::now() + wait;
                }
                found.extend(lobby.iter().cloned());
            }
            let relays = parse_relays(&found);
            link.relays.send_if_modified(|cur| {
                let changed = cur.as_ref() != Some(&relays);
                if changed {
                    *cur = Some(relays);
                }
                // When asked, wake the link up anyway: a first device may just have been paired.
                changed || asked
            });
        }
        tokio::select! {
            _ = link.relays_changed.notified() => asked = true,
            _ = tokio::time::sleep(RELAY_TICK) => asked = false,
        }
    }
}

/// Valid relay addresses, once each. They must name the relay (`/p2p/<relay id>`).
fn parse_relays(addrs: &[String]) -> Vec<Multiaddr> {
    let mut out: Vec<Multiaddr> = Vec::new();
    for a in addrs {
        match a.parse::<Multiaddr>() {
            Ok(m) if matches!(m.iter().last(), Some(Protocol::P2p(_))) => {
                if !out.contains(&m) {
                    out.push(m);
                }
            }
            _ => eprintln!("⚠️  Agent link relay {a}: not an address ending with /p2p/<relay id>"),
        }
    }
    out
}

/// This peer's place on one relay, so that its paired devices can reach it from other networks.
struct Reservation {
    relay: Multiaddr,
    /// `None` while waiting for `retry_at`.
    listener: Option<ListenerId>,
    retry_at: Instant,
    failures: u32,
}

impl Reservation {
    fn lost(&mut self) {
        self.listener = None;
        self.retry_at = Instant::now() + retry_delay(self.failures);
        self.failures += 1;
    }
}

fn retry_delay(failures: u32) -> Duration {
    (Duration::from_secs(5) * 2u32.pow(failures.min(6))).min(RELAY_RETRY_MAX)
}

/// Ask `wanted` relays for a reservation, retry the lost ones and leave the others.
fn keep_reservations(swarm: &mut Swarm<LinkBehaviour>, held: &mut Vec<Reservation>, wanted: &[Multiaddr]) {
    held.retain(|r| {
        let keep = wanted.contains(&r.relay);
        if let (false, Some(id)) = (keep, r.listener) {
            swarm.remove_listener(id);
        }
        keep
    });
    for relay in wanted {
        if !held.iter().any(|r| r.relay == *relay) {
            held.push(Reservation { relay: relay.clone(), listener: None, retry_at: Instant::now(), failures: 0 });
        }
    }
    for r in held.iter_mut().filter(|r| r.listener.is_none() && Instant::now() >= r.retry_at) {
        match swarm.listen_on(r.relay.clone().with(Protocol::P2pCircuit)) {
            Ok(id) => r.listener = Some(id),
            Err(e) => {
                eprintln!("⚠️  Agent link relay {}: {e}", r.relay);
                r.lost();
            }
        }
    }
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
        .with_swarm_config(|c| {
            // Away from home the local addresses hang until they time out. A computer can have many
            // (virtual machines, containers, IPv6): try them all at once so the relay is not last.
            c.with_idle_connection_timeout(Duration::from_secs(120))
                .with_dial_concurrency_factor(NonZeroU8::new(32).expect("not zero"))
        })
        .build();

    let port = link_port();
    let v4: Multiaddr = format!("/ip4/0.0.0.0/tcp/{port}").parse()?;
    if swarm.listen_on(v4).is_err() {
        swarm.listen_on("/ip4/0.0.0.0/tcp/0".parse()?)?;
    }
    let _ = swarm.listen_on(format!("/ip6/::/tcp/{port}").parse()?);

    println!("🔗 Agent device link {local} on tcp/{port}");

    let (resp_tx, mut resp_rx) =
        mpsc::channel::<(request_response::ResponseChannel<String>, String)>(64);
    let mut pending: HashMap<request_response::OutboundRequestId, oneshot::Sender<Result<String, String>>> =
        HashMap::new();
    let mut relays_rx = link.relays.subscribe();
    let mut relay_tick = tokio::time::interval(RELAY_TICK);
    let mut held: Vec<Reservation> = Vec::new();

    loop {
        tokio::select! {
            _ = async {
                // Also ends the tick early when the relays in use change.
                tokio::select! {
                    _ = relay_tick.tick() => {}
                    Ok(_) = relays_rx.changed() => {}
                }
            } => {
                // Only a computer that paired a device has to be reachable.
                let paired = !super::harness(&state).config.read().await.paired_devices.is_empty();
                let wanted = match relays_rx.borrow_and_update().as_ref() {
                    Some(r) if paired => r.clone(),
                    _ => Vec::new(),
                };
                keep_reservations(&mut swarm, &mut held, &wanted);
                link.set_reserved(|r| r.retain(|a| wanted.contains(a)));
            }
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
                SwarmEvent::NewListenAddr { listener_id, .. } if held.iter().any(|r| r.listener == Some(listener_id)) => {
                    if let Some(r) = held.iter_mut().find(|r| r.listener == Some(listener_id)) {
                        r.failures = 0;
                        println!("🔗 Agent device link reachable from other networks through {}", r.relay);
                        link.set_reserved(|l| if !l.contains(&r.relay) { l.push(r.relay.clone()) });
                    }
                }
                SwarmEvent::ListenerClosed { listener_id, reason, .. } => {
                    if let Some(r) = held.iter_mut().find(|r| r.listener == Some(listener_id)) {
                        // Say it when it breaks, not at every retry.
                        if r.failures == 0 {
                            let why = reason.err().map(|e| format!(": {e}")).unwrap_or_default();
                            eprintln!("⚠️  Agent link relay {} is not available, retrying{why}", r.relay);
                        }
                        r.lost();
                        link.set_reserved(|l| l.retain(|a| *a != r.relay));
                    }
                }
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
                        let _ = tx.send(Err(unreachable_text(&error, link.relays.borrow().as_ref().is_some_and(|r| !r.is_empty()))));
                    }
                }
                _ => {}
            }
        }
    }
}

fn unreachable_text(error: &request_response::OutboundFailure, has_relay: bool) -> String {
    match error {
        request_response::OutboundFailure::DialFailure if has_relay => "it did not answer, neither directly nor \
            through the relay. Check that it is on, awake and online, and that both devices run the latest mtrxAI."
            .into(),
        request_response::OutboundFailure::DialFailure => "it did not answer, and no relay is available to reach it \
            from another network. Check this device's internet connection, or use the same Wi-Fi."
            .into(),
        e => format!("paired peer unreachable: {e}"),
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
    fn relays_need_an_identity_and_are_not_repeated() {
        let id = PeerId::random();
        let good = format!("/dns4/relay.example/tcp/4010/p2p/{id}");
        let r = parse_relays(&[good.clone(), "/ip4/1.2.3.4/tcp/4010".into(), "nope".into(), good.clone()]);
        assert_eq!(r.iter().map(|a| a.to_string()).collect::<Vec<_>>(), [good]);
    }

    #[test]
    fn relay_retries_slow_down() {
        assert_eq!(retry_delay(0), Duration::from_secs(5));
        assert_eq!(retry_delay(3), Duration::from_secs(40));
        assert_eq!(retry_delay(99), RELAY_RETRY_MAX);
    }

    #[test]
    fn loopback_not_shared() {
        assert!(!shareable(&"/ip4/127.0.0.1/tcp/1".parse().unwrap()));
        assert!(shareable(&"/ip4/192.168.1.5/tcp/1".parse().unwrap()));
    }
}
